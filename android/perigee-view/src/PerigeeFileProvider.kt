package dev.perigee.view

import android.content.ContentProvider
import android.content.ContentValues
import android.database.Cursor
import android.database.MatrixCursor
import android.net.Uri
import android.os.ParcelFileDescriptor
import android.provider.OpenableColumns
import android.webkit.MimeTypeMap
import java.io.File
import java.io.FileNotFoundException
import java.util.UUID

/**
 * Zero-dependency read-only [ContentProvider] for sharing and viewing files from a Perigee
 * app-owned file store (`@perigee/files` / `@perigee/system`) without requiring AndroidX
 * `FileProvider`.
 *
 * Declare in `AndroidManifest.xml`:
 * ```xml
 * <provider
 *     android:name="dev.perigee.view.PerigeeFileProvider"
 *     android:authorities="${applicationId}.perigee.files"
 *     android:exported="false"
 *     android:grantUriPermissions="true" />
 * ```
 *
 * Optionally call [configure] with your file store directory at startup to also allow deterministic
 * path-based URIs and strict root-directory containment checks. Calling [getUriForFile] registers
 * a bounded read-only grant token with the file's display name and MIME type.
 */
open class PerigeeFileProvider : ContentProvider() {
    override fun onCreate(): Boolean = true

    override fun getType(uri: Uri): String {
        val entry = resolveEntry(uri) ?: return "application/octet-stream"
        val explicit = entry.mimeType?.trim().orEmpty()
        if (explicit.isNotEmpty() && explicit != "*/*") return explicit
        val ext = entry.displayName.substringAfterLast('.', "").lowercase()
        return if (ext.isNotEmpty()) {
            MimeTypeMap.getSingleton().getMimeTypeFromExtension(ext) ?: "application/octet-stream"
        } else {
            "application/octet-stream"
        }
    }

    override fun query(
        uri: Uri,
        projection: Array<out String>?,
        selection: String?,
        selectionArgs: Array<out String>?,
        sortOrder: String?,
    ): Cursor? {
        val entry = resolveEntry(uri) ?: return null
        val cols = if (projection != null && projection.isNotEmpty()) {
            projection
        } else {
            arrayOf(OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE)
        }
        val names = ArrayList<String>(cols.size)
        val values = ArrayList<Any?>(cols.size)
        for (col in cols) {
            when (col) {
                OpenableColumns.DISPLAY_NAME -> {
                    names += OpenableColumns.DISPLAY_NAME
                    values += entry.displayName
                }
                OpenableColumns.SIZE -> {
                    names += OpenableColumns.SIZE
                    values += entry.file.length()
                }
            }
        }
        val cursor = MatrixCursor(names.toTypedArray(), 1)
        cursor.addRow(values.toTypedArray())
        return cursor
    }

    override fun openFile(uri: Uri, mode: String): ParcelFileDescriptor {
        if (!isReadOnlyOpenMode(mode)) {
            throw SecurityException("PerigeeFileProvider only permits read-only access (mode=$mode)")
        }
        val entry = resolveEntry(uri) ?: throw FileNotFoundException("Unknown or expired file URI")
        if (!entry.file.isFile) {
            throw FileNotFoundException("Stored file no longer exists")
        }
        return ParcelFileDescriptor.open(entry.file, ParcelFileDescriptor.MODE_READ_ONLY)
    }

    override fun insert(uri: Uri, values: ContentValues?): Uri? {
        throw UnsupportedOperationException("PerigeeFileProvider is read-only")
    }

    override fun delete(uri: Uri, selection: String?, selectionArgs: Array<out String>?): Int {
        throw UnsupportedOperationException("PerigeeFileProvider is read-only")
    }

    override fun update(
        uri: Uri,
        values: ContentValues?,
        selection: String?,
        selectionArgs: Array<out String>?,
    ): Int {
        throw UnsupportedOperationException("PerigeeFileProvider is read-only")
    }

    private fun resolveEntry(uri: Uri): FileEntry? {
        val authority = uri.authority ?: return null
        val segments = uri.pathSegments ?: return null
        val defaultRoot = context?.filesDir?.let { File(it, DEFAULT_SUBDIR) }
        return resolveSegments(authority, segments, defaultRoot)
    }

    internal data class FileEntry(
        val file: File,
        val displayName: String,
        val mimeType: String?,
    )

