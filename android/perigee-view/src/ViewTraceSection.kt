package dev.perigee.view

import android.os.Trace

internal object ViewTraceSupport {
    val available: Boolean = try {
        Trace.isEnabled()
        true
    } catch (_: Throwable) {
        false
    }

    fun isEnabled(): Boolean = available && Trace.isEnabled()
}

/**
 * Emits an Android systrace section only when systrace is enabled on device, avoiding string
 * interpolation and JNI overhead when tracing is off and falling back cleanly on stubbed JVM tests.
 * Never pass text content or user field values in [label].
 */
internal inline fun <T> viewTraceSection(label: String, block: () -> T): T {
    if (!ViewTraceSupport.isEnabled()) return block()
    Trace.beginSection(label.take(127))
    return try {
        block()
    } finally {
        Trace.endSection()
    }
}

internal inline fun <T> viewTraceSection(crossinline label: () -> String, block: () -> T): T {
    if (!ViewTraceSupport.isEnabled()) return block()
    Trace.beginSection(label().take(127))
    return try {
        block()
    } finally {
        Trace.endSection()
    }
}
