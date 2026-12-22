package dev.perigee.view

import android.animation.Animator
import android.animation.AnimatorListenerAdapter
import android.animation.ValueAnimator
import android.annotation.SuppressLint
import android.content.Context
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.Path
import android.graphics.Rect
import android.graphics.RectF
import android.graphics.pdf.PdfRenderer
import android.net.Uri
import android.os.ParcelFileDescriptor
import android.view.HapticFeedbackConstants
import android.view.MotionEvent
import android.view.ScaleGestureDetector
import android.view.VelocityTracker
import android.view.View
import android.view.ViewConfiguration
import android.view.animation.LinearInterpolator
import android.webkit.CookieManager
import android.webkit.JavascriptInterface
import android.webkit.RenderProcessGoneDetail
import android.webkit.URLUtil
import android.webkit.WebChromeClient
import android.webkit.WebResourceError
import android.webkit.WebResourceRequest
import android.webkit.WebResourceResponse
import android.webkit.WebView
import android.webkit.WebViewClient
import android.widget.FrameLayout
import android.widget.OverScroller
import dev.perigee.api.ColorPart
import dev.perigee.api.ColorRole
import dev.perigee.builtins.generated.PdfCodec
import dev.perigee.builtins.generated.PdfProps
import dev.perigee.builtins.generated.WebCodec
import dev.perigee.builtins.generated.WebOnErrorKind
import dev.perigee.builtins.generated.WebProps
import java.io.File
import java.lang.reflect.Proxy
import java.net.URI
import java.util.LinkedHashMap
import java.util.UUID
import kotlin.math.abs
import kotlin.math.roundToInt

// --- Pluggable host source resolver for opaque `@perigee/files` IDs ---

/**
 * Host registry allowing Android apps to resolve opaque `@perigee/files` IDs passed to `ui.Pdf`
 * (`source = file_id`) into local read-only [File]s without ever exposing raw paths to Luau.
 */
object PerigeePdfSources {
    private val lock = Any()
    private var resolver: ((String) -> File?)? = null

    @JvmStatic
    fun registerResolver(resolve: (String) -> File?) {
        synchronized(lock) {
            resolver = resolve
        }
    }

    @JvmStatic
    fun clearResolver() {
        synchronized(lock) {
            resolver = null
        }
    }

    internal fun resolve(source: String): File? {
        val trimmed = source.trim()
        if (trimmed.isEmpty()) return null
        val hostResolved = synchronized(lock) { resolver }?.invoke(trimmed)
        if (hostResolved != null && hostResolved.isFile) return hostResolved
        if (trimmed.startsWith("file://")) {
            val path = runCatching { Uri.parse(trimmed).path }.getOrNull()
            if (!path.isNullOrEmpty()) {
                val f = File(path)
                if (f.isFile) return f
            }
        }
        return null
    }
}

// --- Pure JVM-testable helpers for PDF paging and WebView cookies/commands ---

internal fun computePdfPageTops(pageHeightsPx: IntArray, gapPx: Int): IntArray {
    val tops = IntArray(pageHeightsPx.size)
    var y = gapPx
    for (i in pageHeightsPx.indices) {
        tops[i] = y
        y += pageHeightsPx[i] + gapPx
    }
    return tops
}

internal fun computePdfVisiblePage(
    scrollY: Int,
    viewportHeight: Int,
    pageTops: IntArray,
    pageHeights: IntArray,
): Int {
    if (pageTops.isEmpty()) return 0
    val centerY = scrollY + (viewportHeight / 2)
    var best = 0
    var bestDist = Int.MAX_VALUE
    for (i in pageTops.indices) {
        val top = pageTops[i]
        val bottom = top + pageHeights[i]
        if (centerY in top..bottom) return i
        val dist = if (centerY < top) top - centerY else centerY - bottom
        if (dist < bestDist) {
            bestDist = dist
            best = i
        }
    }
    return best
}

internal data class ParsedWebCookie(
    val url: String,
    val header: String,
    val name: String,
    val value: String,
    val domain: String?,
    val path: String,
    val secure: Boolean,
    val httpOnly: Boolean,
)

internal sealed interface WebCommand {
    data object Back : WebCommand
    data object Forward : WebCommand
    data object Reload : WebCommand
    data object Stop : WebCommand
    data class Load(val url: String) : WebCommand
}

internal fun parseWebCommand(raw: String): WebCommand? {
    val trimmed = raw.trim()
    if (trimmed.isEmpty()) return null
    return when {
        trimmed.equals("back", ignoreCase = true) -> WebCommand.Back
        trimmed.equals("forward", ignoreCase = true) -> WebCommand.Forward
        trimmed.equals("reload", ignoreCase = true) -> WebCommand.Reload
        trimmed.equals("stop", ignoreCase = true) -> WebCommand.Stop
        trimmed.startsWith("load:", ignoreCase = true) -> {
            val target = trimmed.substring(5).trim()
            if (target.isNotEmpty()) WebCommand.Load(target) else null
        }
        else -> null
    }
}

internal fun parseWebCookies(raw: String, defaultUrl: String): List<ParsedWebCookie> {
    val trimmed = raw.trim()
    if (trimmed.isEmpty()) return emptyList()
    val fallbackHost = runCatching { URI(defaultUrl).host }.getOrNull().orEmpty()
    val fallbackScheme = runCatching { URI(defaultUrl).scheme }.getOrNull()?.takeIf { it == "http" || it == "https" } ?: "https"

    // JSON array of cookie records (e.g. JSON-encoded output of `http.export_cookies`).
    if (trimmed.startsWith("[")) {
        val parsed = parseJsonCookieObjects(trimmed)
        if (parsed != null) {
            val out = ArrayList<ParsedWebCookie>(parsed.size)
            for (map in parsed) {
                val name = (map["name"] as? String)?.trim().orEmpty()
                val value = (map["value"] as? String) ?: ""
                if (name.isEmpty()) continue
                val domain = (map["domain"] as? String)?.trim()?.takeIf { it.isNotEmpty() }
                val path = (map["path"] as? String)?.trim()?.takeIf { it.isNotEmpty() } ?: "/"
                val secure = (map["secure"] as? Boolean) == true
                val httpOnly = (map["http_only"] as? Boolean) == true
                out += buildParsedWebCookie(name, value, domain, path, secure, httpOnly, fallbackScheme, fallbackHost, defaultUrl)
            }
            return out
        }
    }

    // Newline-separated `Set-Cookie` style lines (`name=value; Domain=...; Path=/; Secure; HttpOnly`).
    val out = ArrayList<ParsedWebCookie>()
    for (rawLine in trimmed.lineSequence()) {
        val line = rawLine.trim()
        if (line.isEmpty()) continue
        val parts = line.split(';')
        val pair = parts.firstOrNull()?.trim() ?: continue
        val eq = pair.indexOf('=')
        if (eq <= 0) continue
        val name = pair.substring(0, eq).trim()
        val value = pair.substring(eq + 1).trim()
        if (name.isEmpty()) continue
        var domain: String? = null
        var path = "/"
        var secure = false
        var httpOnly = false
        for (i in 1 until parts.size) {
            val attr = parts[i].trim()
            if (attr.isEmpty()) continue
            val aEq = attr.indexOf('=')
            if (aEq < 0) {
                if (attr.equals("secure", ignoreCase = true)) secure = true
                else if (attr.equals("httponly", ignoreCase = true)) httpOnly = true
            } else {
                val k = attr.substring(0, aEq).trim()
                val v = attr.substring(aEq + 1).trim()
                if (k.equals("domain", ignoreCase = true) && v.isNotEmpty()) domain = v
                else if (k.equals("path", ignoreCase = true) && v.isNotEmpty()) path = v
            }
        }
        out += buildParsedWebCookie(name, value, domain, path, secure, httpOnly, fallbackScheme, fallbackHost, defaultUrl)
    }
    return out
}

private fun buildParsedWebCookie(
    name: String,
    value: String,
    domain: String?,
    path: String,
    secure: Boolean,
    httpOnly: Boolean,
    fallbackScheme: String,
    fallbackHost: String,
    defaultUrl: String,
): ParsedWebCookie {
    val cleanDomain = domain?.trimStart('.')?.takeIf { it.isNotEmpty() }
    val targetHost = cleanDomain ?: fallbackHost
    val scheme = if (secure) "https" else fallbackScheme
    val cookieUrl = if (targetHost.isNotEmpty()) "$scheme://$targetHost$path" else defaultUrl
    val header = buildString {
        append(name).append('=').append(value)
        if (!cleanDomain.isNullOrEmpty()) append("; Domain=").append(cleanDomain)
        append("; Path=").append(path)
        if (secure) append("; Secure")
        if (httpOnly) append("; HttpOnly")
    }
    return ParsedWebCookie(
        url = cookieUrl,
        header = header,
        name = name,
        value = value,
        domain = cleanDomain,
        path = path,
        secure = secure,
        httpOnly = httpOnly,
    )
}

