package dev.perigee.view

import android.content.res.Resources
import android.graphics.Bitmap
import android.graphics.ImageDecoder
import android.graphics.drawable.BitmapDrawable
import android.graphics.drawable.Drawable
import android.os.Handler
import android.os.Looper
import dev.perigee.api.RemoteImages
import java.io.File
import java.util.LinkedHashMap
import java.util.concurrent.ExecutorService
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicInteger

/**
 * Host registry allowing Android apps to resolve opaque `@perigee/files` IDs passed to `ui.Image`
 * (`file = file_id`, or `source = "perigee-file://<file_id>"`) into local read-only [File]s. Luau
 * only ever sees the ID, and the resolver only ever sees a valid one, never a path.
 *
 * Decoding runs on a bounded background thread pool with an in-memory LRU cache so large photos
 * never stall the UI thread.
 */
object PerigeeImageSources {
    /** Largest stored file that is decoded. */
    const val MAX_FILE_BYTES: Long = 32L * 1024L * 1024L

    /** Longest side of a decoded stored image. Larger images are sampled down to it. */
    const val MAX_DECODED_SIDE: Int = 2048

    /** Most pixels a stored image may hold before sampling. */
    const val MAX_SOURCE_PIXELS: Long = 128_000_000L

    /** Maximum decoded bitmap memory retained in the shared in-memory LRU cache (KiB). */
    private const val MAX_CACHE_KB: Int = 24 * 1024

    private const val SCHEME = "perigee-file://"
    private const val MAX_ID_LENGTH = 96

    private val lock = Any()
    private var resolver: ((String) -> File?)? = null

    /**
     * Lets `ui.Image` load `https` sources from the hosts that [RemoteImages] allows. Without one,
     * such an image shows its placeholder. Set it once, before the first surface.
     */
    @JvmStatic
    var remote: RemoteImages?
        get() = webImages.source
        set(value) {
            webImages.source = value
        }

    private val threadCounter = AtomicInteger(1)
    private val decodeExecutor: ExecutorService = Executors.newFixedThreadPool(2) { task ->
        Thread(task, "perigee-image-decode-${threadCounter.getAndIncrement()}").apply {
            isDaemon = true
        }
    }

    private val cacheLock = Any()
    private val bitmapCache = LinkedHashMap<String, Pair<Bitmap, Int>>(32, 0.75f, true)
    private var cachedKb: Int = 0

    @JvmStatic
    fun registerResolver(resolve: (String) -> File?) {
        synchronized(lock) {
            resolver = resolve
        }
        clearCache()
    }

    @JvmStatic
    fun clearResolver() {
        synchronized(lock) {
            resolver = null
        }
        clearCache()
    }

    /** Drops the decoded images. For downloaded ones on disk use [clearRemote] too. */
    @JvmStatic
    fun clearCache() {
        forgetWebImages()
        synchronized(cacheLock) {
            bitmapCache.clear()
            cachedKb = 0
        }
    }

    /** Deletes all downloaded images from memory and disk, for example at logout. */
    @JvmStatic
    fun clearRemote() {
        clearCache()
        webImages.clearDisk()
    }

    internal fun peekCachedBitmap(cacheKey: String): Bitmap? =
        synchronized(cacheLock) { bitmapCache[cacheKey]?.first }

    internal fun putCachedBitmap(cacheKey: String, bitmap: Bitmap) {
        val sizeKb = runCatching { (bitmap.allocationByteCount / 1024).coerceAtLeast(1) }.getOrDefault(1)
        if (sizeKb > MAX_CACHE_KB) return
        synchronized(cacheLock) {
            bitmapCache.remove(cacheKey)?.let { cachedKb = (cachedKb - it.second).coerceAtLeast(0) }
            bitmapCache[cacheKey] = bitmap to sizeKb
            cachedKb += sizeKb
            val it = bitmapCache.entries.iterator()
            while (cachedKb > MAX_CACHE_KB && it.hasNext()) {
                val eldest = it.next()
                cachedKb = (cachedKb - eldest.value.second).coerceAtLeast(0)
                it.remove()
            }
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

    /** Turned upright and sampled to [MAX_DECODED_SIDE]. Throws if the image is broken or too large. */
    internal fun decodeSampled(source: ImageDecoder.Source): Bitmap =
        ImageDecoder.decodeBitmap(source) { decoder, info, _ ->
            val sample = requireNotNull(sampleSize(info.size.width, info.size.height)) { "image too large" }
            decoder.setTargetSampleSize(sample)
            decoder.allocator = ImageDecoder.ALLOCATOR_SOFTWARE
        }

    /** Decodes the stored image [id], turned upright and sampled to [MAX_DECODED_SIDE]. */
    internal fun decode(id: String, resources: Resources): Drawable? {
        val cacheKey = "file:$id"
        peekCachedBitmap(cacheKey)?.let { return BitmapDrawable(resources, it) }
        val file = resolve(id) ?: return null
        return runCatching {
            val bitmap = decodeSampled(ImageDecoder.createSource(file))
            putCachedBitmap(cacheKey, bitmap)
            BitmapDrawable(resources, bitmap)
        }.getOrNull()
    }

    /**
     * Submits [work] onto the bounded background decode pool and delivers the result on the main
     * [Looper] (or directly if no Android main looper is initialized in a pure JVM unit test).
     */
    internal fun <T> submitOffThread(work: () -> T, onResult: (T) -> Unit) {
        val mainLooper = runCatching { Looper.getMainLooper() }.getOrNull()
        val mainHandler = mainLooper?.let { Handler(it) }
        decodeExecutor.execute {
            val value = runCatching(work).getOrNull()
            @Suppress("UNCHECKED_CAST")
            val deliver = { onResult(value as T) }
            if (mainHandler != null) {
                mainHandler.post(deliver)
            } else {
                deliver()
            }
        }
    }

    /**
     * Resolves a stored image [id]: returns synchronously via [onResult] on cache hit, or decodes
     * on the bounded background pool and delivers back on the main thread on cache miss.
     *
     * Returns `true` when [onResult] was invoked synchronously from cache.
     */
    internal fun decodeAsync(id: String, resources: Resources, onResult: (Drawable?) -> Unit): Boolean {
        val cacheKey = "file:$id"
        peekCachedBitmap(cacheKey)?.let { cached ->
            onResult(BitmapDrawable(resources, cached))
            return true
        }
        submitOffThread({ decode(id, resources) }, onResult)
        return false
    }
}
