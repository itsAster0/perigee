package dev.perigee.builtins

import dev.perigee.api.Binding
import dev.perigee.api.PxRect
import dev.perigee.api.SharedProps
import dev.perigee.builtins.generated.ListAxis
import dev.perigee.builtins.generated.ListProps
import dev.perigee.compose.Emitter
import dev.perigee.compose.Link
import dev.perigee.compose.Look
import dev.perigee.compose.Node
import dev.perigee.compose.NodeScope
import dev.perigee.compose.Place
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertNull
import kotlin.test.assertTrue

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

    @Test
    fun collectionInfoMatchesAxisAndVirtualization() {
        val verticalKnown = listCollectionInfo(ListProps(axis = ListAxis.Vertical, contentExtent = null), childCount = 7)
        assertEquals(7, verticalKnown.rowCount)
        assertEquals(1, verticalKnown.columnCount)

        val verticalVirtualized = listCollectionInfo(ListProps(axis = ListAxis.Vertical, contentExtent = 4800.0), childCount = 12)
        assertEquals(-1, verticalVirtualized.rowCount)
        assertEquals(1, verticalVirtualized.columnCount)

        val horizontalKnown = listCollectionInfo(ListProps(axis = ListAxis.Horizontal, contentExtent = null), childCount = 4)
        assertEquals(1, horizontalKnown.rowCount)
        assertEquals(4, horizontalKnown.columnCount)

        val horizontalVirtualized = listCollectionInfo(ListProps(axis = ListAxis.Horizontal, contentExtent = 3200.0), childCount = 8)
        assertEquals(1, horizontalVirtualized.rowCount)
        assertEquals(-1, horizontalVirtualized.columnCount)
    }

    @Suppress("UNCHECKED_CAST")
    @Test
    fun listBindingResetEpochAndDisconnectAreIsolatedPerNodeScope() {
        val noopLink = object : Link {
            override fun send(node: Long, generation: Int, payload: dev.perigee.api.EventPayload) = Unit
            override fun reportIsland(
                node: Long, envRev: Long, measureRev: Long, sequence: Long, widthPx: Int, heightPx: Int,
            ) = Unit
        }
        fun makeScope(): NodeScope<ListProps> {
            val node = Node(
                id = 42L,
                binding = ListBinding,
                look = Look(ListProps(), SharedProps(), emptyList(), Emitter(noopLink, 42L, Binding.None)),
                place = Place(PxRect(0, 0, 360, 640), null),
            )
            return node.scope as NodeScope<ListProps>
        }

        val scopeA = makeScope()
        val scopeB = makeScope()
        ListBinding.connect(scopeA)
        ListBinding.connect(scopeB)
        assertTrue(ListBinding.hasStateFor(scopeA))
        assertTrue(ListBinding.hasStateFor(scopeB))
        assertEquals(0, ListBinding.resetEpochFor(scopeA))
        assertEquals(0, ListBinding.resetEpochFor(scopeB))

        ListBinding.reset(scopeA)
        assertEquals(1, ListBinding.resetEpochFor(scopeA))
        assertEquals(0, ListBinding.resetEpochFor(scopeB))

        ListBinding.disconnect(scopeA)
        assertFalse(ListBinding.hasStateFor(scopeA))
        assertTrue(ListBinding.hasStateFor(scopeB))
        ListBinding.disconnect(scopeB)
        assertFalse(ListBinding.hasStateFor(scopeB))
    }
}