/** Minimal zero-dependency JSON parser for flat cookie record arrays (works on both Android & JVM). */
internal fun parseJsonCookieObjects(src: String): List<Map<String, Any?>>? {
    var i = 0
    val n = src.length
    fun skipWs() { while (i < n && src[i].isWhitespace()) i++ }
    fun readStr(): String? {
        skipWs()
        if (i >= n || src[i] != '"') return null
        i++
        val sb = StringBuilder()
        while (i < n) {
            val c = src[i++]
            if (c == '"') return sb.toString()
            if (c == '\\') {
                if (i >= n) return null
                when (val esc = src[i++]) {
                    '"', '\\', '/' -> sb.append(esc)
                    'b' -> sb.append('\b')
                    'f' -> sb.append('\u000C')
                    'n' -> sb.append('\n')
                    'r' -> sb.append('\r')
                    't' -> sb.append('\t')
                    'u' -> {
                        if (i + 4 > n) return null
                        val code = src.substring(i, i + 4).toIntOrNull(16) ?: return null
                        sb.append(code.toChar())
                        i += 4
                    }
                    else -> sb.append(esc)
                }
            } else {
                sb.append(c)
            }
        }
        return null
    }
    fun readVal(): Any? {
        skipWs()
        if (i >= n) return null
        return when (src[i]) {
            '"' -> readStr()
            't' -> if (src.startsWith("true", i)) { i += 4; true } else null
            'f' -> if (src.startsWith("false", i)) { i += 5; false } else null
            'n' -> if (src.startsWith("null", i)) { i += 4; null } else null
            else -> {
                val start = i
                while (i < n && src[i] !in ",}]" && !src[i].isWhitespace()) i++
                src.substring(start, i).toDoubleOrNull()
            }
        }
    }
    skipWs()
    if (i >= n || src[i] != '[') return null
    i++
    val out = ArrayList<Map<String, Any?>>()
    while (true) {
        skipWs()
        if (i >= n) return null
        if (src[i] == ']') { i++; return out }
        if (src[i] != '{') return null
        i++
        val obj = HashMap<String, Any?>()
        while (true) {
            skipWs()
            if (i >= n) return null
            if (src[i] == '}') { i++; break }
            val k = readStr() ?: return null
            skipWs()
            if (i >= n || src[i] != ':') return null
            i++
            obj[k] = readVal()
            skipWs()
            if (i < n && src[i] == ',') i++
            else if (i < n && src[i] == '}') { i++; break }
            else return null
        }
        out += obj
        skipWs()
        if (i < n && src[i] == ',') i++
        else if (i < n && src[i] == ']') { i++; return out }
        else return null
    }
}

internal const val MAX_WEB_MESSAGE_NAME_BYTES: Int = 256
internal const val MAX_WEB_MESSAGE_BODY_BYTES: Int = 65_536
internal const val MAX_WEB_EVAL_RESULT_BYTES: Int = 65_536

internal enum class WebScriptAt {
    Start,
    End,
}

internal data class ParsedWebScript(
    val source: String,
    val at: WebScriptAt,
)

/** Normalizes any HTTP/HTTPS URL into an exact `scheme://host[:port]` origin (omitting default ports 80/443). */
internal fun normalizeWebOrigin(raw: String?): String? {
    val trimmed = raw?.trim().orEmpty()
    if (trimmed.isEmpty() || '*' in trimmed) return null
    val uri = runCatching { URI(trimmed) }.getOrNull() ?: return null
    val scheme = uri.scheme?.lowercase() ?: return null
    if (scheme != "http" && scheme != "https") return null
    if (uri.rawUserInfo != null) return null
    val host = uri.host?.lowercase()?.takeIf { it.isNotEmpty() } ?: return null
    val port = uri.port
    if (port < -1 || port == 0 || port > 65535) return null
    val includePort = port > 0 && !((scheme == "http" && port == 80) || (scheme == "https" && port == 443))
    val formattedHost = if (':' in host && !host.startsWith("[")) "[$host]" else host
    return if (includePort) "$scheme://$formattedHost:$port" else "$scheme://$formattedHost"
}

/** Validates and normalizes an exact allowlist origin entry (no wildcards, path, query, fragment, or userinfo). */
internal fun parseExactWebOrigin(raw: String): String? {
    val trimmed = raw.trim()
    if (trimmed.isEmpty() || '*' in trimmed || trimmed.any { it.isWhitespace() }) return null
    val uri = runCatching { URI(trimmed) }.getOrNull() ?: return null
    if (uri.rawUserInfo != null) return null
    if (!uri.rawPath.isNullOrEmpty() || uri.rawQuery != null || uri.rawFragment != null) return null
    return normalizeWebOrigin(trimmed)
}

/** Parses newline-delimited origins or a JSON string array into normalized exact origins (wildcards rejected). */
internal fun parseWebScriptOrigins(raw: String): Set<String> {
    val trimmed = raw.trim()
    if (trimmed.isEmpty()) return emptySet()
    val out = LinkedHashSet<String>()
    if (trimmed.startsWith("[")) {
        val entries = parseJsonStringArray(trimmed) ?: return emptySet()
        for (entry in entries) {
            parseExactWebOrigin(entry)?.let { out.add(it) }
        }
        return out
    }
    for (line in trimmed.lineSequence()) {
        val cleaned = line.trim()
        if (cleaned.isEmpty()) continue
        parseExactWebOrigin(cleaned)?.let { out.add(it) }
    }
    return out
}

internal fun isWebOriginAllowed(url: String?, allowedOrigins: Set<String>): Boolean {
    if (allowedOrigins.isEmpty() || url.isNullOrBlank()) return false
    val origin = normalizeWebOrigin(url) ?: return false
    return origin in allowedOrigins
}

/** Parses a JSON array of `{ source, at = "start" | "end" }` script entries. */
internal fun parseWebScripts(raw: String): List<ParsedWebScript> {
    val trimmed = raw.trim()
    if (trimmed.isEmpty()) return emptyList()
    val records = parseJsonCookieObjects(trimmed) ?: return emptyList()
    val out = ArrayList<ParsedWebScript>(records.size)
    for (rec in records) {
        val source = (rec["source"] as? String)?.takeIf { it.isNotEmpty() } ?: continue
        val at = when ((rec["at"] as? String)?.lowercase()) {
            "start" -> WebScriptAt.Start
            else -> WebScriptAt.End
        }
        out += ParsedWebScript(source = source, at = at)
    }
    return out
}

internal fun classifyAndroidWebError(errorCode: Int): WebOnErrorKind =
    when (errorCode) {
        WebViewClient.ERROR_TIMEOUT -> WebOnErrorKind.Timeout
        else -> WebOnErrorKind.Network
    }

internal fun validateWebMessagePayload(name: String, body: String): Boolean {
    val nameBytes = name.toByteArray(Charsets.UTF_8).size
    if (nameBytes > MAX_WEB_MESSAGE_NAME_BYTES) return false
    val bodyBytes = body.toByteArray(Charsets.UTF_8).size
    return bodyBytes <= MAX_WEB_MESSAGE_BODY_BYTES
}

internal fun jsonQuoteJsString(raw: String): String = buildString(raw.length + 2) {
    append('"')
    for (ch in raw) {
        when (ch) {
            '\\' -> append("\\\\")
            '"' -> append("\\\"")
            '\n' -> append("\\n")
            '\r' -> append("\\r")
            '\t' -> append("\\t")
            '\b' -> append("\\b")
            '\u000C' -> append("\\f")
            '\u2028' -> append("\\u2028")
            '\u2029' -> append("\\u2029")
            else -> {
                if (ch.code < 0x20) {
                    append("\\u")
                    append(ch.code.toString(16).padStart(4, '0'))
                } else {
                    append(ch)
                }
            }
        }
    }
    append('"')
}

internal fun buildWebOriginsJsArray(allowedOrigins: Set<String>): String =
    allowedOrigins.joinToString(separator = ",", prefix = "[", postfix = "]") { jsonQuoteJsString(it) }

internal fun buildAndroidBridgeBootstrapJs(
    allowedOrigins: Set<String>,
    bridgeToken: String,
    useWebMessageListener: Boolean,
): String {
    val originsJs = buildWebOriginsJsArray(allowedOrigins)
    val dispatchJs = if (useWebMessageListener) {
        "if (window.__perigeeChannel && typeof window.__perigeeChannel.postMessage === 'function') { window.__perigeeChannel.postMessage(JSON.stringify({ name: n, body: b })); }"
    } else {
        "if (window.__perigeeNative && typeof window.__perigeeNative.postMessage === 'function') { window.__perigeeNative.postMessage(__tok, n, b); }"
    }
    return buildString {
        append("(function(){")
        append("if(window.top!==window)return;")
        append("var __allowed=").append(originsJs).append(";")
        append("if(__allowed.indexOf(window.location.origin)===-1)return;")
        append("if(window.perigee&&typeof window.perigee.postMessage==='function')return;")
        append("var __tok=").append(jsonQuoteJsString(bridgeToken)).append(";")
        append("Object.defineProperty(window,'perigee',{configurable:false,enumerable:true,value:Object.freeze({postMessage:function(name,value){")
        append("var n=String(name==null?'':name);")
        append("var b=JSON.stringify(value);if(b===undefined)b='null';")
        append("if(b.length>").append(MAX_WEB_MESSAGE_BODY_BYTES).append("){throw new Error('perigee message body exceeds size limit');}")
        append(dispatchJs)
        append("}})});")
        append("})();")
    }
}

internal fun buildWrappedWebScriptJs(
    allowedOrigins: Set<String>,
    source: String,
    idempotentKey: String? = null,
): String {
    val originsJs = buildWebOriginsJsArray(allowedOrigins)
    return buildString {
        append("(function(){")
        append("if(window.top!==window)return;")
        append("var __allowed=").append(originsJs).append(";")
        append("if(__allowed.indexOf(window.location.origin)===-1)return;")
        if (idempotentKey != null) {
            append("var __ran=window.__perigeeRan;")
            append("if(!__ran){__ran=Object.create(null);Object.defineProperty(window,'__perigeeRan',{value:__ran});}")
            append("var __k=").append(jsonQuoteJsString(idempotentKey)).append(";")
            append("if(__ran[__k])return;__ran[__k]=true;")
        }
        append(source)
        append("\n})();")
    }
}

