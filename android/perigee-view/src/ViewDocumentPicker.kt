package dev.perigee.view

import android.app.Activity
import android.content.Intent
import android.net.Uri
import android.provider.OpenableColumns
import java.io.ByteArrayOutputStream
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicReference

/** Result of one OS document picker session on Android. */
data class AndroidPickedDocument(
    val name: String,
    val mimeType: String,
    val bytes: ByteArray,
)

/**
 * Lightweight host helper wrapping Android's standard `Intent.ACTION_OPEN_DOCUMENT` picker with
 * bounded `ContentResolver` reading so Perigee apps can wire `DocumentsPlugin` (`@perigee/documents`)
 * without custom Activity boilerplate or third-party dependencies.
 *
 * Usage in `MainActivity`:
 * 1. Hold one `AndroidDocumentPicker(this)` instance.
 * 2. Forward `onActivityResult(requestCode, resultCode, data)` to `picker.onActivityResult(...)`.
 * 3. Call `picker.pickBlocking(mimeTypes, maxBytes)` from your bridge's `DocumentPicker` callback.
 */
class AndroidDocumentPicker(
    private val activity: Activity,
    private val requestCode: Int = DEFAULT_REQUEST_CODE,
) {
    private val lock = Any()
    private var pendingLatch: CountDownLatch? = null
    private val pendingUri = AtomicReference<Uri?>(null)

    /**
     * Launches `ACTION_OPEN_DOCUMENT` on the UI thread and blocks the calling worker thread until
     * the user selects a file, cancels, or `timeoutMs` elapses. Returns `null` on cancellation.
     * Throws [IllegalStateException] if the chosen file exceeds [maxBytes].
     */
    fun pickBlocking(
        mimeTypes: List<String>,
        maxBytes: Int,
        timeoutMs: Long = 300_000L,
    ): AndroidPickedDocument? {
        val latch = CountDownLatch(1)
        synchronized(lock) {
            pendingLatch?.countDown()
            pendingUri.set(null)
            pendingLatch = latch
        }
        val intent = buildOpenDocumentIntent(mimeTypes)
        activity.runOnUiThread {
            runCatching { activity.startActivityForResult(intent, requestCode) }
                .onFailure { latch.countDown() }
        }
        val completed = latch.await(timeoutMs.coerceAtLeast(1L), TimeUnit.MILLISECONDS)
        val uri = synchronized(lock) {
            if (pendingLatch === latch) pendingLatch = null
            pendingUri.getAndSet(null)
        }
        if (!completed || uri == null) return null
        return readBoundedDocument(uri, maxBytes)
    }

    /** Forward from `Activity.onActivityResult`. Returns `true` if handled by this picker. */
    fun onActivityResult(code: Int, resultCode: Int, data: Intent?): Boolean {
        if (code != requestCode) return false
        val uri = if (resultCode == Activity.RESULT_OK) data?.data else null
        synchronized(lock) {
            pendingUri.set(uri)
            pendingLatch?.countDown()
        }
        return true
    }

    private fun readBoundedDocument(uri: Uri, maxBytes: Int): AndroidPickedDocument {
        val resolver = activity.contentResolver
        val displayName = queryDisplayName(uri) ?: "document"
        val mimeType = resolver.getType(uri) ?: "application/octet-stream"
        val stream = resolver.openInputStream(uri)
            ?: throw IllegalStateException("unable to open selected document stream")
        val bytes = stream.use { input ->
            val out = ByteArrayOutputStream()
            val buf = ByteArray(16 * 1024)
            var total = 0
            while (true) {
                val read = input.read(buf)
                if (read <= 0) break
                total += read
                if (total > maxBytes) {
                    throw IllegalStateException("selected document exceeds maximum size of $maxBytes bytes")
                }
                out.write(buf, 0, read)
            }
            out.toByteArray()
        }
        return AndroidPickedDocument(name = displayName, mimeType = mimeType, bytes = bytes)
    }

    private fun queryDisplayName(uri: Uri): String? = runCatching {
        activity.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { cursor ->
            if (cursor.moveToFirst()) cursor.getString(0) else null
        }
    }.getOrNull()

    companion object {
        const val DEFAULT_REQUEST_CODE: Int = 0x5047

        internal fun resolveMimeFilter(mimeTypes: List<String>): Pair<String, Array<String>?> {
            val cleaned = mimeTypes.map(String::trim).filter(String::isNotEmpty)
            return when {
                cleaned.isEmpty() -> "*/*" to null
                cleaned.size == 1 -> cleaned[0] to null
                else -> "*/*" to cleaned.toTypedArray()
            }
        }

        internal fun buildOpenDocumentIntent(mimeTypes: List<String>): Intent {
            val (primary, extras) = resolveMimeFilter(mimeTypes)
            return Intent(Intent.ACTION_OPEN_DOCUMENT).apply {
                addCategory(Intent.CATEGORY_OPENABLE)
                type = primary
                if (extras != null) {
                    putExtra(Intent.EXTRA_MIME_TYPES, extras)
                }
            }
        }
    }
}
