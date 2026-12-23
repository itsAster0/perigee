package dev.perigee.view

import android.graphics.Bitmap
import android.graphics.ImageDecoder
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.util.Log
import dev.perigee.api.RemoteImages
import java.net.URI
import java.nio.ByteBuffer
import java.util.concurrent.Executor
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.ThreadPoolExecutor
import java.util.concurrent.TimeUnit

internal fun isWebImageSource(source: String): Boolean = source.trim().let {
    it.startsWith("https://", ignoreCase = true) || it.startsWith("http://", ignoreCase = true)
}

private val loader = lazy {
    val main = Handler(Looper.getMainLooper())
    WebImages(
        clock = SystemClock::elapsedRealtime,
        pool = ThreadPoolExecutor(4, 4, 30L, TimeUnit.SECONDS, LinkedBlockingQueue()) { task ->
            Thread(task, "perigee-web-image").apply { isDaemon = true }
        }.apply { allowCoreThreadTimeOut(true) },
        main = { main.post(it) },
        decode = { PerigeeImageSources.decodeSampled(ImageDecoder.createSource(ByteBuffer.wrap(it))) },
        cached = { PerigeeImageSources.peekCachedBitmap("web:$it") },
        cache = { url, bitmap -> PerigeeImageSources.putCachedBitmap("web:$url", bitmap) },
        // The address can carry a secret, so only the host is logged.
        failed = { url, failure ->
            Log.w("Perigee", "Image from ${runCatching { URI(url).host }.getOrNull()}: ${failure.name.lowercase()}")
        },
    )
}

/** The process's loader for `https` sources of `ui.Image`. */
internal val webImages: WebImages<Bitmap> by loader

/** Can come from any thread, and also before there is a loader. */
internal fun forgetWebImages() {
    if (loader.isInitialized()) webImages.forget()
}

/**
 * Views of one URL share a download, and one that no view waits for any more stops. Everything but
 * the load itself runs on the main thread.
 */
internal class WebImages<T : Any>(
    private val clock: () -> Long,
    private val pool: Executor,
    private val main: Executor,
    private val decode: (ByteArray) -> T,
    private val cached: (String) -> T?,
    private val cache: (String, T) -> Unit,
    private val failed: (String, RemoteImages.Failure) -> Unit,
) {
    @Volatile var source: RemoteImages? = null

    /** The last load of a URL. Without a [version] it failed. */
    private class Known(val version: String?, val checkFirst: Boolean, val at: Long)

    private inner class Job(val url: String) {
        val call = RemoteImages.Call()
        val waiting = LinkedHashSet<Request>()
        var image: T? = null
        val epoch = this@WebImages.epoch
    }

    inner class Request internal constructor(internal val onImage: (T?) -> Unit) {
        internal var stop: () -> Unit = {}
        fun cancel() = stop()
    }

    private val jobs = HashMap<String, Job>()
    private var epoch = 0L
    private val known = object : LinkedHashMap<String, Known>(64, 0.75f, true) {
        override fun removeEldestEntry(eldest: Map.Entry<String, Known>) = size > 512
    }

    /**
     * Calls [onImage] with each version of the image, at once if it is in memory, or with null if it
     * can't load. Null after an image means that a check of it failed.
     */
    fun request(url: String, onImage: (T?) -> Unit): Request {
        val request = Request(onImage)
        val images = source
        if (images == null) {
            onImage(null)
            return request
        }
        val last = known[url]
        val age = if (last == null) Long.MAX_VALUE else clock() - last.at
        val image = if (last?.version == null) null else cached(url)
        val visible = image != null && (age < RECHECK_MS || !last!!.checkFirst)
        if (visible) onImage(image)
        if (visible && age < RECHECK_MS) return request
        if (last != null && last.version == null && age < RETRY_MS) {
            onImage(null)
            return request
        }
        val running = jobs[url]
        val job = running ?: Job(url).also { jobs[url] = it }
        job.waiting += request
        request.stop = {
            job.waiting -= request
            if (job.waiting.isEmpty()) {
                job.call.cancel()
                if (jobs[url] === job) jobs -= url
            }
        }
        if (running == null) {
            pool.execute { if (!job.call.cancelled) run(images, job, last?.version.takeIf { visible }) }
        } else {
            job.image?.let { if (it !== image) onImage(it) }
        }
        return request
    }

    private fun run(images: RemoteImages, job: Job, shown: String?) {
        val failure = images.load(job.url, shown, job.call) { copy ->
            val image = runCatching { decode(copy.bytes) }.getOrNull()
            if (image != null) main.execute { arrived(job, copy, image) }
            image != null
        }
        if (failure == RemoteImages.Failure.CANCELLED) return
        if (failure != null) failed(job.url, failure)
        main.execute { ended(job, failure) }
    }

    private fun arrived(job: Job, copy: RemoteImages.Copy, image: T) {
        if (job.call.cancelled) return
        if (!copy.reuse) known -= job.url
        else if (job.epoch == epoch) {
            cache(job.url, image)
            known[job.url] = Known(copy.version, copy.checkFirst, clock())
        }
        job.image = image
        for (request in job.waiting.toList()) request.onImage(image)
    }

    private fun ended(job: Job, failure: RemoteImages.Failure?) {
        if (job.call.cancelled) return
        jobs -= job.url
        val last = known[job.url]
        if (failure == null) {
            if (last?.version != null) known[job.url] = Known(last.version, last.checkFirst, clock())
            return
        }
        // An image that may show unchecked stays, and its next check waits as long as after a good one.
        known[job.url] = Known(last?.version?.takeIf { !last.checkFirst }, false, clock())
        for (request in job.waiting.toList()) request.onImage(null)
    }

    /** Forgets what is in memory. Loads that run now aren't kept either. */
    fun forget() = main.execute {
        epoch += 1
        known.clear()
    }

    fun clearDisk() {
        source?.let { pool.execute(it::clear) }
    }

    companion object {
        /** A decoded image is used this long before the disk cache or its server is asked again. */
        const val RECHECK_MS = 60_000L

        /** A failed URL rests this long, so that a scrolling list doesn't repeat it for every row. */
        const val RETRY_MS = 10_000L
    }
}