private fun parseJsonStringArray(src: String): List<String>? {
    var i = 0
    val n = src.length
    fun skipWs() { while (i < n && src[i].isWhitespace()) i++ }
    fun readStr(): String? {
        skipWs()
        if (i >= n || src[i] != '"') return null
        i++
        val sb = StringBuilder()
        while (i < n) {
            val c = src[i++]
            if (c == '"') return sb.toString()
            if (c == '\\') {
                if (i >= n) return null
                when (val esc = src[i++]) {
                    '"', '\\', '/' -> sb.append(esc)
                    'b' -> sb.append('\b')
                    'f' -> sb.append('\u000C')
                    'n' -> sb.append('\n')
                    'r' -> sb.append('\r')
                    't' -> sb.append('\t')
                    'u' -> {
                        if (i + 4 > n) return null
                        val code = src.substring(i, i + 4).toIntOrNull(16) ?: return null
                        sb.append(code.toChar())
                        i += 4
                    }
                    else -> sb.append(esc)
                }
            } else {
                sb.append(c)
            }
        }
        return null
    }
    skipWs()
    if (i >= n || src[i] != '[') return null
    i++
    val out = ArrayList<String>()
    while (true) {
        skipWs()
        if (i >= n) return null
        if (src[i] == ']') { i++; return out }
        val entry = readStr() ?: return null
        out += entry
        skipWs()
        if (i < n && src[i] == ',') i++
        else if (i < n && src[i] == ']') { i++; return out }
        else return null
    }
}

private fun parseJsonFlatObject(src: String): Map<String, Any?>? {
    val wrapped = "[$src]"
    return parseJsonCookieObjects(wrapped)?.firstOrNull()
}

/** Optional runtime bridge to `androidx.webkit.WebViewCompat` without a compile-time AndroidX dependency. */
private object AndroidXWebKitReflect {
    fun isFeatureSupported(feature: String): Boolean = runCatching {
        val cls = Class.forName("androidx.webkit.WebViewFeature")
        val method = cls.getMethod("isFeatureSupported", String::class.java)
        (method.invoke(null, feature) as? Boolean) == true
    }.getOrDefault(false)

    fun addDocumentStartJavaScript(webView: WebView, script: String, allowedOrigins: Set<String>): Any? =
        runCatching {
            if (!isFeatureSupported("DOCUMENT_START_SCRIPT")) return null
            val cls = Class.forName("androidx.webkit.WebViewCompat")
            val method = cls.getMethod(
                "addDocumentStartJavaScript",
                WebView::class.java,
                String::class.java,
                Set::class.java,
            )
            method.invoke(null, webView, script, allowedOrigins)
        }.getOrNull()

    fun removeScriptHandler(handler: Any) {
        runCatching {
            handler.javaClass.getMethod("remove").invoke(handler)
        }
    }

    fun addWebMessageListener(
        webView: WebView,
        jsObjectName: String,
        allowedOrigins: Set<String>,
        onMessage: (data: String, sourceOrigin: String?, isMainFrame: Boolean) -> Unit,
    ): Boolean = runCatching {
        if (!isFeatureSupported("WEB_MESSAGE_LISTENER")) return false
        val compatCls = Class.forName("androidx.webkit.WebViewCompat")
        val listenerCls = Class.forName("androidx.webkit.WebViewCompat\$WebMessageListener")
        val proxy = Proxy.newProxyInstance(listenerCls.classLoader, arrayOf(listenerCls)) { _, method, args ->
            if (method.name == "onPostMessage" && args != null && args.size >= 4) {
                val msg = args[1]
                val origin = (args[2] as? Uri)?.toString()
                val isMainFrame = (args[3] as? Boolean) == true
                val data = runCatching { msg?.javaClass?.getMethod("getData")?.invoke(msg) as? String }.getOrNull()
                if (data != null) {
                    onMessage(data, origin, isMainFrame)
                }
            }
            null
        }
        val method = compatCls.getMethod(
            "addWebMessageListener",
            WebView::class.java,
            String::class.java,
            Set::class.java,
            listenerCls,
        )
        method.invoke(null, webView, jsObjectName, allowedOrigins, proxy)
        true
    }.getOrDefault(false)

    fun removeWebMessageListener(webView: WebView, jsObjectName: String) {
        runCatching {
            val compatCls = Class.forName("androidx.webkit.WebViewCompat")
            compatCls.getMethod("removeWebMessageListener", WebView::class.java, String::class.java)
                .invoke(null, webView, jsObjectName)
        }
    }
}

// --- Native Android PdfRenderer View (`@perigee/pdf`) ---

/**
 * Vertically paged PDF viewer backed by Android's built-in [PdfRenderer] with pinch zoom
 * (`0.5x..8.0x`), vertical fling scrolling, bounded page bitmap LRU cache, and `on_page` /
 * `on_zoom` / `on_error` events.
 */
class PerigeePdfView(context: Context) : View(context) {
    private var props: PdfProps = PdfCodec.initial
    private var emitter: ViewEmitter? = null
    private var hostDensity: Float = 1f
    private var themeScope: ViewTheme? = null

    private var activeSource: String = ""
    private var pfd: ParcelFileDescriptor? = null
    private var renderer: PdfRenderer? = null
    private var pageCount: Int = 0
    private var pageRatios: FloatArray = FloatArray(0)
    private var pageHeightsPx: IntArray = IntArray(0)
    private var pageTopsPx: IntArray = IntArray(0)
    private var totalContentHeightPx: Int = 0

    private var currentZoom: Float = 1f
    private var panX: Float = 0f
    private var scrollOffsetY: Float = 0f
    private var currentPage: Int = 0
    private var lastAppliedZoomProp: Double = 1.0
    private var lastAppliedPageProp: Int = 0

    private val pageCache = object : LinkedHashMap<Long, Bitmap>(8, 0.75f, true) {
        override fun removeEldestEntry(eldest: MutableMap.MutableEntry<Long, Bitmap>?): Boolean {
            if (size > MAX_CACHED_PAGES) {
                eldest?.value?.recycle()
                return true
            }
            return false
        }
    }

