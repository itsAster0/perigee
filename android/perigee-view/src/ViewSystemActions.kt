package dev.perigee.view

import android.app.Activity
import android.content.ClipData
import android.content.ContentValues
import android.content.Intent
import android.hardware.biometrics.BiometricManager
import android.hardware.biometrics.BiometricPrompt
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.CancellationSignal
import android.provider.MediaStore
import android.view.HapticFeedbackConstants
import java.io.File
import java.io.FileInputStream
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean

/** File descriptor passed to [AndroidSystemActions.shareFiles] carrying an optional user-visible display name. */
data class ShareFile(
    val file: File,
    val mimeType: String,
    val displayName: String? = null,
)

/**
 * Lightweight host helper implementing Android OS system actions (`@perigee/system`) and
 * MediaStore export (`@perigee/files` `export`) with zero third-party dependencies:
 * - `openFile`: launches `Intent.ACTION_VIEW` with a `content://` URI from [PerigeeFileProvider]
 *   (or a custom [uriProvider]) and read grant, returning `false` when no installed app can handle
 *   the file.
 * - `share` / `shareFiles`: launches the OS share chooser for text, a single file, or multiple files.
 * - `openUrl`: launches the browser, or Chrome Custom Tabs (`android.support.customtabs.extra.SESSION`)
 *   with automatic browser fallback when `inApp == true`.
 * - `exportToDownloads`: streams a stored file into `MediaStore.Downloads` (API 29+).
 */
