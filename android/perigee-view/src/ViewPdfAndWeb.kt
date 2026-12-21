package dev.perigee.view

import android.annotation.SuppressLint
import android.content.Context
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.Rect
import android.graphics.RectF
import android.graphics.pdf.PdfRenderer
import android.net.Uri
import android.os.ParcelFileDescriptor
import android.view.MotionEvent
import android.view.ScaleGestureDetector
import android.view.VelocityTracker
import android.view.View
import android.view.ViewConfiguration
import android.webkit.CookieManager
import android.webkit.URLUtil
import android.webkit.WebChromeClient
import android.webkit.WebResourceError
import android.webkit.WebResourceRequest
import android.webkit.WebView
import android.webkit.WebViewClient
import android.widget.FrameLayout
import android.widget.OverScroller
import dev.perigee.api.ColorPart
import dev.perigee.api.ColorRole
import dev.perigee.builtins.generated.PdfCodec
import dev.perigee.builtins.generated.PdfProps
import dev.perigee.builtins.generated.WebCodec
import dev.perigee.builtins.generated.WebProps
import java.io.File
import java.net.URI
import java.util.LinkedHashMap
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
private fun parseJsonCookieObjects(src: String): List<Map<String, Any?>>? {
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
 * `on_navigate`, `on_download` (for handing off downloads to `http.download`), and `on_error`.
 */
class PerigeeWebView(context: Context) : FrameLayout(context) {
    private val webView: WebView = WebView(context)
    private var emitter: ViewEmitter? = null
    private var lastLoadedUrl: String = ""
    private var lastCookies: String = ""
    private var lastCommandSeq: Int = 0
    private var lastUserAgent: String = ""
    private var lastDesktopMode: Boolean = false
    private var lastJsEnabled: Boolean = true
    private var defaultUserAgent: String = ""

    companion object {
        private const val DESKTOP_USER_AGENT =
            "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36"
    }

    init {
        addView(webView, LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.MATCH_PARENT))
        defaultUserAgent = runCatching { webView.settings.userAgentString }.getOrDefault("")
        configureWebView()
    }

    @SuppressLint("SetJavaScriptEnabled")
    private fun configureWebView() {
        webView.settings.apply {
            javaScriptEnabled = true
            domStorageEnabled = true
            loadWithOverviewMode = true
            useWideViewPort = true
            builtInZoomControls = true
            displayZoomControls = false
            allowFileAccess = false
            allowContentAccess = false
        }
        webView.webViewClient = object : WebViewClient() {
            override fun onPageStarted(view: WebView, url: String?, favicon: Bitmap?) {
                emitNavigate(view, url ?: view.url.orEmpty(), loading = true)
            }

            override fun onPageFinished(view: WebView, url: String?) {
                emitNavigate(view, url ?: view.url.orEmpty(), loading = false)
            }

            override fun onReceivedError(
                view: WebView,
                request: WebResourceRequest,
                error: WebResourceError,
            ) {
                if (request.isForMainFrame) {
                    emitter?.emit(
                        WebCodec.onError(
                            request.url?.toString().orEmpty(),
                            error.description?.toString() ?: "Web load error",
                        ),
                    )
                }
            }
        }
        webView.webChromeClient = object : WebChromeClient() {
            override fun onReceivedTitle(view: WebView, title: String?) {
                emitNavigate(view, view.url.orEmpty(), loading = view.progress < 100, titleOverride = title)
            }
        }
        webView.setDownloadListener { url, _, contentDisposition, mimeType, _ ->
            val filename = runCatching { URLUtil.guessFileName(url, contentDisposition, mimeType) }.getOrDefault("")
            emitter?.emit(WebCodec.onDownload(url.orEmpty(), mimeType.orEmpty(), filename))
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

        // Inject cookies BEFORE the initial (or updated) load.
        if (props.cookies != lastCookies) {
            lastCookies = props.cookies
            injectCookies(props.cookies, props.url)
        }

        val targetUrl = props.url.trim()
        if (targetUrl.isNotEmpty() && targetUrl != lastLoadedUrl && isAllowedWebUrl(targetUrl)) {
            lastLoadedUrl = targetUrl
            webView.loadUrl(targetUrl)
        }

        if (props.commandSeq > lastCommandSeq) {
            lastCommandSeq = props.commandSeq
            executeCommand(props.command)
        }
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
            WebCommand.Back -> if (webView.canGoBack()) webView.goBack()
            WebCommand.Forward -> if (webView.canGoForward()) webView.goForward()
            WebCommand.Reload -> webView.reload()
            WebCommand.Stop -> webView.stopLoading()
            is WebCommand.Load -> if (isAllowedWebUrl(cmd.url)) {
                lastLoadedUrl = cmd.url
                webView.loadUrl(cmd.url)
            }
            null -> {}
        }
    }

    private fun isAllowedWebUrl(url: String): Boolean {
        val scheme = runCatching { Uri.parse(url).scheme?.lowercase() }.getOrNull()
        return scheme == "http" || scheme == "https"
    }

    internal fun destroyWebView() {
        emitter = null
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
        view.invalidate()
    }

    override fun destroyView(view: View, node: ViewNodeScope<WebProps>) {
        (view as PerigeeWebView).destroyWebView()
    }
}