    private val bgPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    private val pagePaperPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.FILL
        color = Color.WHITE
    }
    private val shadowPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.FILL
        color = 0x22000000
    }
    private val bitmapPaint = Paint(Paint.ANTI_ALIAS_FLAG or Paint.FILTER_BITMAP_FLAG)
    private val srcRect = Rect()
    private val dstRect = RectF()

    private val scroller = OverScroller(context)
    private var velocityTracker: VelocityTracker? = null
    private var lastTouchX = 0f
    private var lastTouchY = 0f
    private var dragging = false
    private val touchSlop = runCatching { ViewConfiguration.get(context).scaledTouchSlop }.getOrDefault(12)
    private val minFling = runCatching { ViewConfiguration.get(context).scaledMinimumFlingVelocity }.getOrDefault(50)
    private val maxFling = runCatching { ViewConfiguration.get(context).scaledMaximumFlingVelocity }.getOrDefault(8000)

    private val scaleDetector = ScaleGestureDetector(
        context,
        object : ScaleGestureDetector.SimpleOnScaleGestureListener() {
            override fun onScale(detector: ScaleGestureDetector): Boolean {
                val prev = currentZoom
                val next = (prev * detector.scaleFactor).coerceIn(0.5f, 8.0f)
                if (next != prev) {
                    val ratio = next / prev
                    scrollOffsetY = ((scrollOffsetY + detector.focusY) * ratio - detector.focusY)
                    panX = ((panX + detector.focusX) * ratio - detector.focusX)
                    currentZoom = next
                    recomputeLayout()
                    clampOffsets()
                    invalidate()
                }
                return true
            }

            override fun onScaleEnd(detector: ScaleGestureDetector) {
                clearBitmapCache()
                emitter?.emit(PdfCodec.onZoom(currentZoom.toDouble()))
                invalidate()
            }
        },
    )

    companion object {
        private const val MAX_CACHED_PAGES = 5
        private const val MAX_BITMAP_DIM_PX = 2048
    }

    fun bindPdf(node: ViewNodeScope<PdfProps>) {
        val next = node.props
        props = next
        emitter = node.emitter
        hostDensity = node.density
        themeScope = node.theme
        applyViewAccessibility(
            this,
            resolveAccessibilityMetadata(
                node.shared,
                defaultLabel = next.label.takeIf { it.isNotBlank() },
                density = node.density,
            ),
        )
        if (next.source != activeSource) {
            activeSource = next.source
            openDocument(next.source, initialPage = next.page, initialZoom = next.zoom)
        } else {
            if (next.zoom != lastAppliedZoomProp) {
                lastAppliedZoomProp = next.zoom
                val targetZoom = next.zoom.toFloat().coerceIn(0.5f, 8.0f)
                if (kotlin.math.abs(targetZoom - currentZoom) > 0.01f) {
                    currentZoom = targetZoom
                    clearBitmapCache()
                    recomputeLayout()
                    clampOffsets()
                }
            }
            if (next.page != lastAppliedPageProp) {
                lastAppliedPageProp = next.page
                jumpToPage(next.page)
            }
        }
        invalidate()
    }

    private fun openDocument(source: String, initialPage: Int, initialZoom: Double) {
        closeDocument()
        lastAppliedZoomProp = initialZoom
        lastAppliedPageProp = initialPage
        currentZoom = initialZoom.toFloat().coerceIn(0.5f, 8.0f)
        panX = 0f
        scrollOffsetY = 0f
        if (source.isBlank()) return
        val file = PerigeePdfSources.resolve(source)
        if (file == null || !file.isFile) {
            emitter?.emit(PdfCodec.onError("PDF source not found"))
            return
        }
        runCatching {
            val fd = ParcelFileDescriptor.open(file, ParcelFileDescriptor.MODE_READ_ONLY)
            val pdf = PdfRenderer(fd)
            pfd = fd
            renderer = pdf
            pageCount = pdf.pageCount
            pageRatios = FloatArray(pageCount) { idx ->
                pdf.openPage(idx).use { p ->
                    val w = p.width.coerceAtLeast(1)
                    val h = p.height.coerceAtLeast(1)
                    h.toFloat() / w.toFloat()
                }
            }
            recomputeLayout()
            currentPage = initialPage.coerceIn(0, (pageCount - 1).coerceAtLeast(0))
            jumpToPage(currentPage)
            emitter?.emit(PdfCodec.onPage(currentPage, pageCount))
        }.onFailure { err ->
            closeDocument()
            emitter?.emit(PdfCodec.onError(err.message ?: "Unable to open PDF"))
        }
    }

    private fun jumpToPage(page: Int) {
        if (pageCount <= 0 || pageTopsPx.isEmpty()) return
        val clamped = page.coerceIn(0, pageCount - 1)
        currentPage = clamped
        val gap = (8f * hostDensity).roundToInt()
        scrollOffsetY = (pageTopsPx[clamped] - gap).toFloat().coerceAtLeast(0f)
        clampOffsets()
    }

    private fun recomputeLayout() {
        val vw = width.coerceAtLeast(1)
        val gap = (8f * hostDensity).roundToInt().coerceAtLeast(2)
        val pageW = ((vw - gap * 2).coerceAtLeast(1) * currentZoom).roundToInt()
        pageHeightsPx = IntArray(pageCount) { i ->
            (pageW * pageRatios[i]).roundToInt().coerceAtLeast(1)
        }
        pageTopsPx = computePdfPageTops(pageHeightsPx, gap)
        totalContentHeightPx = if (pageCount == 0) 0 else pageTopsPx.last() + pageHeightsPx.last() + gap
    }

    private fun clampOffsets() {
        val maxScrollY = (totalContentHeightPx - height).coerceAtLeast(0).toFloat()
        scrollOffsetY = scrollOffsetY.coerceIn(0f, maxScrollY)
        val gap = (8f * hostDensity).roundToInt()
        val pageW = ((width - gap * 2).coerceAtLeast(1) * currentZoom)
        val maxPanX = ((pageW + gap * 2f) - width.toFloat()).coerceAtLeast(0f)
        panX = panX.coerceIn(0f, maxPanX)
    }

    private fun updateVisiblePage() {
        if (pageCount <= 0 || pageTopsPx.isEmpty()) return
        val visible = computePdfVisiblePage(scrollOffsetY.roundToInt(), height, pageTopsPx, pageHeightsPx)
        if (visible != currentPage) {
            currentPage = visible
            lastAppliedPageProp = visible
            emitter?.emit(PdfCodec.onPage(visible, pageCount))
        }
    }

    private fun renderPageBitmap(pageIndex: Int, targetW: Int, targetH: Int): Bitmap? {
        val pdf = renderer ?: return null
        if (pageIndex !in 0 until pageCount) return null
        val scaleDown = maxOf(
            1f,
            targetW.toFloat() / MAX_BITMAP_DIM_PX,
            targetH.toFloat() / MAX_BITMAP_DIM_PX,
        )
        val bw = (targetW / scaleDown).roundToInt().coerceIn(1, MAX_BITMAP_DIM_PX)
        val bh = (targetH / scaleDown).roundToInt().coerceIn(1, MAX_BITMAP_DIM_PX)
        val key = (pageIndex.toLong() shl 32) or ((bw.toLong() and 0xFFFFL) shl 16) or (bh.toLong() and 0xFFFFL)
        pageCache[key]?.takeIf { !it.isRecycled }?.let { return it }
        return runCatching {
            val bmp = Bitmap.createBitmap(bw, bh, Bitmap.Config.ARGB_8888)
            bmp.eraseColor(Color.WHITE)
            pdf.openPage(pageIndex).use { page ->
                page.render(bmp, null, null, PdfRenderer.Page.RENDER_MODE_FOR_DISPLAY)
            }
            pageCache[key] = bmp
            bmp
        }.getOrNull()
    }

    private fun clearBitmapCache() {
        for (bmp in pageCache.values) {
            if (!bmp.isRecycled) bmp.recycle()
        }
        pageCache.clear()
    }

    internal fun closeDocument() {
        clearBitmapCache()
        runCatching { renderer?.close() }
        renderer = null
        runCatching { pfd?.close() }
        pfd = null
        pageCount = 0
        pageRatios = FloatArray(0)
        pageHeightsPx = IntArray(0)
        pageTopsPx = IntArray(0)
        totalContentHeightPx = 0
    }

    override fun onSizeChanged(w: Int, h: Int, oldw: Int, oldh: Int) {
        super.onSizeChanged(w, h, oldw, oldh)
        if (w != oldw) {
            clearBitmapCache()
            recomputeLayout()
            jumpToPage(currentPage)
        } else {
            clampOffsets()
        }
    }

    override fun onDetachedFromWindow() {
        scroller.abortAnimation()
        velocityTracker?.recycle()
        velocityTracker = null
        super.onDetachedFromWindow()
    }

    override fun computeScroll() {
        if (scroller.computeScrollOffset()) {
            panX = scroller.currX.toFloat()
            scrollOffsetY = scroller.currY.toFloat()
            clampOffsets()
            updateVisiblePage()
            postInvalidateOnAnimation()
        }
    }

    override fun onTouchEvent(event: MotionEvent): Boolean {
        scaleDetector.onTouchEvent(event)
        if (velocityTracker == null) velocityTracker = VelocityTracker.obtain()
        velocityTracker?.addMovement(event)
        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN -> {
                if (!scroller.isFinished) scroller.abortAnimation()
                lastTouchX = event.x
                lastTouchY = event.y
                dragging = false
                parent?.requestDisallowInterceptTouchEvent(true)
                return true
            }
            MotionEvent.ACTION_MOVE -> {
                if (!scaleDetector.isInProgress) {
                    val dx = lastTouchX - event.x
                    val dy = lastTouchY - event.y
                    if (!dragging && (kotlin.math.abs(dx) > touchSlop || kotlin.math.abs(dy) > touchSlop)) {
                        dragging = true
                    }
                    if (dragging) {
                        panX += dx
                        scrollOffsetY += dy
                        clampOffsets()
                        updateVisiblePage()
                        invalidate()
                    }
                    lastTouchX = event.x
                    lastTouchY = event.y
                }
                return true
            }
            MotionEvent.ACTION_UP -> {
                if (dragging && !scaleDetector.isInProgress) {
                    velocityTracker?.computeCurrentVelocity(1000, maxFling.toFloat())
                    val vx = -(velocityTracker?.xVelocity ?: 0f).roundToInt()
                    val vy = -(velocityTracker?.yVelocity ?: 0f).roundToInt()
                    if (kotlin.math.abs(vx) > minFling || kotlin.math.abs(vy) > minFling) {
                        val gap = (8f * hostDensity).roundToInt()
                        val pageW = ((width - gap * 2).coerceAtLeast(1) * currentZoom).roundToInt()
                        val maxX = ((pageW + gap * 2) - width).coerceAtLeast(0)
                        val maxY = (totalContentHeightPx - height).coerceAtLeast(0)
                        scroller.fling(panX.roundToInt(), scrollOffsetY.roundToInt(), vx, vy, 0, maxX, 0, maxY)
                        postInvalidateOnAnimation()
                    }
                }
                velocityTracker?.recycle()
                velocityTracker = null
                dragging = false
                return true
            }
            MotionEvent.ACTION_CANCEL -> {
                velocityTracker?.recycle()
                velocityTracker = null
                dragging = false
                return true
            }
        }
        return super.onTouchEvent(event)
    }

    override fun onDraw(canvas: Canvas) {
        val w = width
        val h = height
        if (w <= 0 || h <= 0) return
        val theme = themeScope
        bgPaint.color = theme?.resolve(ColorRole.SurfaceContainer, ColorPart.Fill) ?: 0xFFEAECEF.toInt()
        canvas.drawRect(0f, 0f, w.toFloat(), h.toFloat(), bgPaint)
        if (pageCount <= 0 || pageTopsPx.isEmpty()) return

        val gap = (8f * hostDensity).roundToInt().coerceAtLeast(2)
        val pageW = ((w - gap * 2).coerceAtLeast(1) * currentZoom).roundToInt()
        val leftBase = if (pageW + gap * 2 < w) (w - pageW) * 0.5f else gap - panX
        val viewTop = scrollOffsetY
        val viewBottom = scrollOffsetY + h

        for (i in 0 until pageCount) {
            val top = pageTopsPx[i].toFloat()
            val pageH = pageHeightsPx[i]
            val bottom = top + pageH
            if (bottom < viewTop - pageH * 0.5f || top > viewBottom + pageH * 0.5f) continue
            val drawTop = top - scrollOffsetY
            val drawBottom = drawTop + pageH
            val drawLeft = leftBase
            val drawRight = drawLeft + pageW
            dstRect.set(drawLeft, drawTop + 2f * hostDensity, drawRight, drawBottom + 2f * hostDensity)
            canvas.drawRect(dstRect, shadowPaint)
            dstRect.set(drawLeft, drawTop, drawRight, drawBottom)
            canvas.drawRect(dstRect, pagePaperPaint)
            val bmp = renderPageBitmap(i, pageW, pageH)
            if (bmp != null && !bmp.isRecycled) {
                srcRect.set(0, 0, bmp.width, bmp.height)
                canvas.drawBitmap(bmp, srcRect, dstRect, bitmapPaint)
            }
        }
    }
}