class AndroidSystemActions(
    private val activity: Activity,
    private val fileProviderAuthority: String,
    private val uriProvider: ((File) -> Uri)? = null,
    fileStoreRoot: File? = null,
) {
    init {
        if (fileStoreRoot != null) {
            PerigeeFileProvider.configure(fileProviderAuthority, fileStoreRoot)
        }
    }

    /**
     * Opens [file] in an external viewer via `Intent.ACTION_VIEW`. Returns `false` when no app on
     * the device can handle [mimeType]. Safe to call from a Rust worker thread.
     */
    fun openFile(file: File, mimeType: String, displayName: String? = null): Boolean {
        if (!file.exists()) return false
        val uri = runCatching { resolveUri(file, displayName, mimeType) }.getOrNull() ?: return false
        val intent = buildOpenFileIntent(uri, mimeType)
        return runOnUiAndWait {
            val pm = activity.packageManager
            if (intent.resolveActivity(pm) == null) {
                false
            } else {
                runCatching {
                    activity.startActivity(intent)
                    true
                }.getOrDefault(false)
            }
        }
    }

    /**
     * Opens the Android share sheet for [files] (pairs of `(File, mimeType)`), optional [text],
     * and optional chooser [title]. Returns `true` if the share sheet was launched.
     */
    fun share(
        files: List<Pair<File, String>> = emptyList(),
        text: String? = null,
        title: String? = null,
    ): Boolean = shareFiles(
        files = files.map { (file, mime) -> ShareFile(file, mime, null) },
        text = text,
        title = title,
    )

    /**
     * Opens the Android share sheet for [files] (each carrying an optional user-visible
     * [ShareFile.displayName]), optional [text], and optional chooser [title].
     */
    fun shareFiles(
        files: List<ShareFile> = emptyList(),
        text: String? = null,
        title: String? = null,
    ): Boolean {
        val resolvedUris = ArrayList<Pair<Uri, String>>(files.size)
        for (entry in files) {
            if (!entry.file.exists()) return false
            val uri = runCatching {
                resolveUri(entry.file, entry.displayName, entry.mimeType)
            }.getOrNull() ?: return false
            resolvedUris += uri to entry.mimeType
        }
        val shareIntent = buildShareIntent(resolvedUris, text, title) ?: return false
        val chooser = Intent.createChooser(shareIntent, title)
        return runOnUiAndWait {
            runCatching {
                activity.startActivity(chooser)
                true
            }.getOrDefault(false)
        }
    }

    private fun resolveUri(file: File, displayName: String?, mimeType: String?): Uri {
        val custom = uriProvider
        if (custom != null) return custom(file)
        if (PerigeeFileProvider.isConfigured(fileProviderAuthority)) {
            return PerigeeFileProvider.getUriForFile(fileProviderAuthority, file, displayName, mimeType)
        }
        return runCatching {
            resolveAndroidxFileProviderUri(activity, fileProviderAuthority, file)
        }.getOrElse {
            PerigeeFileProvider.getUriForFile(fileProviderAuthority, file, displayName, mimeType)
        }
    }

    /**
     * Opens [url] in the system browser, or in a Custom Tab when [inApp] is `true` (falling back
     * to the system browser if no Custom Tabs provider is installed).
     */
    fun openUrl(url: String, inApp: Boolean = false): Boolean {
        val intent = buildOpenUrlIntent(url, inApp) ?: return false
        return runOnUiAndWait {
            runCatching {
                activity.startActivity(intent)
                true
            }.getOrDefault(false)
        }
    }

    /**
     * Copies [file] into user-visible `MediaStore.Downloads` (Android 10+ / API 29+).
     * Returns `true` on success, `false` on older API levels or I/O failure.
     */
    fun exportToDownloads(file: File, displayName: String, mimeType: String): Boolean {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.Q || !file.exists()) return false
        val resolver = activity.contentResolver
        val values = ContentValues().apply {
            put(MediaStore.MediaColumns.DISPLAY_NAME, displayName)
            put(MediaStore.MediaColumns.MIME_TYPE, mimeType.ifBlank { "application/octet-stream" })
            put(MediaStore.Downloads.IS_PENDING, 1)
        }
        val uri = resolver.insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI, values) ?: return false
        return runCatching {
            resolver.openOutputStream(uri)?.use { out ->
                FileInputStream(file).use { input ->
                    val buf = ByteArray(64 * 1024)
                    while (true) {
                        val read = input.read(buf)
                        if (read <= 0) break
                        out.write(buf, 0, read)
                    }
                    out.flush()
                }
            } ?: error("unable to open MediaStore output stream")
            val finish = ContentValues().apply { put(MediaStore.Downloads.IS_PENDING, 0) }
            resolver.update(uri, finish, null, null)
            true
        }.getOrElse {
            runCatching { resolver.delete(uri, null, null) }
            false
        }
    }

    /**
     * Triggers a platform haptic feedback event (`tick`, `toggle_on`, `toggle_off`, `confirm`,
     * `reject`, `threshold`, `long_press`, `open`) on the host activity's window decor view.
     */
    fun haptic(kind: String): Boolean {
        val constant = resolveHapticConstant(kind)
        return runOnUiAndWait {
            val decor = activity.window?.decorView ?: return@runOnUiAndWait false
            decor.performHapticFeedback(constant)
        }
    }

    /**
     * Prompts the user to authenticate via platform biometrics or device credential (PIN/pattern/password)
     * using Android's built-in `BiometricPrompt` (API 29+, zero third-party dependencies).
     * Blocks the calling worker thread until authentication succeeds, fails, or is cancelled.
     */
    fun confirmDeviceOwner(reason: String): Boolean {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.Q) return false
        val result = AtomicBoolean(false)
        val latch = CountDownLatch(1)
        val promptTitle = reason.trim().ifEmpty { "Confirm your identity" }
        activity.runOnUiThread {
            runCatching {
                val builder = BiometricPrompt.Builder(activity)
                    .setTitle(promptTitle)
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                    builder.setAllowedAuthenticators(
                        BiometricManager.Authenticators.BIOMETRIC_WEAK or
                            BiometricManager.Authenticators.DEVICE_CREDENTIAL,
                    )
                } else {
                    @Suppress("DEPRECATION")
                    builder.setDeviceCredentialAllowed(true)
                }
                val prompt = builder.build()
                val cancel = CancellationSignal()
                prompt.authenticate(
                    cancel,
                    activity.mainExecutor,
                    object : BiometricPrompt.AuthenticationCallback() {
                        override fun onAuthenticationSucceeded(authResult: BiometricPrompt.AuthenticationResult?) {
                            result.set(true)
                            latch.countDown()
                        }

                        override fun onAuthenticationError(errorCode: Int, errString: CharSequence?) {
                            result.set(false)
                            latch.countDown()
                        }
                    },
                )
            }.onFailure {
                result.set(false)
                latch.countDown()
            }
        }
        latch.await(120L, TimeUnit.SECONDS)
        return result.get()
    }

    private fun runOnUiAndWait(action: () -> Boolean): Boolean {
        val result = AtomicBoolean(false)
        val latch = CountDownLatch(1)
        activity.runOnUiThread {
            try {
                result.set(action())
            } finally {
                latch.countDown()
            }
        }
        latch.await(15L, TimeUnit.SECONDS)
        return result.get()
    }

    companion object {
        private const val EXTRA_CUSTOM_TABS_SESSION = "android.support.customtabs.extra.SESSION"

        internal fun resolveHapticConstant(kind: String): Int = when (kind) {
            "tick" -> HapticFeedbackConstants.CLOCK_TICK
            "toggle_on" -> if (Build.VERSION.SDK_INT >= 34) HapticFeedbackConstants.TOGGLE_ON else HapticFeedbackConstants.VIRTUAL_KEY
            "toggle_off" -> if (Build.VERSION.SDK_INT >= 34) HapticFeedbackConstants.TOGGLE_OFF else HapticFeedbackConstants.VIRTUAL_KEY
            "confirm" -> if (Build.VERSION.SDK_INT >= 30) HapticFeedbackConstants.CONFIRM else HapticFeedbackConstants.VIRTUAL_KEY
            "reject" -> if (Build.VERSION.SDK_INT >= 30) HapticFeedbackConstants.REJECT else HapticFeedbackConstants.LONG_PRESS
            "threshold" -> if (Build.VERSION.SDK_INT >= 30) HapticFeedbackConstants.GESTURE_START else HapticFeedbackConstants.CLOCK_TICK
            "long_press" -> HapticFeedbackConstants.LONG_PRESS
            "open" -> if (Build.VERSION.SDK_INT >= 30) HapticFeedbackConstants.GESTURE_START else HapticFeedbackConstants.KEYBOARD_TAP
            else -> HapticFeedbackConstants.CLOCK_TICK
        }

        internal fun commonMimeType(mimes: List<String>): String {
            val cleaned = mimes.map(String::trim).filter(String::isNotEmpty)
            if (cleaned.isEmpty()) return "*/*"
            val first = cleaned[0]
            if (cleaned.all { it.equals(first, ignoreCase = true) }) return first
            val prefix = first.substringBefore('/', "")
            if (prefix.isNotEmpty() && cleaned.all { it.substringBefore('/', "").equals(prefix, ignoreCase = true) }) {
                return "$prefix/*"
            }
            return "*/*"
        }

        internal fun buildOpenFileIntent(uri: Uri, mimeType: String): Intent =
            Intent(Intent.ACTION_VIEW).apply {
                setDataAndType(uri, mimeType.ifBlank { "*/*" })
                addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
            }

        internal fun buildShareIntent(
            files: List<Pair<Uri, String>>,
            text: String?,
            title: String?,
        ): Intent? {
            if (files.isEmpty() && text.isNullOrEmpty()) return null
            return when (files.size) {
                0 -> Intent(Intent.ACTION_SEND).apply {
                    type = "text/plain"
                    putExtra(Intent.EXTRA_TEXT, text)
                    if (!title.isNullOrBlank()) putExtra(Intent.EXTRA_SUBJECT, title)
                }
                1 -> {
                    val (uri, mime) = files[0]
                    Intent(Intent.ACTION_SEND).apply {
                        type = mime.ifBlank { "*/*" }
                        putExtra(Intent.EXTRA_STREAM, uri)
                        if (!text.isNullOrEmpty()) putExtra(Intent.EXTRA_TEXT, text)
                        if (!title.isNullOrBlank()) putExtra(Intent.EXTRA_SUBJECT, title)
                        clipData = ClipData.newRawUri(title ?: "file", uri)
                        addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
                    }
                }
                else -> {
                    val uris = ArrayList<Uri>(files.size)
                    val mimes = ArrayList<String>(files.size)
                    var clip: ClipData? = null
                    for ((uri, mime) in files) {
                        uris += uri
                        mimes += mime
                        if (clip == null) {
                            clip = ClipData.newRawUri(title ?: "files", uri)
                        } else {
                            clip.addItem(ClipData.Item(uri))
                        }
                    }
                    Intent(Intent.ACTION_SEND_MULTIPLE).apply {
                        type = commonMimeType(mimes)
                        putParcelableArrayListExtra(Intent.EXTRA_STREAM, uris)
                        if (!text.isNullOrEmpty()) putExtra(Intent.EXTRA_TEXT, text)
                        if (!title.isNullOrBlank()) putExtra(Intent.EXTRA_SUBJECT, title)
                        clipData = clip
                        addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
                    }
                }
            }
        }

        internal fun buildOpenUrlIntent(url: String, inApp: Boolean): Intent? {
            val trimmed = url.trim()
            if (trimmed.isEmpty()) return null
            val uri = runCatching { Uri.parse(trimmed) }.getOrNull() ?: return null
            return Intent(Intent.ACTION_VIEW, uri).apply {
                if (inApp) {
                    val extras = Bundle().apply { putBinder(EXTRA_CUSTOM_TABS_SESSION, null) }
                    putExtras(extras)
                }
            }
        }

        private fun resolveAndroidxFileProviderUri(activity: Activity, authority: String, file: File): Uri {
            // Optional reflective fallback for host apps that explicitly configure AndroidX FileProvider.
            val providerClass = Class.forName("androidx.core.content.FileProvider")
            val method = providerClass.getMethod(
                "getUriForFile",
                android.content.Context::class.java,
                String::class.java,
                File::class.java,
            )
            return method.invoke(null, activity, authority, file) as Uri
        }
    }
}
