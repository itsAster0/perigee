package dev.perigee.view

/**
 * Reports a main-frame load whose progress stands still for [timeoutMs], once per load.
 *
 * WebView may call `onPageStarted` only when the server has answered. A load is therefore watched
 * from [requested], and [pageStarted] joins it or begins one that the page started by itself.
 *
 * [arm] replaces any timer that is still running and ends in [fire].
 */
internal class WebLoadWatchdog(
    private val arm: (delayMs: Long) -> Unit,
    private val disarm: () -> Unit,
    private val onStall: (url: String) -> Unit,
) {
    var timeoutMs: Int = 15_000
        set(value) {
            if (value == field) return
            field = value
            if (active) watch()
        }

    private var active = false
    private var progress = -1
    private var started = true
    private var reported = false

    /** The load that has not ended yet, and the one it replaced before that one ended. */
    private var openUrl: String? = null
    private var replacedUrl: String? = null

    fun requested(url: String) {
        replacedUrl = openUrl
        openUrl = url
        progress = -1
        started = false
        reported = false
        watch()
    }

    fun pageStarted(url: String) {
        val alreadyReported = reported && !started
        replacedUrl = null
        openUrl = url
        progress = -1
        started = true
        if (alreadyReported) return
        reported = false
        watch()
    }

    fun progress(value: Int) {
        if (!active) return
        if (value >= 100) {
            // Before the page starts, this can still be the previous load.
            if (started) stop()
        } else if (value > progress) {
            progress = value
            watch()
        }
    }

    fun finished(url: String) {
        // Replacing a load also finishes it, after the new one was requested.
        if (!started && replacedUrl?.trimEnd('/') == url.trimEnd('/')) {
            replacedUrl = null
            return
        }
        failed()
    }

    fun failed() {
        openUrl = null
        stop()
    }

    fun stop() {
        active = false
        disarm()
    }

    fun fire() {
        if (!active) return
        active = false
        reported = true
        onStall(openUrl.orEmpty())
    }

    private fun watch() {
        if (timeoutMs <= 0) return stop()
        active = true
        arm(timeoutMs.toLong())
    }
}
