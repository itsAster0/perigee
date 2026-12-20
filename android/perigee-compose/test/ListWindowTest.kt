package dev.perigee.builtins

import dev.perigee.builtins.generated.ListProps
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNull

class ListWindowTest {
    @Test
    fun offsetsUseTheActualWindowAndRowRectsAtDeviceDensity() {
        val window = ListWindow.from(
            ListProps(contentExtent = 480010.0, windowOffset = 240010.0, viewportTop = 240034.0),
            density = 2f,
        )
        assertEquals(960020, window.extentPx)
        assertEquals(480068, window.topPx)
        // Rects are already snapped physical pixels, including gaps and variable heights.
        assertEquals(480020, window.position(0))
        assertEquals(480110, window.position(90))
        assertEquals(480252, window.position(232))
    }

    @Test
    fun finalSmallMovementIsDeliveredExactlyOnce() {
        val throttle = ViewportThrottle()
        assertEquals(0, throttle.sampleOffset(0, 800, 0, moving = false)?.topPx)
        assertNull(throttle.sampleOffset(4, 800, 10, moving = true))
        assertEquals(4, throttle.sampleOffset(4, 800, 20, moving = false)?.topPx)
        assertNull(throttle.sampleOffset(4, 800, 30, moving = false))
    }
}
