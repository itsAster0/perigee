package dev.perigee.view

import android.Manifest
import android.app.Activity
import android.app.KeyguardManager
import android.content.ClipData
import android.content.ClipDescription
import android.content.ClipboardManager
import android.content.ContentValues
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.credentials.CreateCredentialException
import android.credentials.CreateCredentialRequest
import android.credentials.CreateCredentialResponse
import android.credentials.CredentialManager
import android.credentials.CredentialOption
import android.credentials.GetCredentialException
import android.credentials.GetCredentialRequest
import android.credentials.GetCredentialResponse
import android.hardware.biometrics.BiometricManager
import android.hardware.biometrics.BiometricPrompt
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.CancellationSignal
import android.os.OutcomeReceiver
import android.os.ParcelFileDescriptor
import android.os.PersistableBundle
import android.print.PageRange
import android.print.PrintAttributes
import android.print.PrintDocumentAdapter
import android.print.PrintDocumentInfo
import android.print.PrintManager
import android.provider.MediaStore
import android.provider.Settings
import android.util.Log
import android.view.HapticFeedbackConstants
import android.view.autofill.AutofillManager
import java.io.File
import java.io.FileInputStream
import java.io.FileOutputStream
import java.io.OutputStream
import java.util.concurrent.CountDownLatch
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicReference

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
 * - `printFile`: opens Android's system print sheet via [PrintManager] on the host [Activity],
 *   streaming the stored file off the main thread in [PrintDocumentAdapter.onWrite].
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
     * Opens Android's system print dialog for [file] using `PrintManager` on the host [Activity].
     * Streams [file] off the main thread in `PrintDocumentAdapter.onWrite` and reports failures via
     * the adapter callback. Returns `false` when the file is missing or printing is unavailable.
     */
    fun printFile(file: File, mimeType: String, displayName: String? = null): Boolean {
        if (!file.exists() || !file.isFile) return false
        val jobName = sanitizePrintDocumentName(displayName, file.name)
        val contentType = resolvePrintContentType(mimeType)
        val adapter = FilePrintDocumentAdapter(file, jobName, contentType)
        return runOnUiAndWait {
            if (activity.isFinishing || activity.isDestroyed) return@runOnUiAndWait false
            val printManager = activity.getSystemService(Context.PRINT_SERVICE) as? PrintManager
                ?: return@runOnUiAndWait false
            runCatching {
                val job: android.print.PrintJob? = printManager.print(jobName, adapter, null)
                job != null
            }.getOrDefault(false)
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
     * Opens one of this app's own OS settings pages (`"details"`, `"notifications"`, or
     * `"promoted_notifications"`), falling back to `"details"` when a narrower page isn't
     * available.
     */
    @JvmOverloads
    fun openAppSettings(page: String = "details"): Boolean {
        val intents = buildAppSettingsIntents(activity.packageName, page)
        return runOnUiAndWait {
            if (activity.isFinishing || activity.isDestroyed) return@runOnUiAndWait false
            for (intent in intents) {
                if (runCatching { activity.startActivity(intent); true }.getOrDefault(false)) {
                    return@runOnUiAndWait true
                }
            }
            false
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
    @JvmOverloads
    fun confirmDeviceOwner(reason: String, passWithoutLock: Boolean = false): Boolean =
        when (confirmDeviceOwnerStatus(reason)) {
            "passed" -> true
            "no_lock" -> passWithoutLock
            else -> false
        }

    /**
     * Prompts the user to authenticate via platform biometrics or device credential and returns a
     * structured status: `"passed"`, `"cancelled"`, `"no_lock"`, or `"unavailable"`.
     * The app's manifest must declare `android.permission.USE_BIOMETRIC`.
     */
    fun confirmDeviceOwnerStatus(reason: String): String {
        val keyguard = activity.getSystemService(Context.KEYGUARD_SERVICE) as? KeyguardManager
        if (keyguard != null && !keyguard.isDeviceSecure) {
            return "no_lock"
        }
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.Q) {
            return "unavailable"
        }
        if (activity.checkSelfPermission(Manifest.permission.USE_BIOMETRIC) != PackageManager.PERMISSION_GRANTED) {
            // Android shows no prompt without it, which looks like a device that can't do it.
            Log.e("Perigee", "confirm_device_owner needs android.permission.USE_BIOMETRIC in the app's manifest")
            return "unavailable"
        }
        val result = AtomicReference("unavailable")
        val latch = CountDownLatch(1)
        val cancel = CancellationSignal()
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
                prompt.authenticate(
                    cancel,
                    activity.mainExecutor,
                    object : BiometricPrompt.AuthenticationCallback() {
                        override fun onAuthenticationSucceeded(authResult: BiometricPrompt.AuthenticationResult?) {
                            result.set("passed")
                            latch.countDown()
                        }

                        override fun onAuthenticationError(errorCode: Int, errString: CharSequence?) {
                            result.set(classifyBiometricError(errorCode))
                            latch.countDown()
                        }
                    },
                )
            }.onFailure {
                Log.e("Perigee", "confirm_device_owner failed", it)
                result.set("unavailable")
                latch.countDown()
            }
        }
        if (!latch.await(120L, TimeUnit.SECONDS)) {
            // Nobody waits for the answer any more, so the prompt must not stay.
            cancel.cancel()
            return "cancelled"
        }
        return result.get()
    }

    /**
     * Offers to save a username/password pair into Android's Credential Manager (`CreateCredentialRequest`
     * with password credential type on API 34+), falling back to `AutofillManager.commit()` on API 26–33.
     * Blocks the calling worker thread until accepted, dismissed, or timed out.
     */
    fun saveCredentials(username: String, password: String): Boolean {
        if (username.isBlank() || password.isEmpty()) return false
        if (Build.VERSION.SDK_INT >= 34) {
            val manager = activity.getSystemService(CredentialManager::class.java)
            if (manager != null) {
                val result = AtomicBoolean(false)
                val latch = CountDownLatch(1)
                val data = Bundle().apply {
                    putString(CREDENTIAL_KEY_ID, username)
                    putString(CREDENTIAL_KEY_PASSWORD, password)
                }
                val candidateData = Bundle()
                val request = CreateCredentialRequest.Builder(
                    TYPE_PASSWORD_CREDENTIAL,
                    data,
                    candidateData,
                )
                    .setIsSystemProviderRequired(false)
                    .setAlwaysSendAppInfoToProvider(true)
                    .build()
                val cancel = CancellationSignal()
                activity.runOnUiThread {
                    runCatching {
                        manager.createCredential(
                            activity,
                            request,
                            cancel,
                            activity.mainExecutor,
                            object : OutcomeReceiver<CreateCredentialResponse, CreateCredentialException> {
                                override fun onResult(response: CreateCredentialResponse) {
                                    result.set(true)
                                    latch.countDown()
                                }

                                override fun onError(error: CreateCredentialException) {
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
                latch.await(60L, TimeUnit.SECONDS)
                return result.get()
            }
        }
        return runOnUiAndWait {
            val afm = activity.getSystemService(AutofillManager::class.java)
            if (afm != null && afm.isEnabled) {
                afm.commit()
                true
            } else {
                false
            }
        }
    }

    /**
     * Prompts Android's Credential Manager (API 34+) to pick a saved password credential.
     * Returns `(username, password)` or `null` if cancelled, unavailable, or none saved.
     */
    @JvmOverloads
    fun pickCredentials(domain: String? = null): Pair<String, String>? {
        if (Build.VERSION.SDK_INT < 34) return null
        val manager = activity.getSystemService(CredentialManager::class.java) ?: return null
        val result = AtomicReference<Pair<String, String>?>(null)
        val latch = CountDownLatch(1)
        val retrievalData = Bundle().apply {
            if (!domain.isNullOrBlank()) {
                putString(CREDENTIAL_KEY_DOMAIN, domain.trim())
            }
        }
        val candidateData = Bundle()
        val option = CredentialOption.Builder(
            TYPE_PASSWORD_CREDENTIAL,
            retrievalData,
            candidateData,
        )
            .setIsSystemProviderRequired(false)
            .build()
        val request = GetCredentialRequest.Builder(Bundle())
            .addCredentialOption(option)
            .build()
        val cancel = CancellationSignal()
        activity.runOnUiThread {
            runCatching {
                manager.getCredential(
                    activity,
                    request,
                    cancel,
                    activity.mainExecutor,
                    object : OutcomeReceiver<GetCredentialResponse, GetCredentialException> {
                        override fun onResult(response: GetCredentialResponse) {
                            val data = response.credential.data
                            val id = data.getString(CREDENTIAL_KEY_ID)
                            val pwd = data.getString(CREDENTIAL_KEY_PASSWORD)
                            if (!id.isNullOrEmpty() && !pwd.isNullOrEmpty()) {
                                result.set(id to pwd)
                            }
                            latch.countDown()
                        }

                        override fun onError(error: GetCredentialException) {
                            result.set(null)
                            latch.countDown()
                        }
                    },
                )
            }.onFailure {
                result.set(null)
                latch.countDown()
            }
        }
        latch.await(60L, TimeUnit.SECONDS)
        return result.get()
    }

    /**
     * Copies plain UTF-8 text to Android's system clipboard. Marks the clip as
     * sensitive (`ClipDescription.EXTRA_IS_SENSITIVE`) on API 33+ when [sensitive] is true so
     * clipboard previews hide passwords/tokens.
     */
    @JvmOverloads
    fun copyText(text: String, label: String? = null, sensitive: Boolean = false): Boolean {
        if (text.isEmpty()) return false
        return runOnUiAndWait {
            val clipboard = activity.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager
                ?: return@runOnUiAndWait false
            val clip = ClipData.newPlainText(label?.ifBlank { "Copied text" } ?: "Copied text", text)
            if (sensitive && Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                clip.description.extras = PersistableBundle().apply {
                    putBoolean(ClipDescription.EXTRA_IS_SENSITIVE, true)
                }
            }
            clipboard.setPrimaryClip(clip)
            true
        }
    }

    /**
     * Reads plain text from Android's system clipboard, or `null` when it is empty, holds something
     * else or can't be read. Android shows the user every read and allows only the focused app one,
     * so nothing else may read the clipboard, and nothing keeps the result.
     */
    fun readText(): String? = runOnUiAndWait(null) {
        val clipboard = activity.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager
        runCatching {
            // Looking at the description is no read, so a copied image causes no notice.
            if (clipboard?.primaryClipDescription?.hasMimeType("text/*") != true) return@runCatching null
            clipboard.primaryClip?.takeIf { it.itemCount > 0 }?.getItemAt(0)?.text?.toString()?.ifEmpty { null }
        }.getOrNull()
    }

    private fun runOnUiAndWait(action: () -> Boolean): Boolean = runOnUiAndWait(false, action)

    private fun <T> runOnUiAndWait(fallback: T, action: () -> T): T {
        val result = AtomicReference(fallback)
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

    private class FilePrintDocumentAdapter(
        private val file: File,
        private val documentName: String,
        private val contentType: Int,
    ) : PrintDocumentAdapter() {
        private var hasLaidOut = false

        override fun onLayout(
            oldAttributes: PrintAttributes?,
            newAttributes: PrintAttributes?,
            cancellationSignal: CancellationSignal?,
            callback: LayoutResultCallback,
            extras: Bundle?,
        ) {
            if (cancellationSignal?.isCanceled == true) {
                callback.onLayoutCancelled()
                return
            }
            if (!file.exists() || !file.isFile) {
                callback.onLayoutFailed("File is no longer available for printing")
                return
            }
            val info = PrintDocumentInfo.Builder(documentName)
                .setContentType(contentType)
                .setPageCount(PrintDocumentInfo.PAGE_COUNT_UNKNOWN)
                .build()
            val changed = !hasLaidOut || newAttributes != oldAttributes
            hasLaidOut = true
            callback.onLayoutFinished(info, changed)
        }

        override fun onWrite(
            pages: Array<out PageRange>?,
            destination: ParcelFileDescriptor,
            cancellationSignal: CancellationSignal?,
            callback: WriteResultCallback,
        ) {
            if (cancellationSignal?.isCanceled == true) {
                callback.onWriteCancelled()
                return
            }
            printIoExecutor.execute {
                try {
                    val completed = FileOutputStream(destination.fileDescriptor).use { output ->
                        copyFileForPrint(file, output) { cancellationSignal?.isCanceled == true }
                    }
                    runCatching {
                        if (completed) {
                            callback.onWriteFinished(arrayOf(PageRange.ALL_PAGES))
                        } else {
                            callback.onWriteCancelled()
                        }
                    }
                } catch (err: Throwable) {
                    runCatching {
                        if (cancellationSignal?.isCanceled == true) {
                            callback.onWriteCancelled()
                        } else {
                            callback.onWriteFailed(err.message ?: "Failed to write print document")
                        }
                    }
                }
            }
        }
    }

    internal data class AppSettingsTarget(
        val action: String,
        val packageUri: String? = null,
        val packageExtra: String? = null,
    )

    companion object {
        private val printIoExecutor = Executors.newSingleThreadExecutor { runnable ->
            Thread(runnable, "perigee-print-io").apply { isDaemon = true }
        }
        private const val EXTRA_CUSTOM_TABS_SESSION = "android.support.customtabs.extra.SESSION"
        private const val TYPE_PASSWORD_CREDENTIAL = "android.credentials.TYPE_PASSWORD_CREDENTIAL"
        private const val CREDENTIAL_KEY_ID = "androidx.credentials.BUNDLE_KEY_ID"
        private const val CREDENTIAL_KEY_PASSWORD = "androidx.credentials.BUNDLE_KEY_PASSWORD"
        private const val CREDENTIAL_KEY_DOMAIN = "dev.perigee.credential.DOMAIN"

        internal fun sanitizePrintDocumentName(displayName: String?, fallbackName: String): String {
            val raw = displayName?.takeIf { it.isNotBlank() } ?: fallbackName
            val tail = raw.substringAfterLast('/').substringAfterLast('\\')
            val cleaned = buildString(tail.length) {
                for (ch in tail) {
                    if (!ch.isISOControl() && ch != '/' && ch != '\\') append(ch)
                }
            }.trim()
            return if (cleaned.isEmpty() || cleaned == "." || cleaned == "..") "Document" else cleaned.take(180)
        }

        internal fun resolvePrintContentType(mimeType: String): Int =
            if (mimeType.trim().startsWith("image/", ignoreCase = true)) {
                PrintDocumentInfo.CONTENT_TYPE_PHOTO
            } else {
                PrintDocumentInfo.CONTENT_TYPE_DOCUMENT
            }

        internal fun copyFileForPrint(
            source: File,
            output: OutputStream,
            isCancelled: () -> Boolean,
        ): Boolean {
            if (isCancelled()) return false
            FileInputStream(source).use { input ->
                val buf = ByteArray(64 * 1024)
                while (true) {
                    if (isCancelled()) return false
                    val read = input.read(buf)
                    if (read <= 0) break
                    if (isCancelled()) return false
                    output.write(buf, 0, read)
                }
                output.flush()
            }
            return !isCancelled()
        }

        internal fun classifyBiometricError(errorCode: Int): String = when (errorCode) {
            BiometricPrompt.BIOMETRIC_ERROR_NO_DEVICE_CREDENTIAL -> "no_lock"
            BiometricPrompt.BIOMETRIC_ERROR_CANCELED,
            BiometricPrompt.BIOMETRIC_ERROR_USER_CANCELED,
            13, // BIOMETRIC_ERROR_NEGATIVE_BUTTON (not exposed as a constant on framework BiometricPrompt)
            -> "cancelled"
            else -> "unavailable"
        }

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

        /**
         * Pure target descriptor list for [page] (`"details"`, `"notifications"`, or
         * `"promoted_notifications"`), ending in `ACTION_APPLICATION_DETAILS_SETTINGS`.
         */
        internal fun resolveAppSettingsTargets(
            packageName: String,
            page: String,
            sdkInt: Int = Build.VERSION.SDK_INT,
        ): List<AppSettingsTarget> {
            val details = AppSettingsTarget(
                action = Settings.ACTION_APPLICATION_DETAILS_SETTINGS,
                packageUri = "package:$packageName",
            )
            return when (page) {
                "notifications" -> listOf(
                    AppSettingsTarget(
                        action = Settings.ACTION_APP_NOTIFICATION_SETTINGS,
                        packageExtra = packageName,
                    ),
                    details,
                )
                "promoted_notifications" -> if (sdkInt >= 36) {
                    listOf(
                        AppSettingsTarget(
                            action = Settings.ACTION_APP_NOTIFICATION_PROMOTION_SETTINGS,
                            packageExtra = packageName,
                        ),
                        details,
                    )
                } else {
                    listOf(details)
                }
                else -> listOf(details)
            }
        }

        /**
         * Ordered settings intents for [page] (`"details"`, `"notifications"`, or
         * `"promoted_notifications"`), ending in `ACTION_APPLICATION_DETAILS_SETTINGS` as fallback.
         */
        internal fun buildAppSettingsIntents(
            packageName: String,
            page: String,
            sdkInt: Int = Build.VERSION.SDK_INT,
        ): List<Intent> = resolveAppSettingsTargets(packageName, page, sdkInt).map { target ->
            if (target.packageUri != null) {
                Intent(target.action, Uri.fromParts("package", packageName, null))
            } else {
                Intent(target.action).apply {
                    target.packageExtra?.let { putExtra(Settings.EXTRA_APP_PACKAGE, it) }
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