    companion object {
        private const val DEFAULT_SUBDIR = "perigee-files"
        private const val MAX_GRANTS = 256
        private val lock = Any()
        private val roots = HashMap<String, File>()
        private val grants = LinkedHashMap<String, Pair<String, FileEntry>>(64, 0.75f, true)

        /** Configures the canonical root directory served by [authority]. */
        fun configure(authority: String, rootDir: File) {
            val canonical = runCatching { rootDir.canonicalFile }.getOrElse { rootDir.absoluteFile }
            synchronized(lock) {
                roots[authority] = canonical
            }
        }

        /** Returns true if [configure] has been called for [authority]. */
        fun isConfigured(authority: String): Boolean = synchronized(lock) {
            roots.containsKey(authority)
        }

        /**
         * Issues a read-only `content://` URI for [file] under [authority], preserving
         * [displayName] (for `OpenableColumns.DISPLAY_NAME` and URI path segment) and [mimeType].
         * When [configure] was called for [authority], enforces that [file] lies within that root.
         */
        fun getUriForFile(
            authority: String,
            file: File,
            displayName: String? = null,
            mimeType: String? = null,
        ): Uri {
            val path = registerGrantPath(authority, file, displayName, mimeType)
            return Uri.Builder()
                .scheme("content")
                .authority(authority)
                .appendPath("grant")
                .appendPath(path.first)
                .appendPath(path.second)
                .build()
        }

        internal fun registerGrantPath(
            authority: String,
            file: File,
            displayName: String? = null,
            mimeType: String? = null,
        ): Pair<String, String> {
            val canonical = runCatching { file.canonicalFile }.getOrElse { file.absoluteFile }
            val configuredRoot = synchronized(lock) { roots[authority] }
            if (configuredRoot != null && !isFileUnderRoot(canonical, configuredRoot)) {
                throw SecurityException("File lies outside configured PerigeeFileProvider root")
            }
            val safeName = sanitizeDisplayName(displayName ?: canonical.name)
            val token = UUID.randomUUID().toString().replace("-", "")
            synchronized(lock) {
                grants[token] = authority to FileEntry(canonical, safeName, mimeType)
                while (grants.size > MAX_GRANTS) {
                    val oldest = grants.entries.iterator().next().key
                    grants.remove(oldest)
                }
            }
            return token to safeName
        }

        internal fun resolveSegments(
            authority: String,
            segments: List<String>,
            fallbackRoot: File? = null,
        ): FileEntry? {
            if (segments.isEmpty()) return null
            return when (segments[0]) {
                "grant" -> {
                    val token = segments.getOrNull(1) ?: return null
                    synchronized(lock) {
                        val hit = grants[token] ?: return null
                        if (hit.first != authority) return null
                        hit.second
                    }
                }
                "files" -> {
                    if (segments.size < 2) return null
                    val root = synchronized(lock) { roots[authority] } ?: fallbackRoot ?: return null
                    val canonicalRoot = runCatching { root.canonicalFile }.getOrElse { root.absoluteFile }
                    var cur = canonicalRoot
                    for (i in 1 until segments.size) {
                        val seg = segments[i]
                        if (seg.isEmpty() || seg == "." || seg == ".." || seg.contains('/') || seg.contains('\\')) {
                            return null
                        }
                        cur = File(cur, seg)
                    }
                    val canonicalTarget = runCatching { cur.canonicalFile }.getOrNull() ?: return null
                    if (!isFileUnderRoot(canonicalTarget, canonicalRoot) || !canonicalTarget.isFile) {
                        return null
                    }
                    FileEntry(canonicalTarget, sanitizeDisplayName(canonicalTarget.name), null)
                }
                else -> null
            }
        }

        internal fun isReadOnlyOpenMode(mode: String): Boolean {
            val normalized = mode.trim().lowercase()
            return normalized == "r"
        }

        internal fun isFileUnderRoot(canonicalFile: File, canonicalRoot: File): Boolean {
            val rootPath = canonicalRoot.path.trimEnd(File.separatorChar)
            val filePath = canonicalFile.path
            return filePath == rootPath || filePath.startsWith("$rootPath${File.separatorChar}")
        }

        internal fun sanitizeDisplayName(raw: String): String {
            val base = raw.substringAfterLast('/').substringAfterLast('\\').trim()
            val cleaned = buildString(base.length) {
                for (ch in base) {
                    if (!ch.isISOControl() && ch != '/' && ch != '\\' && ch != '\u0000') {
                        append(ch)
                    }
                }
            }.trim()
            return if (cleaned.isEmpty() || cleaned == "." || cleaned == "..") "file" else cleaned.take(180)
        }

        internal fun clearForTests() {
            synchronized(lock) {
                roots.clear()
                grants.clear()
            }
        }
    }
}
