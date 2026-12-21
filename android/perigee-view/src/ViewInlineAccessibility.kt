package dev.perigee.view

import android.graphics.Rect
import android.os.Bundle
import android.view.MotionEvent
import android.view.View
import android.view.accessibility.AccessibilityEvent
import android.view.accessibility.AccessibilityManager
import android.view.accessibility.AccessibilityNodeInfo
import android.view.accessibility.AccessibilityNodeProvider

/**
 * Presents the inline children of [host] to accessibility services as virtual nodes, so a child
 * drawn on its container's canvas reads, focuses and navigates like the View it replaces.
 * Virtual IDs are indexes into [PerigeeCanvasGroup.inlineChildren].
 */
internal class InlineAccessibilityProvider(private val host: PerigeeCanvasGroup) : AccessibilityNodeProvider() {
    private var focused = View.NO_ID
    private var hovered = View.NO_ID
    private val scratch = Rect()
    private val hostOnScreen = IntArray(2)

    /** The child list changed, so old virtual IDs no longer name the same children. */
    fun childrenChanged() {
        focused = View.NO_ID
        hovered = View.NO_ID
    }

    override fun createAccessibilityNodeInfo(virtualViewId: Int): AccessibilityNodeInfo? {
        if (virtualViewId == View.NO_ID) return hostInfo()
        val node = host.inlineChildren?.getOrNull(virtualViewId) ?: return null
        val drawing = node.inline ?: return null
        @Suppress("DEPRECATION")
        val info = AccessibilityNodeInfo.obtain(host, virtualViewId)
        info.packageName = host.context.packageName
        info.className = View::class.java.name
        info.setParent(host)
        info.isEnabled = true
        info.isImportantForAccessibility = true
        host.inlineBounds(node, scratch)
        @Suppress("DEPRECATION")
        info.setBoundsInParent(scratch)
        host.getLocationOnScreen(hostOnScreen)
        scratch.offset(hostOnScreen[0], hostOnScreen[1])
        info.setBoundsInScreen(scratch)
        info.isVisibleToUser = host.isShown && isOnScreen(scratch)
        if (focused == virtualViewId) {
            info.isAccessibilityFocused = true
            info.addAction(AccessibilityNodeInfo.AccessibilityAction.ACTION_CLEAR_ACCESSIBILITY_FOCUS)
        } else {
            info.isAccessibilityFocused = false
            info.addAction(AccessibilityNodeInfo.AccessibilityAction.ACTION_ACCESSIBILITY_FOCUS)
        }
        drawing.describe(info)
        return info
    }

    private fun hostInfo(): AccessibilityNodeInfo {
        @Suppress("DEPRECATION")
        val info = AccessibilityNodeInfo.obtain(host)
        host.onInitializeAccessibilityNodeInfo(info)
        val count = host.inlineChildren?.size ?: 0
        for (i in 0 until count) {
            info.addChild(host, i)
        }
        return info
    }

    private fun isOnScreen(bounds: Rect): Boolean {
        val visible = Rect()
        if (!host.getGlobalVisibleRect(visible)) return false
        return Rect.intersects(visible, bounds)
    }

    override fun performAction(virtualViewId: Int, action: Int, arguments: Bundle?): Boolean {
        if (virtualViewId == View.NO_ID) return host.performAccessibilityAction(action, arguments)
        if (host.inlineChildren?.getOrNull(virtualViewId) == null) return false
        return when (action) {
            AccessibilityNodeInfo.ACTION_ACCESSIBILITY_FOCUS -> {
                if (focused == virtualViewId) return false
                if (focused != View.NO_ID) send(focused, AccessibilityEvent.TYPE_VIEW_ACCESSIBILITY_FOCUS_CLEARED)
                focused = virtualViewId
                host.invalidate()
                send(virtualViewId, AccessibilityEvent.TYPE_VIEW_ACCESSIBILITY_FOCUSED)
                true
            }
            AccessibilityNodeInfo.ACTION_CLEAR_ACCESSIBILITY_FOCUS -> {
                if (focused != virtualViewId) return false
                focused = View.NO_ID
                host.invalidate()
                send(virtualViewId, AccessibilityEvent.TYPE_VIEW_ACCESSIBILITY_FOCUS_CLEARED)
                true
            }
            else -> false
        }
    }

    /** Touch exploration over an inline child focuses that child. Returns true when consumed. */
    fun onHover(event: MotionEvent): Boolean {
        val manager = accessibilityManager() ?: return false
        if (!manager.isEnabled || !manager.isTouchExplorationEnabled) return false
        return when (event.action) {
            MotionEvent.ACTION_HOVER_ENTER, MotionEvent.ACTION_HOVER_MOVE -> {
                val id = childAt(event.x.toInt(), event.y.toInt())
                updateHovered(id)
                id != View.NO_ID
            }
            MotionEvent.ACTION_HOVER_EXIT -> {
                val was = hovered
                updateHovered(View.NO_ID)
                was != View.NO_ID
            }
            else -> false
        }
    }

    private fun childAt(x: Int, y: Int): Int {
        val list = host.inlineChildren ?: return View.NO_ID
        for (i in list.indices.reversed()) {
            host.inlineBounds(list[i], scratch)
            if (scratch.contains(x, y)) return i
        }
        return View.NO_ID
    }

    private fun updateHovered(id: Int) {
        if (hovered == id) return
        val previous = hovered
        hovered = id
        if (id != View.NO_ID) send(id, AccessibilityEvent.TYPE_VIEW_HOVER_ENTER)
        if (previous != View.NO_ID) send(previous, AccessibilityEvent.TYPE_VIEW_HOVER_EXIT)
    }

    private fun accessibilityManager(): AccessibilityManager? =
        host.context.getSystemService(AccessibilityManager::class.java)

    private fun send(virtualViewId: Int, type: Int) {
        if (accessibilityManager()?.isEnabled != true) return
        val parent = host.parent ?: return
        @Suppress("DEPRECATION")
        val event = AccessibilityEvent.obtain(type)
        event.packageName = host.context.packageName
        event.className = View::class.java.name
        event.setSource(host, virtualViewId)
        createAccessibilityNodeInfo(virtualViewId)?.let { info ->
            info.contentDescription?.let { event.contentDescription = it }
            info.text?.let { event.text.add(it) }
        }
        parent.requestSendAccessibilityEvent(host, event)
    }
}
