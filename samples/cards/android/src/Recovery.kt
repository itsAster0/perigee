package dev.perigee.cards

import android.app.Activity
import android.view.Gravity
import android.view.View
import android.widget.Button
import android.widget.LinearLayout
import android.widget.TextView

/**
 * What the app shows when it has no screen. It uses nothing but the platform, so it works offline
 * and without the engine, its plugins, a theme or Compose. Back works as on any other screen.
 */
fun recoveryView(activity: Activity, code: String, retry: (() -> Unit)?): View = LinearLayout(activity).apply {
    orientation = LinearLayout.VERTICAL
    gravity = Gravity.CENTER
    val space = (24 * resources.displayMetrics.density).toInt()
    setPadding(space, space, space, space)
    addView(TextView(activity).apply {
        text = "This screen can't be shown right now."
        textSize = 18f
        gravity = Gravity.CENTER
        isAccessibilityHeading = true
    })
    addView(TextView(activity).apply { text = "Code: $code"; gravity = Gravity.CENTER })
    if (retry != null) addView(Button(activity).apply { text = "Try again"; setOnClickListener { retry() } })
    addView(Button(activity).apply { text = "Close"; setOnClickListener { activity.finish() } })
}
