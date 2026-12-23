package dev.perigee.api

import java.io.ByteArrayOutputStream
import java.io.File
import java.io.FileInputStream
import java.net.URI
import java.util.Base64

/**
 * Bounded parsing and validation for `@perigee/image` sources:
 * - `data:image/<png|jpeg|webp>;base64,<payload>`
 * - sandbox-contained `file://` URIs
 * - local bundled resource identifiers (e.g. `drawable:name` or `name`)
 *
 * [RemoteImages] loads `https` sources.
 */
object ImageSources {
    const val MAX_IMAGE_BYTES: Int = 2 * 1024 * 1024
    const val MAX_IMAGE_DIMENSION: Int = 4096
    const val MAX_IMAGE_PIXELS: Long = 16_777_216L

    private val ALLOWED_DATA_MIMES = setOf("image/png", "image/jpeg", "image/webp")

    sealed interface Resolved {
        /** Decoded image bytes (PNG/JPEG/WebP), bounded by [MAX_IMAGE_BYTES]. */
        class Bytes(val data: ByteArray) : Resolved

        /** Local resource name with any `drawable:` prefix stripped. */
        data class Resource(val name: String) : Resolved
    }

    /**
     * Resolves [source] into bounded image bytes or a local resource identifier.
     *
     * Returns `null` for empty, malformed, unsupported-scheme, oversized, or out-of-sandbox URIs.
     */
    fun resolve(
        source: String,
        sandboxRoots: List<File> = emptyList(),
        maxBytes: Int = MAX_IMAGE_BYTES,
    ): Resolved? {
        require(maxBytes > 0) { "maxBytes must be positive" }
        val trimmed = source.trim()
        if (trimmed.isEmpty()) return null
        if (trimmed.startsWith("data:", ignoreCase = true)) {
            return decodeDataUri(trimmed, maxBytes)?.let(Resolved::Bytes)
        }
        if (trimmed.startsWith("file:", ignoreCase = true)) {
            return readSandboxFile(trimmed, sandboxRoots, maxBytes)?.let(Resolved::Bytes)
        }
        if (trimmed.contains("://")) return null
        val name = trimmed.removePrefix("drawable:").trim()
        if (name.isEmpty() || name.contains('/') || name.contains('\\') || name.contains(':')) {
            return null
        }
        return Resolved.Resource(name)
    }

    /** Returns true when decoded pixel dimensions stay within decompression-bomb limits. */
    fun validDimensions(width: Int, height: Int): Boolean {
        if (width !in 1..MAX_IMAGE_DIMENSION || height !in 1..MAX_IMAGE_DIMENSION) return false
        return width.toLong() * height.toLong() <= MAX_IMAGE_PIXELS
    }

    internal fun decodeDataUri(uri: String, maxBytes: Int = MAX_IMAGE_BYTES): ByteArray? {
        val comma = uri.indexOf(',')
        if (comma <= 5) return null
        val header = uri.substring(5, comma)
        val parts = header.split(';')
        if (parts.size != 2) return null
        val mime = parts[0].trim().lowercase()
        if (mime !in ALLOWED_DATA_MIMES) return null
        if (!parts[1].trim().equals("base64", ignoreCase = true)) return null

        val maxBase64Chars = ((maxBytes.toLong() + 2L) / 3L) * 4L
        val cleaned = StringBuilder(minOf(uri.length - comma - 1, maxBase64Chars.toInt()))
        for (i in (comma + 1) until uri.length) {
            val ch = uri[i]
            if (ch == ' ' || ch == '\t' || ch == '\r' || ch == '\n') continue
            if (cleaned.length.toLong() >= maxBase64Chars) return null
            cleaned.append(ch)
        }
        if (cleaned.isEmpty()) return null

        val decoded = runCatching { Base64.getDecoder().decode(cleaned.toString()) }.getOrNull()
            ?: return null
        if (decoded.isEmpty() || decoded.size > maxBytes) return null
        return decoded
    }

    internal fun readSandboxFile(
        uriText: String,
        sandboxRoots: List<File>,
        maxBytes: Int = MAX_IMAGE_BYTES,
    ): ByteArray? {
        if (!uriText.startsWith("file:/", ignoreCase = true)) return null
        if (sandboxRoots.isEmpty()) return null
        val uri = runCatching { URI(uriText) }.getOrNull() ?: return null
        if (uri.isOpaque || !uri.scheme.equals("file", ignoreCase = true)) return null
        val authority = uri.rawAuthority
        if (!authority.isNullOrEmpty() && !authority.equals("localhost", ignoreCase = true)) {
            return null
        }
        val path = uri.path
        if (path.isNullOrEmpty() || !path.startsWith('/') || path.contains('\u0000')) return null

        val candidate = runCatching { File(path).canonicalFile }.getOrNull() ?: return null
        if (!candidate.isFile || !candidate.canRead()) return null
        if (!isInsideSandbox(candidate, sandboxRoots)) return null

        val length = candidate.length()
        if (length <= 0L || length > maxBytes.toLong()) return null

        return readBoundedBytes(candidate, maxBytes)
    }

    private fun isInsideSandbox(canonicalFile: File, sandboxRoots: List<File>): Boolean {
        val candidatePath = canonicalFile.path
        for (root in sandboxRoots) {
            val canonicalRoot = runCatching { root.canonicalFile }.getOrNull() ?: continue
            if (!canonicalRoot.isDirectory) continue
            val rootPath = canonicalRoot.path
            val prefix = if (rootPath.endsWith(File.separatorChar)) rootPath else rootPath + File.separatorChar
            if (candidatePath.startsWith(prefix)) return true
        }
        return false
    }

    private fun readBoundedBytes(file: File, maxBytes: Int): ByteArray? = runCatching {
        FileInputStream(file).use { input ->
            val out = ByteArrayOutputStream(minOf(file.length().toInt().coerceAtLeast(64), maxBytes))
            val buffer = ByteArray(8192)
            var total = 0
            while (true) {
                val read = input.read(buffer)
                if (read < 0) break
                total += read
                if (total > maxBytes) return null
                out.write(buffer, 0, read)
            }
            val bytes = out.toByteArray()
            if (bytes.isEmpty()) null else bytes
        }
    }.getOrNull()
}
