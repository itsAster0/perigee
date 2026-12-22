package dev.perigee.view

import android.content.res.Resources
import android.graphics.ImageDecoder
import android.graphics.drawable.BitmapDrawable
import android.graphics.drawable.Drawable
import java.io.File

/**
 * Host registry allowing Android apps to resolve opaque `@perigee/files` IDs passed to `ui.Image`
 * (`file = file_id`, or `source = "perigee-file://<file_id>"`) into local read-only [File]s. Luau
 * only ever sees the ID, and the resolver only ever sees a valid one, never a path.
 */
object PerigeeImageSources {
    /** Largest stored file that is decoded. */
    const val MAX_FILE_BYTES: Long = 32L * 1024L * 1024L

    /** Longest side of a decoded stored image. Larger images are sampled down to it. */
    const val MAX_DECODED_SIDE: Int = 2048

    /** Most pixels a stored image may hold before sampling. */
    const val MAX_SOURCE_PIXELS: Long = 128_000_000L

    private const val SCHEME = "perigee-file://"
    private const val MAX_ID_LENGTH = 96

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

    /** What names the stored file: [file] when set, or the rest of a `perigee-file://` [source]. */
    internal fun storedId(source: String, file: String?): String? {
        if (!file.isNullOrBlank()) return file.trim()
        val trimmed = source.trim()
        return if (trimmed.startsWith(SCHEME, ignoreCase = true)) trimmed.substring(SCHEME.length) else null
    }

    /** The same IDs the engine's file store accepts: letters, digits, `-` and `_`. */
    internal fun isValidId(id: String): Boolean =
        id.length in 1..MAX_ID_LENGTH &&
            id.all { it in 'a'..'z' || it in 'A'..'Z' || it in '0'..'9' || it == '-' || it == '_' }

    internal fun resolve(id: String): File? {
        if (!isValidId(id)) return null
        val resolve = synchronized(lock) { resolver } ?: return null
        val file = runCatching { resolve(id) }.getOrNull() ?: return null
        return file.takeIf { it.isFile && it.length() in 1L..MAX_FILE_BYTES }
    }

    /** How much to divide each side by, or `null` when the image is empty or too large to read. */
    internal fun sampleSize(width: Int, height: Int): Int? {
        if (width <= 0 || height <= 0 || width.toLong() * height.toLong() > MAX_SOURCE_PIXELS) return null
        return (maxOf(width, height) + MAX_DECODED_SIDE - 1) / MAX_DECODED_SIDE
    }

    /** Decodes the stored image [id], turned upright and sampled to [MAX_DECODED_SIDE]. */
    internal fun decode(id: String, resources: Resources): Drawable? {
        val file = resolve(id) ?: return null
        return runCatching {
            val bitmap = ImageDecoder.decodeBitmap(ImageDecoder.createSource(file)) { decoder, info, _ ->
                val sample = requireNotNull(sampleSize(info.size.width, info.size.height)) { "image too large" }
                decoder.setTargetSampleSize(sample)
                decoder.allocator = ImageDecoder.ALLOCATOR_SOFTWARE
            }
            BitmapDrawable(resources, bitmap)
        }.getOrNull()
    }
}
