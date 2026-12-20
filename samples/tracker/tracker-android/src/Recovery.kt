package dev.perigee.tracker

import android.content.Context
import android.content.res.Configuration
import android.graphics.Color
import android.view.Gravity
import android.view.View
import android.view.accessibility.AccessibilityEvent
import android.widget.Button
import android.widget.LinearLayout
import android.widget.TextView
import kotlin.math.roundToInt

/**
 * Independent native recovery view shown when Tracker has no usable screen.
 * Uses only core Android platform views so it works offline without the engine,
 * plugins, bridge, Material theme, or Compose, and always offers an accessible Close exit.
 */
fun trackerRecoveryView(
    context: Context,
    code: String,
    onRetry: (() -> Unit)?,
    onClose: () -> Unit,
): View {
    val density = context.resources.displayMetrics.density.coerceAtLeast(1f)
    fun dp(value: Int): Int = (value * density).roundToInt()

    val nightMode = (context.resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK) ==
        Configuration.UI_MODE_NIGHT_YES
    val backgroundColor = if (nightMode) Color.rgb(15, 23, 42) else Color.rgb(248, 250, 252)
    val foregroundColor = if (nightMode) Color.rgb(248, 250, 252) else Color.rgb(15, 23, 42)
    val minTouchPx = dp(48)
    val minButtonWidthPx = dp(144)

    var primaryAction: View? = null

    return LinearLayout(context).apply {
        orientation = LinearLayout.VERTICAL
        gravity = Gravity.CENTER
        setBackgroundColor(backgroundColor)
        val pad = dp(24)
        setPadding(pad, pad, pad, pad)

        addView(
            TextView(context).apply {
                text = "Tracker can't be shown right now."
                textSize = 18f
                setTextColor(foregroundColor)
                gravity = Gravity.CENTER
                isAccessibilityHeading = true
            },
        )

        addView(
            TextView(context).apply {
                text = "Code: $code"
                setTextColor(foregroundColor)
                gravity = Gravity.CENTER
                setPadding(0, dp(8), 0, dp(16))
            },
        )

        if (onRetry != null) {
            val retryButton = Button(context).apply {
                text = "Try again"
                minHeight = minTouchPx
                minWidth = minButtonWidthPx
                isFocusable = true
                setOnClickListener { onRetry() }
            }
            primaryAction = retryButton
            addView(retryButton)
        }

        val closeButton = Button(context).apply {
            text = "Close"
            minHeight = minTouchPx
            minWidth = minButtonWidthPx
            isFocusable = true
            setOnClickListener { onClose() }
        }
        addView(closeButton)

        val focusTarget: View = primaryAction ?: closeButton
        post {
            focusTarget.requestFocus()
            focusTarget.sendAccessibilityEvent(AccessibilityEvent.TYPE_VIEW_FOCUSED)
        }
    }
}
