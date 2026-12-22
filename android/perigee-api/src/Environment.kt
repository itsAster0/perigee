package dev.perigee.api

public data class Edges<T>(val start: T, val top: T, val end: T, val bottom: T)

public enum class Contrast { Standard, Medium, High }

/** Whether the app is on screen. A dialog or a system panel in front of it changes nothing. */
public enum class AppState { Active, Background }

/**
 * The type a control draws its label in, when it differs from the label role, such as the
 * 24sp label of a large Material button. Measuring and drawing both read it. Sizes are in sp.
 */
public data class ControlLabel(
    val sizeSp: Float,
    val lineHeightSp: Float,
    val trackingSp: Float,
    val weight: Int,
)

/** The size of one native control, in logical units. */
public data class ControlMetrics(
    val inset: Edges<Float> = Edges(0f, 0f, 0f, 0f),
    val minWidth: Float = 0f,
    val minHeight: Float = 0f,
    /** Stays on the host: the engine sees only the frame. */
    val label: ControlLabel? = null,
)

/** One value never changes after it is published. A change gets a new `generation`. */
public data class Metrics(val generation: Int, val controls: Map<String, ControlMetrics>)

/** What the engine needs to know about its surroundings. */
public data class Environment(
    val width: Int,
    val height: Int,
    val insets: Edges<Int>,
    val density: Float,
    val fontScale: Float,
    val locale: String,
    val rtl: Boolean,
    val contrast: Contrast,
    val reducedMotion: Boolean,
    val reducedTransparency: Boolean,
    val differentiateWithoutColor: Boolean,
    val fontRevision: Int,
    val themeRevision: Int,
    val metrics: Metrics,
    val dark: Boolean = false,
    val appVersionName: String = "",
    val appVersionBuild: String = "",
    /** Layout ignores it. */
    val appState: AppState = AppState.Active,
    /** True when the device shows 24-hour time. Layout ignores it. */
    val is24Hour: Boolean = false,
)