internal object ViewPdfBinding : ViewComponentBinding<PdfProps> {
    override val codec = PdfCodec
    override val id = ViewBuiltinsPlugin.PDF
    override val design = ViewBuiltinsPlugin.DESIGN
    override val behaviors = listOf("pdf")

    override fun createView(context: Context): View = PerigeePdfView(context)

    override fun updateView(view: View, node: ViewNodeScope<PdfProps>) {
        (view as PerigeePdfView).bindPdf(node)
    }

    override fun updatePalette(view: View, node: ViewNodeScope<PdfProps>) {
        view.invalidate()
    }

    override fun destroyView(view: View, node: ViewNodeScope<PdfProps>) {
        (view as PerigeePdfView).closeDocument()
    }
}

// --- Native Android WebView (`@perigee/web`) ---

/**
 * Retained Android [WebView] wrapper with pre-load [CookieManager] injection, desktop mode,
 * imperative navigation commands (`back` / `forward` / `reload` / `stop` / `load:<url>`),
 * origin-scoped user scripts, `window.perigee.postMessage` bridge, `eval` execution,
 * `on_progress`, main-frame `on_error` (`status`, `kind`) with render-process recovery,
 * M3 Expressive pull-to-refresh (`on_refresh`, `refreshing`, `pull_refresh_enabled`),
 * a disk cache for static files (`asset_cache`) and a timeout for stuck loads (`load_timeout_ms`).
 */
class PerigeeWebView(context: Context) : FrameLayout(context) {
    private var webView: WebView = WebView(context)
    private var emitter: ViewEmitter? = null
    private var themeScope: ViewTheme? = null
    private var hostDensity: Float = 1f
    private var destroyed: Boolean = false

    private var lastLoadedUrl: String = ""
    private var currentMainFrameUrl: String = ""
    private var lastCookies: String = ""
    private var lastCommandSeq: Int = 0
    private var lastUserAgent: String = ""
    private var lastDesktopMode: Boolean = false
    private var lastJsEnabled: Boolean = true
    private var defaultUserAgent: String = ""
    private var lastProgress: Int = -1

    // Read by shouldInterceptRequest, which runs outside the UI thread.
    @Volatile
    private var assetRules: List<WebAssetCacheRule> = emptyList()

    @Volatile
    private var mainFrameOrigin: String? = null
    private var lastRawAssetCache: String = ""

    private val loadTimeout = Runnable { loadWatchdog.fire() }
    private val loadWatchdog: WebLoadWatchdog = WebLoadWatchdog(
        arm = { delayMs ->
            removeCallbacks(loadTimeout)
            postDelayed(loadTimeout, delayMs)
        },
        disarm = { removeCallbacks(loadTimeout) },
        onStall = { url ->
            emitter?.emit(
                WebCodec.onError(
                    url = url.ifEmpty { currentActiveUrl() },
                    message = "Web page load timed out",
                    status = null,
                    kind = WebOnErrorKind.Timeout,
                ),
            )
        },
    )

    // Scripting, origin allowlist, and eval state.
    private var lastRawScripts: String = ""
    private var lastRawScriptOrigins: String = ""
    private var parsedScripts: List<ParsedWebScript> = emptyList()
    private var allowedOrigins: Set<String> = emptySet()
    private var bridgeToken: String = UUID.randomUUID().toString()
    private var jsInterfaceAttached: Boolean = false
    private var webMessageListenerAttached: Boolean = false
    private var documentStartHandlers: MutableList<Any> = ArrayList()
    private var usingDocumentStartApi: Boolean = false
    private var lastEvalId: Int = 0
    private val inFlightEvalIds: MutableSet<Int> = LinkedHashSet()

    // Pull-to-refresh state (matching PerigeeScrollView M3 Expressive LoadingIndicator).
    private var isRefreshing: Boolean = false
    private var pullRefreshEnabled: Boolean = true
    private var onRefreshCallback: (() -> Unit)? = null
    private var rawPullPx: Float = 0f
    private var pullingToRefresh: Boolean = false
    private var crossedRefreshThreshold: Boolean = false
    private var touchStartX: Float = 0f
    private var touchStartY: Float = 0f
    private var lastTouchY: Float = 0f
    private val touchSlop: Int = ViewConfiguration.get(context).scaledTouchSlop
    private var refreshDisplayFraction: Float = 0f
    private var refreshScale: Float = 0f
    private var refreshMorphStep: Int = 0
    private var refreshMorphProgress: Float = 0f
    private var refreshMorphRotationDeg: Float = 0f
    private var refreshGlobalRotationDeg: Float = 0f
    private var refreshMorphAnimator: ValueAnimator? = null
    private var refreshRotationAnimator: ValueAnimator? = null
    private var refreshTransitionAnimator: ValueAnimator? = null
    private val refreshContainerPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    private val refreshShapePaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    private val refreshShapePath = Path()

    private inner class NativeMessageBridge {
        @JavascriptInterface
        fun postMessage(token: String?, name: String?, body: String?) {
            if (token == null || token != bridgeToken) return
            val safeName = name ?: ""
            val safeBody = body ?: "null"
            if (!validateWebMessagePayload(safeName, safeBody)) return
            post {
                if (destroyed) return@post
                val activeUrl = currentActiveUrl()
                if (!isWebOriginAllowed(activeUrl, allowedOrigins)) return@post
                emitter?.emit(WebCodec.onMessage(safeName, safeBody))
            }
        }
    }

    private val nativeBridge = NativeMessageBridge()

    companion object {
        private const val DESKTOP_USER_AGENT =
            "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36"
        private const val JS_BRIDGE_NAME = "__perigeeNative"
        private const val WEB_MESSAGE_CHANNEL_NAME = "__perigeeChannel"
    }

