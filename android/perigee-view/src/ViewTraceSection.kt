package dev.perigee.view

import android.os.Trace

/**
 * Emits an Android systrace section when running on Android and falls back cleanly on stubbed JVM
 * test runtimes where [Trace] throws. Never pass text content or user field values in [label].
 */
internal inline fun <T> viewTraceSection(label: String, block: () -> T): T {
    val started = try {
        Trace.beginSection(label.take(127))
        true
    } catch (_: Throwable) {
        false
    }
    return try {
        block()
    } finally {
        if (started) {
            try {
                Trace.endSection()
            } catch (_: Throwable) {
                // Ignored on stubbed JVM android.jar where Trace methods throw RuntimeException.
            }
        }
    }
}