    init {
        addView(webView, LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.MATCH_PARENT))
        defaultUserAgent = runCatching { webView.settings.userAgentString }.getOrDefault("")
        configureWebView(webView)
    }

    @SuppressLint("SetJavaScriptEnabled")
    private fun configureWebView(target: WebView) {
        target.settings.apply {
            javaScriptEnabled = lastJsEnabled
            domStorageEnabled = true
            loadWithOverviewMode = true
            useWideViewPort = true
            builtInZoomControls = true
            displayZoomControls = false
            allowFileAccess = false
            allowContentAccess = false
            userAgentString = when {
                lastUserAgent.isNotBlank() -> lastUserAgent
                lastDesktopMode -> DESKTOP_USER_AGENT
                else -> defaultUserAgent
            }
        }
        target.webViewClient = object : WebViewClient() {
            override fun shouldInterceptRequest(view: WebView, request: WebResourceRequest): WebResourceResponse? {
                val rules = assetRules
                if (rules.isEmpty()) return null
                val url = request.url?.toString() ?: return null
                val headers = request.requestHeaders.orEmpty()
                val rule = findWebAssetRule(
                    rules = rules,
                    pageOrigin = mainFrameOrigin,
                    url = url,
                    method = request.method.orEmpty(),
                    isMainFrame = request.isForMainFrame,
                    headers = headers,
                ) ?: return null
                val asset = WebAssetCache.shared(context.cacheDir).load(url, headers, rule) ?: return null
                return WebResourceResponse(asset.mimeType, asset.charset, 200, "OK", emptyMap(), asset.body)
            }

            override fun shouldOverrideUrlLoading(view: WebView, request: WebResourceRequest): Boolean {
                if (view === webView && !destroyed && request.isForMainFrame && !request.isRedirect) {
                    val nextUrl = request.url?.toString().orEmpty()
                    if (isAllowedWebUrl(nextUrl) && !isSameDocumentFragment(currentMainFrameUrl, nextUrl)) {
                        loadWatchdog.requested(nextUrl)
                    }
                }
                return false
            }

            override fun onPageStarted(view: WebView, url: String?, favicon: Bitmap?) {
                if (view !== webView || destroyed) return
                val activeUrl = url ?: view.url.orEmpty()
                currentMainFrameUrl = activeUrl
                mainFrameOrigin = normalizeWebOrigin(activeUrl)
                lastProgress = -1
                loadWatchdog.pageStarted(activeUrl)
                emitNavigate(view, activeUrl, loading = true)
                if (!usingDocumentStartApi && lastJsEnabled) {
                    injectStartScriptsFallback(view, activeUrl)
                }
            }

            override fun onPageFinished(view: WebView, url: String?) {
                if (view !== webView || destroyed) return
                val activeUrl = url ?: view.url.orEmpty()
                currentMainFrameUrl = activeUrl
                loadWatchdog.finished(activeUrl)
                emitNavigate(view, activeUrl, loading = false)
                if (lastJsEnabled) {
                    if (!usingDocumentStartApi) {
                        injectStartScriptsFallback(view, activeUrl)
                    }
                    injectEndScripts(view, activeUrl)
                }
            }

            override fun onReceivedError(
                view: WebView,
                request: WebResourceRequest,
                error: WebResourceError,
            ) {
                if (view !== webView || destroyed) return
                if (request.isForMainFrame) {
                    loadWatchdog.failed()
                    emitter?.emit(
                        WebCodec.onError(
                            url = request.url?.toString().orEmpty(),
                            message = error.description?.toString() ?: "Web load error",
                            status = null,
                            kind = classifyAndroidWebError(error.errorCode),
                        ),
                    )
                }
            }

            override fun onReceivedHttpError(
                view: WebView,
                request: WebResourceRequest,
                errorResponse: WebResourceResponse,
            ) {
                if (view !== webView || destroyed) return
                if (request.isForMainFrame && errorResponse.statusCode >= 400) {
                    val reason = errorResponse.reasonPhrase.orEmpty().ifBlank { "HTTP ${errorResponse.statusCode}" }
                    emitter?.emit(
                        WebCodec.onError(
                            url = request.url?.toString().orEmpty(),
                            message = reason,
                            status = errorResponse.statusCode,
                            kind = WebOnErrorKind.Http,
                        ),
                    )
                }
            }

            override fun onRenderProcessGone(view: WebView, detail: RenderProcessGoneDetail): Boolean {
                if (view !== webView || destroyed) return true
                val lostUrl = currentActiveUrl()
                loadWatchdog.failed()
                val msg = if (detail.didCrash()) {
                    "Web render process crashed"
                } else {
                    "Web render process terminated"
                }
                failInFlightEvals("script: web render process lost")
                emitter?.emit(
                    WebCodec.onError(
                        url = lostUrl,
                        message = msg,
                        status = null,
                        kind = WebOnErrorKind.ProcessLost,
                    ),
                )
                recreateWebView()
                return true
            }
        }
        target.webChromeClient = object : WebChromeClient() {
            override fun onReceivedTitle(view: WebView, title: String?) {
                if (view !== webView || destroyed) return
                emitNavigate(view, view.url.orEmpty(), loading = view.progress < 100, titleOverride = title)
            }

            override fun onProgressChanged(view: WebView, newProgress: Int) {
                if (view !== webView || destroyed) return
                val clamped = newProgress.coerceIn(0, 100)
                loadWatchdog.progress(clamped)
                if (clamped != lastProgress) {
                    lastProgress = clamped
                    emitter?.emit(WebCodec.onProgress(clamped))
                }
            }
        }
        target.setDownloadListener { url, _, contentDisposition, mimeType, _ ->
            if (destroyed) return@setDownloadListener
            // The load became a download, so no page will finish.
            loadWatchdog.failed()
            val filename = runCatching { URLUtil.guessFileName(url, contentDisposition, mimeType) }.getOrDefault("")
            emitter?.emit(WebCodec.onDownload(url.orEmpty(), mimeType.orEmpty(), filename))
        }
    }

    private fun currentActiveUrl(): String {
        val fromView = runCatching { webView.url }.getOrNull().orEmpty()
        return fromView.ifEmpty { currentMainFrameUrl.ifEmpty { lastLoadedUrl } }
    }

    private fun failInFlightEvals(reason: String) {
        if (inFlightEvalIds.isEmpty()) return
        val ids = inFlightEvalIds.toList()
        inFlightEvalIds.clear()
        for (id in ids) {
            emitter?.emit(WebCodec.onEvalResult(id = id, ok = false, result = reason))
        }
    }

    private fun recreateWebView() {
        if (destroyed) return
        val old = webView
        clearDocumentStartHandlers()
        if (webMessageListenerAttached) {
            AndroidXWebKitReflect.removeWebMessageListener(old, WEB_MESSAGE_CHANNEL_NAME)
            webMessageListenerAttached = false
        }
        if (jsInterfaceAttached) {
            runCatching { old.removeJavascriptInterface(JS_BRIDGE_NAME) }
            jsInterfaceAttached = false
        }
        runCatching {
            old.stopLoading()
            removeView(old)
            old.destroy()
        }
        bridgeToken = UUID.randomUUID().toString()
        lastProgress = -1
        mainFrameOrigin = null
        val replacement = WebView(context)
        webView = replacement
        addView(replacement, LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.MATCH_PARENT))
        configureWebView(replacement)
        if (lastCookies.isNotEmpty()) {
            injectCookies(lastCookies, lastLoadedUrl)
        }
        syncScriptBridge()
    }

    private fun clearDocumentStartHandlers() {
        for (handler in documentStartHandlers) {
            AndroidXWebKitReflect.removeScriptHandler(handler)
        }
        documentStartHandlers.clear()
        usingDocumentStartApi = false
    }

    @SuppressLint("JavascriptInterface")
    private fun syncScriptBridge() {
        clearDocumentStartHandlers()
        if (webMessageListenerAttached) {
            AndroidXWebKitReflect.removeWebMessageListener(webView, WEB_MESSAGE_CHANNEL_NAME)
            webMessageListenerAttached = false
        }
        if (jsInterfaceAttached) {
            runCatching { webView.removeJavascriptInterface(JS_BRIDGE_NAME) }
            jsInterfaceAttached = false
        }
        if (allowedOrigins.isEmpty()) return

        val listenerOk = AndroidXWebKitReflect.addWebMessageListener(
            webView = webView,
            jsObjectName = WEB_MESSAGE_CHANNEL_NAME,
            allowedOrigins = allowedOrigins,
        ) { data, sourceOrigin, isMainFrame ->
            if (!isMainFrame) return@addWebMessageListener
            if (!isWebOriginAllowed(sourceOrigin, allowedOrigins)) return@addWebMessageListener
            val parsed = parseJsonFlatObject(data) ?: return@addWebMessageListener
            val msgName = parsed["name"] as? String ?: return@addWebMessageListener
            val msgBody = parsed["body"] as? String ?: "null"
            if (!validateWebMessagePayload(msgName, msgBody)) return@addWebMessageListener
            post {
                if (destroyed) return@post
                emitter?.emit(WebCodec.onMessage(msgName, msgBody))
            }
        }
        webMessageListenerAttached = listenerOk

        if (!listenerOk) {
            runCatching {
                webView.addJavascriptInterface(nativeBridge, JS_BRIDGE_NAME)
                jsInterfaceAttached = true
            }
        }

        val bridgeJs = buildAndroidBridgeBootstrapJs(
            allowedOrigins = allowedOrigins,
            bridgeToken = bridgeToken,
            useWebMessageListener = listenerOk,
        )
        val bridgeHandler = AndroidXWebKitReflect.addDocumentStartJavaScript(webView, bridgeJs, allowedOrigins)
        if (bridgeHandler != null) {
            documentStartHandlers.add(bridgeHandler)
            var allStartOk = true
            for ((index, script) in parsedScripts.withIndex()) {
                if (script.at != WebScriptAt.Start) continue
                val wrapped = buildWrappedWebScriptJs(allowedOrigins, script.source, idempotentKey = "s$index")
                val h = AndroidXWebKitReflect.addDocumentStartJavaScript(webView, wrapped, allowedOrigins)
                if (h != null) {
                    documentStartHandlers.add(h)
                } else {
                    allStartOk = false
                }
            }
            usingDocumentStartApi = allStartOk
        } else {
            usingDocumentStartApi = false
        }
    }

    private fun injectStartScriptsFallback(view: WebView, url: String) {
        if (!isWebOriginAllowed(url, allowedOrigins)) return
        val bridgeJs = buildAndroidBridgeBootstrapJs(
            allowedOrigins = allowedOrigins,
            bridgeToken = bridgeToken,
            useWebMessageListener = webMessageListenerAttached,
        )
        view.evaluateJavascript(bridgeJs, null)
        for ((index, script) in parsedScripts.withIndex()) {
            if (script.at != WebScriptAt.Start) continue
            val wrapped = buildWrappedWebScriptJs(allowedOrigins, script.source, idempotentKey = "s$index")
            view.evaluateJavascript(wrapped, null)
        }
    }

    private fun injectEndScripts(view: WebView, url: String) {
        if (!isWebOriginAllowed(url, allowedOrigins)) return
        if (!usingDocumentStartApi) {
            val bridgeJs = buildAndroidBridgeBootstrapJs(
                allowedOrigins = allowedOrigins,
                bridgeToken = bridgeToken,
                useWebMessageListener = webMessageListenerAttached,
            )
            view.evaluateJavascript(bridgeJs, null)
        }
        for ((index, script) in parsedScripts.withIndex()) {
            if (script.at != WebScriptAt.End) continue
            val wrapped = buildWrappedWebScriptJs(allowedOrigins, script.source, idempotentKey = "e$index")
            view.evaluateJavascript(wrapped, null)
        }
    }

    private fun executeEval(evalId: Int, source: String) {
        if (!lastJsEnabled) {
            emitter?.emit(WebCodec.onEvalResult(id = evalId, ok = false, result = "denied: javascript disabled"))
            return
        }
        val activeUrl = currentActiveUrl()
        if (!isWebOriginAllowed(activeUrl, allowedOrigins)) {
            emitter?.emit(WebCodec.onEvalResult(id = evalId, ok = false, result = "denied: origin not allowed"))
            return
        }
        inFlightEvalIds.add(evalId)
        webView.evaluateJavascript(source) { raw ->
            if (!inFlightEvalIds.remove(evalId) || destroyed) return@evaluateJavascript
            val resultText = raw ?: "null"
            if (resultText.toByteArray(Charsets.UTF_8).size > MAX_WEB_EVAL_RESULT_BYTES) {
                emitter?.emit(
                    WebCodec.onEvalResult(
                        id = evalId,
                        ok = false,
                        result = "limit: eval result exceeds $MAX_WEB_EVAL_RESULT_BYTES bytes",
                    ),
                )
            } else {
                emitter?.emit(WebCodec.onEvalResult(id = evalId, ok = true, result = resultText))
            }
        }
    }

    private fun emitNavigate(view: WebView, url: String, loading: Boolean, titleOverride: String? = null) {
        emitter?.emit(
            WebCodec.onNavigate(
                url = url,
                title = titleOverride ?: view.title.orEmpty(),
                loading = loading,
                canGoBack = view.canGoBack(),
                canGoForward = view.canGoForward(),
            ),
        )
    }

    @SuppressLint("SetJavaScriptEnabled")
    fun bindWeb(node: ViewNodeScope<WebProps>) {
        val props = node.props
        emitter = node.emitter
        themeScope = node.theme
        hostDensity = node.density
        applyViewAccessibility(this, resolveAccessibilityMetadata(node.shared, density = node.density))

        if (props.javascriptEnabled != lastJsEnabled) {
            lastJsEnabled = props.javascriptEnabled
            webView.settings.javaScriptEnabled = props.javascriptEnabled
        }
        if (props.userAgent != lastUserAgent || props.desktopMode != lastDesktopMode) {
            lastUserAgent = props.userAgent
            lastDesktopMode = props.desktopMode
            webView.settings.userAgentString = when {
                props.userAgent.isNotBlank() -> props.userAgent
                props.desktopMode -> DESKTOP_USER_AGENT
                else -> defaultUserAgent
            }
            webView.settings.useWideViewPort = true
            webView.settings.loadWithOverviewMode = true
        }

        if (props.scripts != lastRawScripts || props.scriptOrigins != lastRawScriptOrigins) {
            lastRawScripts = props.scripts
            lastRawScriptOrigins = props.scriptOrigins
            allowedOrigins = parseWebScriptOrigins(props.scriptOrigins)
            parsedScripts = if (allowedOrigins.isNotEmpty()) parseWebScripts(props.scripts) else emptyList()
            syncScriptBridge()
        }

        if (props.assetCache != lastRawAssetCache) {
            lastRawAssetCache = props.assetCache
            assetRules = parseWebAssetCacheRules(props.assetCache)
        }
        loadWatchdog.timeoutMs = props.loadTimeoutMs

        // Inject cookies BEFORE the initial (or updated) load.
        if (props.cookies != lastCookies) {
            lastCookies = props.cookies
            injectCookies(props.cookies, props.url)
        }

        val targetUrl = props.url.trim()
        if (targetUrl.isNotEmpty() && targetUrl != lastLoadedUrl && isAllowedWebUrl(targetUrl)) {
            lastLoadedUrl = targetUrl
            if (!isSameDocumentFragment(currentMainFrameUrl, targetUrl)) {
                loadWatchdog.requested(targetUrl)
            }
            webView.loadUrl(targetUrl)
        }

        if (props.commandSeq > lastCommandSeq) {
            lastCommandSeq = props.commandSeq
            executeCommand(props.command)
        }

        if (props.evalId > lastEvalId) {
            lastEvalId = props.evalId
            executeEval(props.evalId, props.evalSource)
        }

        configureRefresh(
            refreshing = props.refreshing,
            enabled = props.pullRefreshEnabled,
            onRefresh = if (node.emitter.handles(WebCodec.ON_REFRESH)) {
                { node.emit(WebCodec.onRefresh()) }
            } else {
                null
            },
        )
    }

    internal fun refreshPalette(theme: ViewTheme) {
        themeScope = theme
        invalidate()
    }

    private fun configureRefresh(refreshing: Boolean, enabled: Boolean, onRefresh: (() -> Unit)?) {
        val wasRefreshing = isRefreshing
        isRefreshing = refreshing
        pullRefreshEnabled = enabled
        onRefreshCallback = onRefresh
        if (!enabled && pullingToRefresh) {
            pullingToRefresh = false
            rawPullPx = 0f
            crossedRefreshThreshold = false
            if (!refreshing) {
                refreshDisplayFraction = 0f
                refreshScale = 0f
                invalidate()
            }
        }
        if (refreshing && !wasRefreshing) {
            startRefreshMorph()
            animateRefreshTransition(
                fromFraction = refreshDisplayFraction.coerceAtLeast(0f),
                toFraction = 1f,
                fromScale = refreshScale.coerceAtLeast(0f),
                toScale = 1f,
                spring = (themeScope?.motion ?: ViewMotionScheme.Default).defaultSpatial,
                onEnd = null,
            )
        } else if (!refreshing && wasRefreshing) {
            rawPullPx = 0f
            pullingToRefresh = false
            crossedRefreshThreshold = false
            animateRefreshTransition(
                fromFraction = refreshDisplayFraction.coerceAtLeast(1f),
                toFraction = 1f,
                fromScale = refreshScale.coerceAtLeast(0.01f),
                toScale = 0f,
                spring = (themeScope?.motion ?: ViewMotionScheme.Default).defaultSpatial,
                onEnd = {
                    stopRefreshMorph()
                    refreshDisplayFraction = 0f
                    refreshScale = 0f
                    invalidate()
                },
            )
        }
    }

    private fun animateRefreshTransition(
        fromFraction: Float,
        toFraction: Float,
        fromScale: Float,
        toScale: Float,
        spring: Material3SpringSpec,
        onEnd: (() -> Unit)?,
    ) {
        refreshTransitionAnimator?.cancel()
        refreshTransitionAnimator = null
        if (!isAttachedToWindow || !canRunViewAnimators()) {
            refreshDisplayFraction = toFraction
            refreshScale = toScale
            onEnd?.invoke()
            invalidate()
            return
        }
        refreshTransitionAnimator = ValueAnimator.ofFloat(0f, 1f).apply {
            duration = spring.settledDurationMs().coerceIn(180L, 420L)
            interpolator = spring.toInterpolator()
            addUpdateListener { anim ->
                val t = anim.animatedValue as Float
                refreshDisplayFraction = (fromFraction + (toFraction - fromFraction) * t).coerceAtLeast(0f)
                refreshScale = (fromScale + (toScale - fromScale) * t).coerceIn(0f, 1.15f)
                invalidate()
            }
            addListener(
                object : AnimatorListenerAdapter() {
                    private var cancelled = false
                    override fun onAnimationCancel(animation: Animator) {
                        cancelled = true
                    }
                    override fun onAnimationEnd(animation: Animator) {
                        if (refreshTransitionAnimator === animation) refreshTransitionAnimator = null
                        if (!cancelled) {
                            refreshDisplayFraction = toFraction
                            refreshScale = toScale
                            onEnd?.invoke()
                            invalidate()
                        }
                    }
                },
            )
            start()
        }
    }

    private fun startRefreshMorph() {
        if (!isAttachedToWindow || !canRunViewAnimators()) return
        if (refreshMorphAnimator == null) {
            refreshMorphAnimator = ValueAnimator.ofFloat(0f, 1f).apply {
                duration = Material3ExpressiveShapes.MORPH_INTERVAL_MS
                repeatCount = ValueAnimator.INFINITE
                repeatMode = ValueAnimator.RESTART
                interpolator = Material3ExpressiveShapes.MorphInterpolator
                addListener(object : AnimatorListenerAdapter() {
                    override fun onAnimationRepeat(animation: Animator) {
                        refreshMorphStep = (refreshMorphStep + 1) % Material3ExpressiveShapes.IndeterminateSequence.size
                        refreshMorphRotationDeg = (refreshMorphRotationDeg + 90f) % 360f
                    }
                })
                addUpdateListener { anim ->
                    refreshMorphProgress = anim.animatedValue as Float
                    invalidate()
                }
                start()
            }
        }
        if (refreshRotationAnimator == null) {
            refreshRotationAnimator = ValueAnimator.ofFloat(0f, 360f).apply {
                duration = Material3ExpressiveShapes.GLOBAL_ROTATION_DURATION_MS
                repeatCount = ValueAnimator.INFINITE
                repeatMode = ValueAnimator.RESTART
                interpolator = LinearInterpolator()
                addUpdateListener { anim ->
                    refreshGlobalRotationDeg = anim.animatedValue as Float
                }
                start()
            }
        }
    }

    private fun stopRefreshMorph() {
        refreshMorphAnimator?.cancel()
        refreshMorphAnimator = null
        refreshRotationAnimator?.cancel()
        refreshRotationAnimator = null
    }

    override fun onAttachedToWindow() {
        super.onAttachedToWindow()
        if (isRefreshing) {
            refreshDisplayFraction = 1f
            refreshScale = 1f
            startRefreshMorph()
            invalidate()
        }
    }

    override fun onDetachedFromWindow() {
        loadWatchdog.stop()
        refreshTransitionAnimator?.cancel()
        refreshTransitionAnimator = null
        stopRefreshMorph()
        pullingToRefresh = false
        rawPullPx = 0f
        crossedRefreshThreshold = false
        super.onDetachedFromWindow()
    }

    private fun canStartPullRefresh(): Boolean =
        onRefreshCallback != null &&
            pullRefreshEnabled &&
            !isRefreshing &&
            webView.scrollY <= 0 &&
            !webView.canScrollVertically(-1)

    override fun onInterceptTouchEvent(event: MotionEvent): Boolean {
        if (onRefreshCallback == null || !pullRefreshEnabled || isRefreshing) {
            return super.onInterceptTouchEvent(event)
        }
        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN -> {
                touchStartX = event.rawX
                touchStartY = event.rawY
                lastTouchY = event.rawY
                pullingToRefresh = false
                rawPullPx = 0f
                crossedRefreshThreshold = false
            }
            MotionEvent.ACTION_MOVE -> {
                val dy = event.rawY - touchStartY
                val dx = event.rawX - touchStartX
                if (dy > touchSlop && dy > abs(dx) && canStartPullRefresh()) {
                    pullingToRefresh = true
                    lastTouchY = event.rawY
                    parent?.requestDisallowInterceptTouchEvent(true)
                    return true
                }
            }
            MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> {
                pullingToRefresh = false
            }
        }
        return super.onInterceptTouchEvent(event)
    }

    override fun onTouchEvent(event: MotionEvent): Boolean {
        if (!pullingToRefresh) return super.onTouchEvent(event)
        val thresholdPx = PULL_TO_REFRESH_THRESHOLD_DP * hostDensity
        when (event.actionMasked) {
            MotionEvent.ACTION_MOVE -> {
                val deltaY = event.rawY - lastTouchY
                lastTouchY = event.rawY
                rawPullPx = (rawPullPx + deltaY * PULL_TO_REFRESH_DRAG_MULTIPLIER).coerceIn(0f, thresholdPx * 3f)
                val fraction = computePullToRefreshFraction(rawPullPx, thresholdPx)
                refreshDisplayFraction = fraction
                refreshScale = (fraction / 0.65f).coerceIn(0f, 1f)
                if (fraction >= 1f && !crossedRefreshThreshold) {
                    crossedRefreshThreshold = true
                    performHapticFeedback(HapticFeedbackConstants.CLOCK_TICK)
                } else if (fraction < 0.85f) {
                    crossedRefreshThreshold = false
                }
                invalidate()
                return true
            }
            MotionEvent.ACTION_UP -> {
                val fraction = computePullToRefreshFraction(rawPullPx, thresholdPx)
                val trigger = fraction >= 1f
                pullingToRefresh = false
                rawPullPx = 0f
                crossedRefreshThreshold = false
                val spring = (themeScope?.motion ?: ViewMotionScheme.Default).defaultSpatial
                if (trigger) {
                    animateRefreshTransition(
                        fromFraction = fraction,
                        toFraction = 1f,
                        fromScale = refreshScale.coerceAtLeast(0.8f),
                        toScale = 1f,
                        spring = spring,
                        onEnd = null,
                    )
                    onRefreshCallback?.invoke()
                } else if (!isRefreshing) {
                    animateRefreshTransition(
                        fromFraction = fraction,
                        toFraction = 0f,
                        fromScale = refreshScale,
                        toScale = 0f,
                        spring = spring,
                        onEnd = null,
                    )
                }
                invalidate()
                return true
            }
            MotionEvent.ACTION_CANCEL -> {
                pullingToRefresh = false
                rawPullPx = 0f
                crossedRefreshThreshold = false
                if (!isRefreshing) {
                    refreshDisplayFraction = 0f
                    refreshScale = 0f
                }
                invalidate()
                return true
            }
        }
        return true
    }

    override fun dispatchDraw(canvas: Canvas) {
        super.dispatchDraw(canvas)
        if (isRefreshing || refreshDisplayFraction > 0.01f || refreshScale > 0.01f) {
            drawRefreshIndicator(canvas, width.toFloat())
        }
    }

    private fun drawRefreshIndicator(canvas: Canvas, viewportW: Float) {
        val theme = themeScope ?: return
        val tokens = Material3ColorTokens.resolve(theme)
        val scale = refreshScale.coerceIn(0f, 1.15f)
        if (scale <= 0.01f) return
        val thresholdPx = PULL_TO_REFRESH_THRESHOLD_DP * hostDensity
        val containerDiameter = PULL_TO_REFRESH_CONTAINER_DP * hostDensity * scale
        val radius = containerDiameter * 0.5f
        val fraction = if (isRefreshing && !pullingToRefresh && refreshTransitionAnimator == null) {
            1f
        } else {
            refreshDisplayFraction
        }
        val cx = viewportW * 0.5f
        val cy = computePullToRefreshIndicatorCenterY(
            scrollTopPx = 0f,
            distanceFraction = fraction,
            thresholdPx = thresholdPx,
            containerRadiusPx = PULL_TO_REFRESH_CONTAINER_DP * hostDensity * 0.5f,
        )
        val effectiveDark = theme.isEffectiveDark()
        refreshContainerPaint.color = tokens.primaryContainer
        refreshContainerPaint.setShadowLayer(
            6f * hostDensity * scale,
            0f,
            2.5f * hostDensity * scale,
            argbWithAlpha(0xFF000000.toInt(), if (effectiveDark) 0.44f else 0.22f),
        )
        canvas.drawCircle(cx, cy, radius, refreshContainerPaint)
        refreshContainerPaint.clearShadowLayer()

        val activeDiameter = containerDiameter * Material3ExpressiveShapes.ACTIVE_INDICATOR_SCALE
        val seqSize = Material3ExpressiveShapes.IndeterminateSequence.size
        val fromIndex: Int
        val morphProgress: Float
        val rotationDeg: Float
        if (isRefreshing || refreshMorphAnimator != null) {
            fromIndex = refreshMorphStep
            morphProgress = refreshMorphProgress
            rotationDeg = refreshMorphProgress * 90f + refreshMorphRotationDeg + refreshGlobalRotationDeg
        } else {
            val pullMorph = fraction.coerceIn(0f, 1.5f)
            val stepIdx = pullMorph.toInt().coerceIn(0, seqSize - 1)
            fromIndex = stepIdx
            morphProgress = (pullMorph - stepIdx).coerceIn(0f, 1f)
            rotationDeg = fraction * 180f
        }
        Material3ExpressiveShapes.buildMorphedPath(
            fromIndex = fromIndex,
            progress = morphProgress,
            centerX = cx,
            centerY = cy,
            diameter = activeDiameter,
            rotationDeg = rotationDeg,
            outPath = refreshShapePath,
        )
        refreshShapePaint.color = tokens.onPrimaryContainer
        canvas.drawPath(refreshShapePath, refreshShapePaint)
    }

    private fun injectCookies(rawCookies: String, defaultUrl: String) {
        val parsed = parseWebCookies(rawCookies, defaultUrl)
        if (parsed.isEmpty()) return
        runCatching {
            val cm = CookieManager.getInstance()
            cm.setAcceptCookie(true)
            cm.setAcceptThirdPartyCookies(webView, true)
            for (c in parsed) {
                cm.setCookie(c.url, c.header)
            }
            cm.flush()
        }
    }

    private fun executeCommand(raw: String) {
        when (val cmd = parseWebCommand(raw)) {
            // Back and forward can stay inside one document, which reports no end. onPageStarted covers the rest.
            WebCommand.Back -> if (webView.canGoBack()) webView.goBack()
            WebCommand.Forward -> if (webView.canGoForward()) webView.goForward()
            WebCommand.Reload -> {
                // A web view without a page has nothing to reload.
                webView.url?.let { loadWatchdog.requested(it) }
                webView.reload()
            }
            WebCommand.Stop -> {
                loadWatchdog.stop()
                webView.stopLoading()
            }
            is WebCommand.Load -> if (isAllowedWebUrl(cmd.url)) {
                lastLoadedUrl = cmd.url
                if (!isSameDocumentFragment(currentMainFrameUrl, cmd.url)) {
                    loadWatchdog.requested(cmd.url)
                }
                webView.loadUrl(cmd.url)
            }
            null -> {}
        }
    }

    private fun isAllowedWebUrl(url: String): Boolean {
        val scheme = runCatching { Uri.parse(url).scheme?.lowercase() }.getOrNull()
        return scheme == "http" || scheme == "https"
    }

    private fun isSameDocumentFragment(currentUrl: String, nextUrl: String): Boolean =
        nextUrl.contains('#') && currentUrl.isNotEmpty() &&
            nextUrl.substringBefore('#') == currentUrl.substringBefore('#')

    internal fun destroyWebView() {
        destroyed = true
        loadWatchdog.stop()
        assetRules = emptyList()
        mainFrameOrigin = null
        refreshTransitionAnimator?.cancel()
        refreshTransitionAnimator = null
        stopRefreshMorph()
        inFlightEvalIds.clear()
        emitter = null
        clearDocumentStartHandlers()
        if (webMessageListenerAttached) {
            AndroidXWebKitReflect.removeWebMessageListener(webView, WEB_MESSAGE_CHANNEL_NAME)
            webMessageListenerAttached = false
        }
        if (jsInterfaceAttached) {
            runCatching { webView.removeJavascriptInterface(JS_BRIDGE_NAME) }
            jsInterfaceAttached = false
        }
        runCatching {
            webView.stopLoading()
            webView.loadUrl("about:blank")
            removeView(webView)
            webView.destroy()
        }
    }
}

internal object ViewWebBinding : ViewComponentBinding<WebProps> {
    override val codec = WebCodec
    override val id = ViewBuiltinsPlugin.WEB
    override val design = ViewBuiltinsPlugin.DESIGN
    override val behaviors = listOf("web")

    override fun createView(context: Context): View = PerigeeWebView(context)

    override fun updateView(view: View, node: ViewNodeScope<WebProps>) {
        (view as PerigeeWebView).bindWeb(node)
    }

    override fun updatePalette(view: View, node: ViewNodeScope<WebProps>) {
        (view as PerigeeWebView).refreshPalette(node.theme)
    }

    override fun destroyView(view: View, node: ViewNodeScope<WebProps>) {
        (view as PerigeeWebView).destroyWebView()
    }
}
