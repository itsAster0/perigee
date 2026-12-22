package dev.perigee.view

import android.app.DatePickerDialog
import android.app.TimePickerDialog
import android.content.Context
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.Path
import android.graphics.RectF
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.text.Editable
import android.text.TextPaint
import android.text.TextUtils
import android.text.TextWatcher
import android.util.TypedValue
import android.view.Gravity
import android.view.MotionEvent
import android.view.VelocityTracker
import android.view.View
import android.view.ViewConfiguration
import android.view.ViewGroup
import android.view.WindowInsets
import android.view.inputmethod.EditorInfo
import android.widget.EditText
import dev.perigee.api.ColorPart
import dev.perigee.api.ColorRole
import dev.perigee.api.ControlMetrics
import dev.perigee.api.Edges
import dev.perigee.builtins.generated.DialogCodec
import dev.perigee.builtins.generated.DialogProps
import dev.perigee.builtins.generated.MenuCodec
import dev.perigee.builtins.generated.MenuProps
import dev.perigee.builtins.generated.NavRailCodec
import dev.perigee.builtins.generated.NavRailProps
import dev.perigee.builtins.generated.PickerCodec
import dev.perigee.builtins.generated.PickerMode
import dev.perigee.builtins.generated.PickerProps
import dev.perigee.builtins.generated.SearchBarCodec
import dev.perigee.builtins.generated.SearchBarProps
import dev.perigee.builtins.generated.SnackbarCodec
import dev.perigee.builtins.generated.SnackbarProps
import java.util.Calendar
import java.util.Locale
import kotlin.math.abs
import kotlin.math.max
import kotlin.math.min
import kotlin.math.roundToInt

internal val VIEW_SEARCH_BAR_METRICS = ControlMetrics(
    inset = Edges(0f, 0f, 0f, 0f),
    minWidth = 200f,
    minHeight = 56f,
)

internal val VIEW_PICKER_METRICS = ControlMetrics(
    inset = Edges(0f, 0f, 0f, 0f),
    minWidth = 180f,
    minHeight = 48f,
)

internal val VIEW_NAV_RAIL_COLLAPSED_METRICS = ControlMetrics(
    inset = Edges(80f, 0f, 0f, 0f),
    minWidth = 80f,
    minHeight = 0f,
)

internal val VIEW_NAV_RAIL_EXPANDED_METRICS = ControlMetrics(
    inset = Edges(220f, 0f, 0f, 0f),
    minWidth = 220f,
    minHeight = 0f,
)

private fun ellipsizePaintText(text: String, paint: TextPaint, maxWidth: Float): String {
    if (text.isEmpty() || maxWidth <= 0f) return ""
    return TextUtils.ellipsize(text, paint, maxWidth, TextUtils.TruncateAt.END).toString()
}

private fun parseDelimitedList(raw: String): List<String> =
    parseDelimitedListPreserveEmpty(raw).filter { it.isNotEmpty() }

// --- Shared overlay back helper ---

internal class ViewOverlayBackHandler(
    private val isOpen: () -> Boolean,
    private val onBack: () -> Unit,
) {
    private var registration: ViewBackRegistration? = null
    private var registeredDispatcher: ViewBackDispatcher? = null

    private val callback = object : ViewBackCallback {
        override fun onBackStarted() {}
        override fun onBackProgressed(progress: Float) {}
        override fun onBackInvoked() {
            if (isOpen()) onBack()
        }
        override fun onBackCancelled() {}
    }

    fun sync(open: Boolean, dispatcher: ViewBackDispatcher?, attached: Boolean) {
        val shouldIntercept = attached && dispatcher != null && open
        if (!shouldIntercept) {
            unregister()
            return
        }
        if (registration == null || registeredDispatcher !== dispatcher) {
            unregister()
            registeredDispatcher = dispatcher
            registration = dispatcher.register(ViewBackDispatcher.PRIORITY_OVERLAY, callback)
        }
    }

    fun detach() {
        unregister()
    }

    private fun unregister() {
        registration?.unregister()
        registration = null
        registeredDispatcher = null
    }
}

// --- Pure date/time parsing & formatting helpers ---

internal data class ParsedDate(val year: Int, val month: Int, val day: Int)
internal data class ParsedTime(val hour: Int, val minute: Int)

internal fun parseIsoDate(value: String): ParsedDate? {
    val parts = value.trim().split('-')
    if (parts.size != 3) return null
    val y = parts[0].toIntOrNull() ?: return null
    val m = parts[1].toIntOrNull() ?: return null
    val d = parts[2].toIntOrNull() ?: return null
    if (y !in 1900..2100 || m !in 1..12 || d !in 1..31) return null
    return ParsedDate(y, m, d)
}

internal fun formatIsoDate(year: Int, month: Int, day: Int): String =
    String.format(Locale.US, "%04d-%02d-%02d", year, month, day)

internal fun parseIsoTime(value: String): ParsedTime? {
    val parts = value.trim().split(':')
    if (parts.size < 2) return null
    val h = parts[0].toIntOrNull() ?: return null
    val m = parts[1].toIntOrNull() ?: return null
    if (h !in 0..23 || m !in 0..59) return null
    return ParsedTime(h, m)
}

internal fun formatIsoTime(hour: Int, minute: Int): String =
    String.format(Locale.US, "%02d:%02d", hour, minute)

// --- 1. Dialog (@perigee/dialog) ---

/** Retained View for `@perigee/dialog` rendering a scrim and centered modal card. */
open class PerigeeDialogView(context: Context) : PerigeeCanvasGroup(context) {
    protected var props: DialogProps = DialogCodec.initial
    private var boundNode: ViewNodeScope<DialogProps>? = null
    private val backDispatcher = AndroidViewBackDispatcher(this)
    private val backHandler = ViewOverlayBackHandler(
        isOpen = { props.open },
        onBack = { requestDismiss() },
    )
    protected val scrimPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.FILL
        color = 0x7A000000
    }
    protected val cardPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    protected val titlePaint = TextPaint(Paint.ANTI_ALIAS_FLAG).apply { textAlign = Paint.Align.LEFT }
    protected val cardRect = RectF()

    protected open val cardCornerDp: Float get() = 24f

    override val alwaysDrawsSelf: Boolean get() = true

    init {
        setWillNotDraw(false)
        clipChildren = true
    }

    open fun bindDialog(node: ViewNodeScope<DialogProps>) {
        boundNode = node
        props = node.props
        applySharedStyle(node.shared, node.theme, node.density)
        visibility = if (props.open) VISIBLE else GONE
        isClickable = props.open
        isFocusable = props.open
        elevation = if (props.open) 16f * hostDensity else 0f
        updatePaints(node.textEnvironment)
        backHandler.sync(props.open, backDispatcher, isAttachedToWindow)
        applyViewAccessibility(
            this,
            resolveAccessibilityMetadata(
                shared = node.shared,
                defaultLabel = props.title.ifEmpty { null },
                defaultRoleClassName = "android.app.Dialog",
                density = node.density,
            ),
        )
        requestLayout()
        invalidate()
    }

    protected open fun updatePaints(env: ViewTextEnvironment?) {
        val theme = themeScope ?: ViewTheme.root { ViewPalette.Light }
        val tokens = Material3ColorTokens.resolve(theme)
        cardPaint.color = tokens.surfaceContainerHigh
        titlePaint.color = tokens.onSurface
        titlePaint.textSize = 22f * hostDensity
        titlePaint.typeface = resolvedTitleTypeface(env, 600)
    }

    fun refreshPalette() {
        refreshSharedPalette()
        updatePaints(boundNode?.textEnvironment)
        invalidate()
    }

    fun unbindBack() {
        backHandler.detach()
    }

    override fun onAttachedToWindow() {
        super.onAttachedToWindow()
        backHandler.sync(props.open, backDispatcher, true)
    }

    override fun onDetachedFromWindow() {
        backHandler.detach()
        super.onDetachedFromWindow()
    }

    private fun requestDismiss() {
        val node = boundNode ?: return
        if (props.canDismiss) {
            node.emitter.emit(DialogCodec.onDismiss())
        } else {
            node.emitter.emit(DialogCodec.onBackBlocked())
        }
    }

    private fun computeCardBounds(w: Float, h: Float) {
        val maxW = (w - 48f * hostDensity).coerceAtLeast(240f * hostDensity).coerceAtMost(560f * hostDensity)
        val cardW = min(maxW, (w - 32f * hostDensity).coerceAtLeast(0f))
        val titleH = if (props.title.isNotEmpty()) 44f * hostDensity else 0f
        var contentH = 0f
        for (i in 0 until childCount) {
            val child = getChildAt(i)
            val lp = child.layoutParams as? LayoutParams ?: continue
            val bottom = (lp.rect.y + lp.rect.height).toFloat()
            if (bottom > contentH) contentH = bottom
        }
        val pad = 24f * hostDensity
        val desiredH = (titleH + contentH + pad * 2f).coerceIn(
            120f * hostDensity,
            (h - 64f * hostDensity).coerceAtLeast(120f * hostDensity),
        )
        val left = (w - cardW) * 0.5f
        val top = (h - desiredH) * 0.5f
        cardRect.set(left, top, left + cardW, top + desiredH)
    }

    override fun layoutManagedChildren(parentWidth: Int) {
        if (!props.open) return
        val w = width.toFloat().coerceAtLeast(parentWidth.toFloat())
        val h = height.toFloat()
        computeCardBounds(w, h)
        val pad = (24f * hostDensity).roundToInt()
        val titleOffset = if (props.title.isNotEmpty()) (44f * hostDensity).roundToInt() else 0
        val ox = cardRect.left.roundToInt() + pad
        val oy = cardRect.top.roundToInt() + pad + titleOffset
        val contentW = (cardRect.width() - pad * 2f).roundToInt().coerceAtLeast(0)
        for (i in 0 until childCount) {
            val child = getChildAt(i)
            val lp = child.layoutParams as? LayoutParams ?: continue
            val bounds = resolveChildBounds(lp.rect, contentW, rtlMirror)
            child.layout(ox + bounds.left, oy + bounds.top, ox + bounds.right, oy + bounds.bottom)
        }
    }

    override fun onTouchEvent(event: MotionEvent): Boolean {
        if (!props.open) return false
        if (event.actionMasked == MotionEvent.ACTION_UP) {
            if (!cardRect.contains(event.x, event.y)) {
                requestDismiss()
            }
        }
        return true
    }

    override fun dispatchDraw(canvas: Canvas) {
        if (!props.open) return
        val w = width.toFloat()
        val h = height.toFloat()
        if (w <= 0f || h <= 0f) return
        computeCardBounds(w, h)
        canvas.drawRect(0f, 0f, w, h, scrimPaint)
        val radius = cardCornerDp * hostDensity
        canvas.drawRoundRect(cardRect, radius, radius, cardPaint)
        if (props.title.isNotEmpty()) {
            val pad = 24f * hostDensity
            val fm = titlePaint.fontMetrics
            val baseline = cardRect.top + pad + 18f * hostDensity - (fm.ascent + fm.descent) * 0.5f
            val maxW = (cardRect.width() - pad * 2f).coerceAtLeast(0f)
            canvas.drawText(ellipsizePaintText(props.title, titlePaint, maxW), cardRect.left + pad, baseline, titlePaint)
        }
        val save = canvas.save()
        canvas.clipRect(cardRect)
        super.dispatchDraw(canvas)
        canvas.restoreToCount(save)
    }
}

/** Material 3 Expressive modal dialog with 28dp ExtraLarge corners and Level 3 surface tint. */
class Material3DialogView(context: Context) : PerigeeDialogView(context) {
    override val cardCornerDp: Float get() = 28f

    override fun updatePaints(env: ViewTextEnvironment?) {
        super.updatePaints(env)
        titlePaint.textSize = 24f * hostDensity
    }
}

internal class ViewDialogBinding(
    override val id: String = ViewBuiltinsPlugin.DIALOG,
    override val design: String = ViewBuiltinsPlugin.DESIGN,
    private val createFactory: (Context) -> PerigeeDialogView = { PerigeeDialogView(it) },
) : ViewComponentBinding<DialogProps> {
    override val codec = DialogCodec
    override val behaviors = listOf("dialog", "modal")
    override fun createView(context: Context): View = createFactory(context)
    override fun updateView(view: View, node: ViewNodeScope<DialogProps>) {
        (view as PerigeeDialogView).bindDialog(node)
    }
    override fun updatePalette(view: View, node: ViewNodeScope<DialogProps>) {
        (view as PerigeeDialogView).refreshPalette()
    }
    override fun destroyView(view: View, node: ViewNodeScope<DialogProps>) {
        (view as PerigeeDialogView).unbindBack()
    }
}

// --- 2. Snackbar (@perigee/snackbar) ---

/** Retained View for `@perigee/snackbar` rendering a bottom floating inverse-surface banner. */
open class PerigeeSnackbarView(context: Context) : View(context) {
    protected var props: SnackbarProps = SnackbarCodec.initial
    protected var themeScope: ViewTheme = ViewTheme.root { ViewPalette.Light }
    protected var hostDensity: Float = 1f
    private var boundNode: ViewNodeScope<SnackbarProps>? = null
    private val bgPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    private val textPaint = TextPaint(Paint.ANTI_ALIAS_FLAG).apply { textAlign = Paint.Align.LEFT }
    private val actionPaint = TextPaint(Paint.ANTI_ALIAS_FLAG).apply { textAlign = Paint.Align.RIGHT }
    private val barRect = RectF()
    private val actionRect = RectF()
    private val handler: Handler? = Looper.getMainLooper()?.let { Handler(it) }
    private var dismissRunnable: Runnable? = null

    /** What the bar says. It keeps its last words on the way out. */
    private var content: SnackbarProps = SnackbarCodec.initial
    private val arrival = ViewSpringAnimation(0f, 0.004f) { value ->
        if (value <= 0f && !props.open) visibility = GONE
        invalidate()
    }
    private val swipe = ViewSpringAnimation(0f, 0.5f) { invalidate() }
    private var downX = 0f
    private var swiping = false
    private var swipedAway = false
    private var velocity: VelocityTracker? = null

    protected open val cornerDp: Float get() = 8f

    open fun bind(node: ViewNodeScope<SnackbarProps>) {
        val wasOpen = props.open
        val prevMsg = props.message
        val prevDur = props.durationMs
        boundNode = node
        props = node.props
        themeScope = node.theme
        hostDensity = node.density
        if (props.open) {
            content = props
            visibility = VISIBLE
            if (!wasOpen || prevMsg != props.message) {
                swipedAway = false
                if (!swiping) swipe.snapTo(0f)
            }
            arrival.animateTo(1f, themeScope.motion.fastSpatial)
        } else if (wasOpen && isAttachedToWindow && !swipedAway) {
            arrival.animateTo(0f, themeScope.motion.fastEffects)
        } else if (wasOpen || !arrival.isRunning) {
            arrival.snapTo(0f)
            visibility = GONE
        }
        isClickable = props.open
        elevation = if (props.open) 6f * hostDensity else 0f
        updatePaints(node.textEnvironment)
        applyViewAccessibility(
            this,
            resolveAccessibilityMetadata(
                shared = node.shared,
                defaultLabel = props.message.ifEmpty { null },
                defaultRoleClassName = "android.view.View",
                density = node.density,
            ),
        )
        if (!props.open) {
            cancelTimer()
        } else if (!wasOpen || prevMsg != props.message || prevDur != props.durationMs) {
            scheduleTimer()
        }
        invalidate()
    }

    protected open fun updatePaints(env: ViewTextEnvironment?) {
        val tokens = Material3ColorTokens.resolve(themeScope)
        bgPaint.color = tokens.inverseSurface
        textPaint.color = tokens.inverseOnSurface
        textPaint.textSize = 14f * hostDensity
        textPaint.typeface = resolvedLabelTypeface(env, 400)
        actionPaint.color = tokens.inversePrimary
        actionPaint.textSize = 14f * hostDensity
        actionPaint.typeface = resolvedTitleTypeface(env, 600)
    }

    fun refreshPalette(theme: ViewTheme) {
        themeScope = theme
        updatePaints(boundNode?.textEnvironment)
        invalidate()
    }

    private fun cancelTimer() {
        dismissRunnable?.let { handler?.removeCallbacks(it) }
        dismissRunnable = null
    }

    private fun scheduleTimer() {
        cancelTimer()
        val delay = props.durationMs.toLong()
        if (delay <= 0L) return
        val r = Runnable {
            if (props.open && !swipedAway) {
                boundNode?.emitter?.emit(SnackbarCodec.onDismiss())
            }
        }
        dismissRunnable = r
        handler?.postDelayed(r, delay)
    }

    override fun onDetachedFromWindow() {
        cancelTimer()
        arrival.finish()
        swipe.finish()
        endSwipe()
        super.onDetachedFromWindow()
    }

    private fun endSwipe() {
        swiping = false
        velocity?.recycle()
        velocity = null
    }

    /** Follows a sideways swipe. Returns whether the event belongs to one. */
    private fun trackSwipe(event: MotionEvent): Boolean {
        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN -> {
                endSwipe()
                downX = event.x - swipe.value
                velocity = VelocityTracker.obtain().also { it.addMovement(event) }
                return false
            }
            MotionEvent.ACTION_MOVE -> {
                val tracker = velocity ?: return false
                tracker.addMovement(event)
                val dx = event.x - downX
                if (!swiping && abs(dx) > ViewConfiguration.get(context).scaledTouchSlop) {
                    swiping = true
                    // The message must not time out under the finger.
                    cancelTimer()
                    parent?.requestDisallowInterceptTouchEvent(true)
                }
                if (swiping) swipe.snapTo(dx)
                return swiping
            }
            MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> {
                if (!swiping) {
                    endSwipe()
                    return false
                }
                velocity?.computeCurrentVelocity(1000)
                val speed = velocity?.xVelocity ?: 0f
                endSwipe()
                val leaves = event.actionMasked == MotionEvent.ACTION_UP &&
                    swipeDismisses(swipe.value, speed, barRect.width(), hostDensity)
                if (leaves) {
                    swipedAway = true
                    val side = if (swipe.value < 0f) -1f else 1f
                    swipe.animateTo(side * width, themeScope.motion.defaultEffects)
                    boundNode?.emitter?.emit(SnackbarCodec.onDismiss())
                } else {
                    swipe.animateTo(0f, themeScope.motion.fastSpatial)
                    scheduleTimer()
                }
                return true
            }
        }
        return false
    }

    override fun onTouchEvent(event: MotionEvent): Boolean {
        if (!props.open || swipedAway) return false
        if (event.actionMasked == MotionEvent.ACTION_DOWN && !barRect.contains(event.x, event.y)) return false
        if (trackSwipe(event)) return true
        if (event.actionMasked == MotionEvent.ACTION_UP) {
            if (props.actionLabel.isNotEmpty() && actionRect.contains(event.x, event.y)) {
                cancelTimer()
                boundNode?.emitter?.emit(SnackbarCodec.onAction())
                return true
            }
            if (barRect.contains(event.x, event.y)) {
                cancelTimer()
                boundNode?.emitter?.emit(SnackbarCodec.onDismiss())
                return true
            }
        }
        return barRect.contains(event.x, event.y)
    }

    override fun onDraw(canvas: Canvas) {
        val arrived = arrival.value
        if (arrived <= 0f) return
        val props = content
        val w = width.toFloat()
        val h = height.toFloat()
        if (w <= 0f || h <= 0f) return
        val marginX = 16f * hostDensity
        val barW = (w - marginX * 2f).coerceAtMost(520f * hostDensity).coerceAtLeast(0f)
        val barH = 48f * hostDensity
        val bottomInset = runCatching { rootWindowInsets }.getOrNull()?.let { insets ->
            if (Build.VERSION.SDK_INT >= 30) {
                insets.getInsets(WindowInsets.Type.navigationBars()).bottom.toFloat()
            } else {
                @Suppress("DEPRECATION")
                insets.systemWindowInsetBottom.toFloat()
            }
        } ?: 0f
        val left = (w - barW) * 0.5f
        val bottom = (h - bottomInset - 16f * hostDensity).coerceAtLeast(barH)
        barRect.set(left, bottom - barH, left + barW, bottom)
        val radius = cornerDp * hostDensity
        val moved = arrived != 1f || swipe.value != 0f
        if (moved) {
            val opacity = arrived.coerceIn(0f, 1f) * (1f - abs(swipe.value) / w).coerceIn(0f, 1f)
            canvas.saveLayerAlpha(0f, 0f, w, h, (255f * opacity).toInt())
            canvas.translate(swipe.value, (1f - arrived) * (barH + 16f * hostDensity) * 0.5f)
            val scale = 0.9f + 0.1f * arrived
            canvas.scale(scale, scale, barRect.centerX(), barRect.bottom)
        }
        canvas.drawRoundRect(barRect, radius, radius, bgPaint)

        val padX = 16f * hostDensity
        val cy = barRect.centerY()
        val fm = textPaint.fontMetrics
        val baseline = cy - (fm.ascent + fm.descent) * 0.5f
        val actionW = if (props.actionLabel.isNotEmpty()) actionPaint.measureText(props.actionLabel) + 20f * hostDensity else 0f
        if (props.actionLabel.isNotEmpty()) {
            actionRect.set(barRect.right - actionW - padX * 0.5f, barRect.top, barRect.right, barRect.bottom)
            canvas.drawText(props.actionLabel, barRect.right - padX, baseline, actionPaint)
        } else {
            actionRect.setEmpty()
        }
        val maxMsgW = (barW - padX * 2f - actionW).coerceAtLeast(0f)
        val msg = ellipsizePaintText(props.message, textPaint, maxMsgW)
        canvas.drawText(msg, barRect.left + padX, baseline, textPaint)
        if (moved) canvas.restore()
    }
}

/** Whether a swipe that ended at [offset] with [speed], in pixels, takes the message away. */
internal fun swipeDismisses(offset: Float, speed: Float, width: Float, density: Float): Boolean {
    if (width <= 0f || offset == 0f) return false
    val flung = abs(speed) > 600f * density
    if (flung) return speed * offset > 0f
    return abs(offset) > width * 0.35f
}

/** Material 3 Expressive Snackbar (`SnackbarTokens.ContainerShape` = `CornerExtraSmall`, 4dp). */
class Material3SnackbarView(context: Context) : PerigeeSnackbarView(context) {
    override val cornerDp: Float get() = Material3ShapeScale.EXTRA_SMALL_DP
}

internal class ViewSnackbarBinding(
    override val id: String = ViewBuiltinsPlugin.SNACKBAR,
    override val design: String = ViewBuiltinsPlugin.DESIGN,
    private val createFactory: (Context) -> PerigeeSnackbarView = { PerigeeSnackbarView(it) },
) : ViewComponentBinding<SnackbarProps> {
    override val codec = SnackbarCodec
    override val behaviors = listOf("overlay", "snackbar")
    override fun createView(context: Context): View = createFactory(context)
    override fun updateView(view: View, node: ViewNodeScope<SnackbarProps>) {
        (view as PerigeeSnackbarView).bind(node)
    }
    override fun updatePalette(view: View, node: ViewNodeScope<SnackbarProps>) {
        (view as PerigeeSnackbarView).refreshPalette(node.theme)
    }
}

// --- 3. SearchBar (@perigee/search-bar) ---

/** Retained View for `@perigee/search-bar` wrapping a native EditText in a pill container. */
open class PerigeeSearchBarView(context: Context) : ViewGroup(context) {
    protected var props: SearchBarProps = SearchBarCodec.initial
    protected var themeScope: ViewTheme = ViewTheme.root { ViewPalette.Light }
    protected var hostDensity: Float = 1f
    private var boundNode: ViewNodeScope<SearchBarProps>? = null
    private var localSeq: Int = 0
    private var suppressingWatcher: Boolean = false
    protected val bgPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    protected val strokePaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.STROKE }
    private val iconPaint = Paint(Paint.ANTI_ALIAS_FLAG)
    private val fallbackTextPaint = TextPaint(Paint.ANTI_ALIAS_FLAG)
    private val iconPath = Path()
    private val rectF = RectF()
    private val clearRect = RectF()

    val editText: EditText = EditText(context).apply {
        background = null
        isSingleLine = true
        imeOptions = EditorInfo.IME_ACTION_SEARCH
        gravity = Gravity.CENTER_VERTICAL
        setPadding(0, 0, 0, 0)
    }

    init {
        setWillNotDraw(false)
        addView(editText)
        editText.addTextChangedListener(object : TextWatcher {
            override fun beforeTextChanged(s: CharSequence?, start: Int, count: Int, after: Int) {}
            override fun onTextChanged(s: CharSequence?, start: Int, before: Int, count: Int) {}
            override fun afterTextChanged(s: Editable?) {
                if (suppressingWatcher) return
                val text = s?.toString() ?: ""
                localSeq += 1
                boundNode?.emitter?.emit(SearchBarCodec.onEdit(text, localSeq))
                invalidate()
            }
        })
        editText.setOnEditorActionListener { _, actionId, _ ->
            if (actionId == EditorInfo.IME_ACTION_SEARCH || actionId == EditorInfo.IME_ACTION_DONE) {
                boundNode?.emitter?.emit(SearchBarCodec.onSubmit(editText.text?.toString() ?: ""))
                true
            } else {
                false
            }
        }
    }

    open fun bind(node: ViewNodeScope<SearchBarProps>) {
        val prevProps = props
        boundNode = node
        props = node.props
        themeScope = node.theme
        hostDensity = node.density
        val enabled = !props.disabled
        if (isEnabled != enabled) isEnabled = enabled
        if (editText.isEnabled != enabled) editText.isEnabled = enabled
        if (editText.hint?.toString() != props.placeholder) {
            editText.hint = props.placeholder
        }
        val targetTextSizePx = 16f * hostDensity
        if (abs(editText.textSize - targetTextSizePx) > 0.25f) {
            editText.setTextSize(TypedValue.COMPLEX_UNIT_PX, targetTextSizePx)
        }
        val targetTypeface = resolvedLabelTypeface(node.textEnvironment, 400)
        if (editText.typeface != targetTypeface) {
            editText.typeface = targetTypeface
        }
        if (props.editSeq >= localSeq) {
            localSeq = props.editSeq
            val current = editText.text?.toString() ?: ""
            if (current != props.value) {
                suppressingWatcher = true
                editText.setText(props.value)
                editText.setSelection(props.value.length)
                suppressingWatcher = false
            }
        }
        updateColors()
        applyViewAccessibility(
            this,
            resolveAccessibilityMetadata(
                shared = node.shared,
                defaultLabel = props.placeholder.ifEmpty { "Search" },
                defaultRoleClassName = "android.widget.EditText",
                enabled = !props.disabled,
                density = node.density,
            ),
        )
        if (prevProps.disabled != props.disabled || prevProps.placeholder != props.placeholder) {
            requestLayout()
        }
        invalidate()
    }

    protected open fun updateColors() {
        val tokens = Material3ColorTokens.resolve(themeScope)
        bgPaint.color = tokens.surfaceContainerHigh
        strokePaint.color = tokens.outlineVariant
        strokePaint.strokeWidth = 1f * hostDensity
        editText.setTextColor(tokens.onSurface)
        editText.setHintTextColor(tokens.onSurfaceVariant)
    }

    fun refreshPalette(theme: ViewTheme) {
        themeScope = theme
        updateColors()
        invalidate()
    }

    override fun onMeasure(widthMeasureSpec: Int, heightMeasureSpec: Int) {
        val w = MeasureSpec.getSize(widthMeasureSpec)
        val h = MeasureSpec.getSize(heightMeasureSpec)
        val leadPx = (48f * hostDensity).roundToInt()
        val trailPx = (44f * hostDensity).roundToInt()
        val editW = (w - leadPx - trailPx).coerceAtLeast(0)
        editText.measure(
            MeasureSpec.makeMeasureSpec(editW, MeasureSpec.EXACTLY),
            MeasureSpec.makeMeasureSpec(h.coerceAtLeast(0), MeasureSpec.EXACTLY),
        )
        setMeasuredDimension(w, h)
    }

    override fun onLayout(changed: Boolean, l: Int, t: Int, r: Int, b: Int) {
        val w = r - l
        val h = b - t
        val leadPx = (48f * hostDensity).roundToInt()
        val trailPx = (44f * hostDensity).roundToInt()
        editText.layout(leadPx, 0, (w - trailPx).coerceAtLeast(leadPx), h)
        clearRect.set((w - trailPx).toFloat(), 0f, w.toFloat(), h.toFloat())
    }

    override fun onTouchEvent(event: MotionEvent): Boolean {
        if (!props.disabled && event.actionMasked == MotionEvent.ACTION_UP) {
            val hasText = !(editText.text.isNullOrEmpty())
            if (hasText && clearRect.contains(event.x, event.y)) {
                suppressingWatcher = true
                editText.setText("")
                suppressingWatcher = false
                localSeq += 1
                boundNode?.emitter?.emit(SearchBarCodec.onEdit("", localSeq))
                boundNode?.emitter?.emit(SearchBarCodec.onClear())
                invalidate()
                return true
            }
            editText.requestFocus()
        }
        return super.onTouchEvent(event)
    }

    override fun onDraw(canvas: Canvas) {
        val w = width.toFloat()
        val h = height.toFloat()
        if (w <= 0f || h <= 0f) return
        val tokens = Material3ColorTokens.resolve(themeScope)
        val radius = h * 0.5f
        rectF.set(0f, 0f, w, h)
        canvas.drawRoundRect(rectF, radius, radius, bgPaint)
        if (strokePaint.color != 0) {
            val inset = strokePaint.strokeWidth * 0.5f
            rectF.set(inset, inset, w - inset, h - inset)
            canvas.drawRoundRect(rectF, (radius - inset).coerceAtLeast(0f), (radius - inset).coerceAtLeast(0f), strokePaint)
        }
        val iconColor = argbWithAlpha(tokens.onSurfaceVariant, if (props.disabled) 0.38f else 1f)
        ViewVectorIcons.draw(
            canvas, "search", 26f * hostDensity, h * 0.5f, 20f * hostDensity, iconColor, false,
            iconPaint, fallbackTextPaint, iconPath,
        )
        if (!editText.text.isNullOrEmpty() && !props.disabled) {
            ViewVectorIcons.draw(
                canvas, "x", w - 22f * hostDensity, h * 0.5f, 18f * hostDensity, iconColor, false,
                iconPaint, fallbackTextPaint, iconPath,
            )
        }
    }
}

/** Material 3 Expressive SearchBar with tonal SurfaceContainerHigh pill styling. */
class Material3SearchBarView(context: Context) : PerigeeSearchBarView(context) {
    override fun updateColors() {
        super.updateColors()
        strokePaint.color = 0
    }
}

internal class ViewSearchBarBinding(
    override val id: String = ViewBuiltinsPlugin.SEARCH_BAR,
    override val design: String = ViewBuiltinsPlugin.DESIGN,
    private val createFactory: (Context) -> PerigeeSearchBarView = { PerigeeSearchBarView(it) },
) : ViewComponentBinding<SearchBarProps> {
    override val codec = SearchBarCodec
    override val behaviors = listOf("accessible_name", "disabled", "editable", "focus", "ime", "keyboard")
    override val metrics = mapOf("search_bar" to VIEW_SEARCH_BAR_METRICS)
    override fun createView(context: Context): View = createFactory(context)
    override fun updateView(view: View, node: ViewNodeScope<SearchBarProps>) {
        (view as PerigeeSearchBarView).bind(node)
    }
    override fun updatePalette(view: View, node: ViewNodeScope<SearchBarProps>) {
        (view as PerigeeSearchBarView).refreshPalette(node.theme)
    }
}

// --- 4. Menu (@perigee/menu) ---

/** Colors of one menu: container, label and icon inks, and the selected row. */
data class ViewMenuColors(
    val container: Int,
    val ink: Int,
    val iconInk: Int,
    val selectedFill: Int,
    val selectedInk: Int,
)

/**
 * Retained View for `@perigee/menu` rendering a modal overlay menu list. An item that is only `-`
 * starts a new group: this design separates groups with a divider inside one card.
 */
open class PerigeeMenuView(context: Context) : View(context) {
    protected var props: MenuProps = MenuCodec.initial
    protected var themeScope: ViewTheme = ViewTheme.root { ViewPalette.Light }
    protected var hostDensity: Float = 1f
    private var boundNode: ViewNodeScope<MenuProps>? = null
    private var entries: List<String> = emptyList()
    private var icons: List<String> = emptyList()

    /** Indices into the entries for each group, in order. Separators are not in any group. */
    protected var groups: List<List<Int>> = emptyList()
    private val backDispatcher = AndroidViewBackDispatcher(this)
    private val backHandler = ViewOverlayBackHandler(
        isOpen = { props.open },
        onBack = { boundNode?.emitter?.emit(MenuCodec.onDismiss()) },
    )
    private val scrimPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.FILL
        color = 0x52000000
    }
    protected val cardPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    private val selectedPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    private val dividerPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    private val textPaint = TextPaint(Paint.ANTI_ALIAS_FLAG).apply { textAlign = Paint.Align.LEFT }
    private val iconPaint = Paint(Paint.ANTI_ALIAS_FLAG)
    private val iconPath = Path()
    protected val cardRect = RectF()
    private val rowRect = RectF()
    protected val groupPath = Path()

    /** Top of each entry's row in px, relative to the card; separators keep `NaN`. */
    private var rowTops: FloatArray = FloatArray(0)

    protected open val cardCornerDp: Float get() = 12f

    /** Space between two groups: the divider and the space around it. */
    protected open val groupGapDp: Float get() = 17f

    /** Space above and below the rows of one group. */
    protected open val groupPaddingDp: Float get() = 8f

    protected open fun resolveMenuColors(tokens: Material3ColorTokens): ViewMenuColors =
        if (props.vibrant) {
            ViewMenuColors(tokens.tertiaryContainer, tokens.onTertiaryContainer, tokens.onTertiaryContainer, tokens.tertiary, tokens.onTertiary)
        } else {
            ViewMenuColors(tokens.surfaceContainer, tokens.onSurface, tokens.onSurface, tokens.secondaryContainer, tokens.onSecondaryContainer)
        }

    open fun bind(node: ViewNodeScope<MenuProps>) {
        boundNode = node
        props = node.props
        themeScope = node.theme
        hostDensity = node.density
        entries = parseDelimitedList(props.items)
        icons = parseDelimitedListPreserveEmpty(props.icons)
        groups = menuGroups(entries)
        val shown = props.open && groups.isNotEmpty()
        visibility = if (shown) VISIBLE else GONE
        isClickable = props.open
        elevation = if (props.open) 12f * hostDensity else 0f
        textPaint.textSize = 15f * hostDensity
        textPaint.typeface = resolvedLabelTypeface(node.textEnvironment, 400)
        backHandler.sync(shown, backDispatcher, isAttachedToWindow)
        invalidate()
    }

    fun refreshPalette(theme: ViewTheme) {
        themeScope = theme
        invalidate()
    }

    fun unbindBack() {
        backHandler.detach()
    }

    override fun onAttachedToWindow() {
        super.onAttachedToWindow()
        backHandler.sync(props.open && groups.isNotEmpty(), backDispatcher, true)
    }

    override fun onDetachedFromWindow() {
        backHandler.detach()
        super.onDetachedFromWindow()
    }

    private fun computeCardBounds(w: Float, h: Float) {
        val rowH = 48f * hostDensity
        val pad = groupPaddingDp * hostDensity
        val gap = groupGapDp * hostDensity
        rowTops = FloatArray(entries.size) { Float.NaN }
        var y = 0f
        groups.forEachIndexed { g, rows ->
            if (g > 0) y += gap
            y += pad
            for (index in rows) {
                rowTops[index] = y
                y += rowH
            }
            y += pad
        }
        val cardW = (w - 48f * hostDensity).coerceIn(180f * hostDensity, 280f * hostDensity)
        val cardH = y.coerceAtMost((h - 64f * hostDensity).coerceAtLeast(rowH))
        val left = (w - cardW) * 0.5f
        val top = (h - cardH) * 0.5f
        cardRect.set(left, top, left + cardW, top + cardH)
    }

    /** The bounds of group [g] relative to the window, in px. */
    protected fun groupBounds(g: Int, out: RectF) {
        val rows = groups[g]
        val pad = groupPaddingDp * hostDensity
        val rowH = 48f * hostDensity
        val top = cardRect.top + rowTops[rows.first()] - pad
        val bottom = cardRect.top + rowTops[rows.last()] + rowH + pad
        out.set(cardRect.left, top, cardRect.right, bottom.coerceAtMost(cardRect.bottom))
    }

    override fun onTouchEvent(event: MotionEvent): Boolean {
        if (!props.open || groups.isEmpty()) return false
        if (event.actionMasked == MotionEvent.ACTION_UP) {
            if (!cardRect.contains(event.x, event.y)) {
                boundNode?.emitter?.emit(MenuCodec.onDismiss())
                return true
            }
            val rowH = 48f * hostDensity
            val y = event.y - cardRect.top
            val idx = rowTops.indices.firstOrNull { i ->
                val top = rowTops[i]
                !top.isNaN() && y >= top && y < top + rowH
            }
            if (idx != null) {
                boundNode?.emitter?.emit(MenuCodec.onSelect(entries[idx], idx))
            }
        }
        return true
    }

    /** Draws the containers. This design draws one card with dividers between the groups. */
    protected open fun drawContainers(canvas: Canvas, colors: ViewMenuColors, tokens: Material3ColorTokens) {
        cardPaint.color = colors.container
        val radius = cardCornerDp * hostDensity
        canvas.drawRoundRect(cardRect, radius, radius, cardPaint)
        dividerPaint.color = tokens.outlineVariant
        val gap = groupGapDp * hostDensity
        for (g in 1 until groups.size) {
            groupBounds(g, rowRect)
            val y = rowRect.top - gap * 0.5f
            canvas.drawRect(cardRect.left, y - 0.5f * hostDensity, cardRect.right, y + 0.5f * hostDensity, dividerPaint)
        }
    }

    override fun onDraw(canvas: Canvas) {
        if (!props.open || groups.isEmpty()) return
        val w = width.toFloat()
        val h = height.toFloat()
        if (w <= 0f || h <= 0f) return
        computeCardBounds(w, h)
        val tokens = Material3ColorTokens.resolve(themeScope)
        val colors = resolveMenuColors(tokens)
        canvas.drawRect(0f, 0f, w, h, scrimPaint)
        canvas.save()
        canvas.clipRect(cardRect)
        drawContainers(canvas, colors, tokens)

        val rowH = 48f * hostDensity
        val hInset = 8f * hostDensity
        val fm = textPaint.fontMetrics
        for (i in entries.indices) {
            val rowTop = rowTops[i]
            if (rowTop.isNaN()) continue
            val label = entries[i]
            val selected = label == props.selected && props.selected.isNotEmpty()
            val top = cardRect.top + rowTop
            val cy = top + rowH * 0.5f
            if (selected) {
                selectedPaint.color = colors.selectedFill
                rowRect.set(cardRect.left + hInset, top + 2f * hostDensity, cardRect.right - hInset, top + rowH - 2f * hostDensity)
                canvas.drawRoundRect(rowRect, 12f * hostDensity, 12f * hostDensity, selectedPaint)
            }
            val ink = if (selected) colors.selectedInk else colors.ink
            val iconName = icons.getOrNull(i)?.takeIf { it.isNotEmpty() }
            var textX = cardRect.left + 16f * hostDensity
            if (iconName != null) {
                ViewVectorIcons.draw(
                    canvas, iconName, cardRect.left + 26f * hostDensity, cy, 20f * hostDensity,
                    if (selected) colors.selectedInk else colors.iconInk, selected,
                    iconPaint, textPaint, iconPath,
                )
                textX = cardRect.left + 48f * hostDensity
            }
            textPaint.color = ink
            val baseline = cy - (fm.ascent + fm.descent) * 0.5f
            val maxW = (cardRect.right - textX - 16f * hostDensity).coerceAtLeast(0f)
            canvas.drawText(ellipsizePaintText(label, textPaint, maxW), textX, baseline, textPaint)
        }
        canvas.restore()
    }
}

/** Splits menu entries into groups at entries that are only `-`. Empty groups are dropped. */
internal fun menuGroups(entries: List<String>): List<List<Int>> {
    val groups = ArrayList<List<Int>>()
    var current = ArrayList<Int>()
    entries.forEachIndexed { i, entry ->
        if (entry == "-") {
            if (current.isNotEmpty()) groups += current
            current = ArrayList()
        } else {
            current += i
        }
    }
    if (current.isNotEmpty()) groups += current
    return groups
}

/**
 * Material 3 Expressive menu (`StandardMenuTokens`, `VibrantMenuTokens`, `SegmentedMenuTokens`):
 * a `surfaceContainerLow` (or vibrant `tertiaryContainer`) container with `tertiaryContainer`
 * selection. Groups are separate containers 2dp apart: the first has large top and small bottom
 * corners, middle ones small corners and the last small top and large bottom corners.
 */
class Material3MenuView(context: Context) : PerigeeMenuView(context) {
    override val cardCornerDp: Float get() = Material3ShapeScale.LARGE_DP
    override val groupGapDp: Float get() = 2f

    override fun resolveMenuColors(tokens: Material3ColorTokens): ViewMenuColors =
        if (props.vibrant) {
            ViewMenuColors(tokens.tertiaryContainer, tokens.onTertiaryContainer, tokens.onTertiaryContainer, tokens.tertiary, tokens.onTertiary)
        } else {
            ViewMenuColors(tokens.surfaceContainerLow, tokens.onSurface, tokens.onSurfaceVariant, tokens.tertiaryContainer, tokens.onTertiaryContainer)
        }

    private val groupRect = RectF()

    override fun drawContainers(canvas: Canvas, colors: ViewMenuColors, tokens: Material3ColorTokens) {
        cardPaint.color = colors.container
        val large = Material3ShapeScale.LARGE_DP * hostDensity
        val small = Material3ShapeScale.SMALL_DP * hostDensity
        val count = groups.size
        for (g in 0 until count) {
            groupBounds(g, groupRect)
            val topR = if (g == 0) large else small
            val bottomR = if (g == count - 1) large else small
            groupPath.reset()
            groupPath.addRoundRect(
                groupRect,
                floatArrayOf(topR, topR, topR, topR, bottomR, bottomR, bottomR, bottomR),
                Path.Direction.CW,
            )
            canvas.drawPath(groupPath, cardPaint)
        }
    }
}

internal class ViewMenuBinding(
    override val id: String = ViewBuiltinsPlugin.MENU,
    override val design: String = ViewBuiltinsPlugin.DESIGN,
    private val createFactory: (Context) -> PerigeeMenuView = { PerigeeMenuView(it) },
) : ViewComponentBinding<MenuProps> {
    override val codec = MenuCodec
    override val behaviors = listOf("menu", "modal")
    override fun createView(context: Context): View = createFactory(context)
    override fun updateView(view: View, node: ViewNodeScope<MenuProps>) {
        (view as PerigeeMenuView).bind(node)
    }
    override fun updatePalette(view: View, node: ViewNodeScope<MenuProps>) {
        (view as PerigeeMenuView).refreshPalette(node.theme)
    }
    override fun destroyView(view: View, node: ViewNodeScope<MenuProps>) {
        (view as PerigeeMenuView).unbindBack()
    }
}

// --- 5. Picker (@perigee/picker) ---

/** Retained View for `@perigee/picker` launching native Android DatePickerDialog / TimePickerDialog. */
open class PerigeePickerView(context: Context) : View(context) {
    protected var props: PickerProps = PickerCodec.initial
    protected var themeScope: ViewTheme = ViewTheme.root { ViewPalette.Light }
    protected var hostDensity: Float = 1f
    private var boundNode: ViewNodeScope<PickerProps>? = null
    private var activeDialog: android.app.Dialog? = null
    private val bgPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    private val strokePaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.STROKE }
    private val labelPaint = TextPaint(Paint.ANTI_ALIAS_FLAG).apply { textAlign = Paint.Align.LEFT }
    private val valuePaint = TextPaint(Paint.ANTI_ALIAS_FLAG).apply { textAlign = Paint.Align.LEFT }
    private val iconPaint = Paint(Paint.ANTI_ALIAS_FLAG)
    private val iconPath = Path()
    private val rectF = RectF()

    protected open val cornerDp: Float get() = 12f

    init {
        isClickable = true
        isFocusable = true
        setOnClickListener {
            if (!props.disabled) openNativeDialog()
        }
    }

    open fun bind(node: ViewNodeScope<PickerProps>) {
        boundNode = node
        props = node.props
        themeScope = node.theme
        hostDensity = node.density
        isEnabled = !props.disabled
        bindClickAction(!props.disabled) { if (!props.disabled) openNativeDialog() }
        labelPaint.textSize = 11f * hostDensity
        labelPaint.typeface = resolvedLabelTypeface(node.textEnvironment, 500)
        valuePaint.textSize = 15f * hostDensity
        valuePaint.typeface = resolvedLabelTypeface(node.textEnvironment, 400)
        applyViewAccessibility(
            this,
            resolveAccessibilityMetadata(
                shared = node.shared,
                defaultLabel = props.label.ifEmpty { if (props.mode == PickerMode.Date) "Date" else "Time" },
                defaultRoleClassName = "android.widget.Button",
                enabled = !props.disabled,
                density = node.density,
            ),
        )
        invalidate()
    }

    fun refreshPalette(theme: ViewTheme) {
        themeScope = theme
        invalidate()
    }

    private fun openNativeDialog() {
        dismissDialog()
        val ctx = context
        if (props.mode == PickerMode.Date) {
            val cal = Calendar.getInstance()
            val parsed = parseIsoDate(props.value)
            val year = parsed?.year ?: cal.get(Calendar.YEAR)
            val monthZero = (parsed?.month?.minus(1)) ?: cal.get(Calendar.MONTH)
            val day = parsed?.day ?: cal.get(Calendar.DAY_OF_MONTH)
            val dialog = DatePickerDialog(ctx, { _, y, m, d ->
                boundNode?.emitter?.emit(PickerCodec.onChange(formatIsoDate(y, m + 1, d)))
            }, year, monthZero, day)
            parseIsoDate(props.min)?.let { minD ->
                val c = Calendar.getInstance().apply { set(minD.year, minD.month - 1, minD.day, 0, 0, 0) }
                dialog.datePicker.minDate = c.timeInMillis
            }
            parseIsoDate(props.max)?.let { maxD ->
                val c = Calendar.getInstance().apply { set(maxD.year, maxD.month - 1, maxD.day, 23, 59, 59) }
                dialog.datePicker.maxDate = c.timeInMillis
            }
            activeDialog = dialog
            dialog.show()
        } else {
            val cal = Calendar.getInstance()
            val parsed = parseIsoTime(props.value)
            val hour = parsed?.hour ?: cal.get(Calendar.HOUR_OF_DAY)
            val minute = parsed?.minute ?: cal.get(Calendar.MINUTE)
            val dialog = TimePickerDialog(ctx, { _, h, m ->
                boundNode?.emitter?.emit(PickerCodec.onChange(formatIsoTime(h, m)))
            }, hour, minute, true)
            activeDialog = dialog
            dialog.show()
        }
    }

    private fun dismissDialog() {
        activeDialog?.dismiss()
        activeDialog = null
    }

    override fun onDetachedFromWindow() {
        dismissDialog()
        super.onDetachedFromWindow()
    }

    override fun onDraw(canvas: Canvas) {
        val w = width.toFloat()
        val h = height.toFloat()
        if (w <= 0f || h <= 0f) return
        val tokens = Material3ColorTokens.resolve(themeScope)
        val fade = if (props.disabled) 0.38f else 1f
        bgPaint.color = tokens.surfaceContainerHigh
        strokePaint.color = argbWithAlpha(tokens.outline, fade)
        strokePaint.strokeWidth = 1f * hostDensity
        val radius = cornerDp * hostDensity
        rectF.set(0f, 0f, w, h)
        canvas.drawRoundRect(rectF, radius, radius, bgPaint)
        val inset = strokePaint.strokeWidth * 0.5f
        rectF.set(inset, inset, w - inset, h - inset)
        canvas.drawRoundRect(rectF, (radius - inset).coerceAtLeast(0f), (radius - inset).coerceAtLeast(0f), strokePaint)

        val iconName = if (props.mode == PickerMode.Date) "calendar" else "clock"
        val iconColor = argbWithAlpha(tokens.onSurfaceVariant, fade)
        ViewVectorIcons.draw(
            canvas, iconName, 22f * hostDensity, h * 0.5f, 20f * hostDensity, iconColor, false,
            iconPaint, valuePaint, iconPath,
        )
        ViewVectorIcons.draw(
            canvas, "chevron-down", w - 20f * hostDensity, h * 0.5f, 16f * hostDensity, iconColor, false,
            iconPaint, valuePaint, iconPath,
        )
        val textX = 42f * hostDensity
        val maxW = (w - textX - 36f * hostDensity).coerceAtLeast(0f)
        val displayValue = props.value.ifEmpty { if (props.mode == PickerMode.Date) "Select date" else "Select time" }
        valuePaint.color = argbWithAlpha(if (props.value.isNotEmpty()) tokens.onSurface else tokens.onSurfaceVariant, fade)
        if (props.label.isNotEmpty()) {
            labelPaint.color = argbWithAlpha(tokens.onSurfaceVariant, fade)
            val lfm = labelPaint.fontMetrics
            val vfm = valuePaint.fontMetrics
            canvas.drawText(ellipsizePaintText(props.label, labelPaint, maxW), textX, h * 0.32f - (lfm.ascent + lfm.descent) * 0.5f, labelPaint)
            canvas.drawText(ellipsizePaintText(displayValue, valuePaint, maxW), textX, h * 0.68f - (vfm.ascent + vfm.descent) * 0.5f, valuePaint)
        } else {
            val vfm = valuePaint.fontMetrics
            canvas.drawText(ellipsizePaintText(displayValue, valuePaint, maxW), textX, h * 0.5f - (vfm.ascent + vfm.descent) * 0.5f, valuePaint)
        }
    }
}

/** Material 3 Expressive Picker with 16dp expressive corner scale. */
class Material3PickerView(context: Context) : PerigeePickerView(context) {
    override val cornerDp: Float get() = 16f
}

internal class ViewPickerBinding(
    override val id: String = ViewBuiltinsPlugin.PICKER,
    override val design: String = ViewBuiltinsPlugin.DESIGN,
    private val createFactory: (Context) -> PerigeePickerView = { PerigeePickerView(it) },
) : ViewComponentBinding<PickerProps> {
    override val codec = PickerCodec
    override val behaviors = listOf("accessible_name", "disabled", "focus", "keyboard", "picker")
    override val metrics = mapOf("picker" to VIEW_PICKER_METRICS)
    override fun createView(context: Context): View = createFactory(context)
    override fun updateView(view: View, node: ViewNodeScope<PickerProps>) {
        (view as PerigeePickerView).bind(node)
    }
    override fun updatePalette(view: View, node: ViewNodeScope<PickerProps>) {
        (view as PerigeePickerView).refreshPalette(node.theme)
    }
}

// --- 6. NavRail (@perigee/nav-rail) ---

/** Retained View for `@perigee/nav-rail` rendering a collapsed (80dp) or expanded (220dp) side rail. */
open class PerigeeNavRailView(context: Context) : PerigeeCanvasGroup(context) {
    protected var props: NavRailProps = NavRailCodec.initial
    private var boundNode: ViewNodeScope<NavRailProps>? = null
    protected var labels: List<String> = emptyList()
    protected var icons: List<String> = emptyList()
    protected var badges: List<String> = emptyList()
    protected val railPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    protected val dividerPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.STROKE }
    protected val pillPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    protected val labelPaint = TextPaint(Paint.ANTI_ALIAS_FLAG)
    private val badgeBgPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    private val badgeTextPaint = TextPaint(Paint.ANTI_ALIAS_FLAG).apply { textAlign = Paint.Align.CENTER }
    protected val iconPaint = Paint(Paint.ANTI_ALIAS_FLAG)
    protected val iconPath = Path()
    protected val rectF = RectF()
    protected var selectedIndex: Int = 0

    /** Rail widths and item rhythm; a design overrides them together with its metrics. */
    protected open val collapsedWidthDp: Float = 80f
    protected open val expandedWidthDp: Float = 220f
    protected open fun itemRowHeightDp(expanded: Boolean): Float = if (expanded) 56f else 64f
    protected open val topOffsetDp: Float = 16f

    init {
        setWillNotDraw(false)
        clipChildren = true
    }

    open fun bindRail(node: ViewNodeScope<NavRailProps>) {
        boundNode = node
        props = node.props
        applySharedStyle(node.shared, node.theme, node.density)
        labels = parseDelimitedList(props.labels)
        icons = parseDelimitedListPreserveEmpty(props.icons)
        badges = parseDelimitedListPreserveEmpty(props.badges)
        val idx = labels.indexOf(props.selected)
        selectedIndex = if (idx >= 0) idx else 0
        labelPaint.typeface = resolvedLabelTypeface(node.textEnvironment, 500)
        badgeTextPaint.typeface = resolvedLabelTypeface(node.textEnvironment, 600)
        updateChildVisibility()
        invalidate()
    }

    private fun updateChildVisibility() {
        for (i in 0 until childCount) {
            getChildAt(i).visibility = if (i == selectedIndex) VISIBLE else GONE
        }
    }

    private fun railWidthPx(): Float =
        if (labels.isEmpty()) 0f else (if (props.expanded) expandedWidthDp else collapsedWidthDp) * hostDensity

    protected fun itemRowHeightPx(): Float = itemRowHeightDp(props.expanded) * hostDensity

    protected fun topOffsetPx(): Float = topOffsetDp * hostDensity

    override fun onTouchEvent(event: MotionEvent): Boolean {
        if (labels.isEmpty()) return super.onTouchEvent(event)
        val railW = railWidthPx()
        if (event.x <= railW) {
            if (event.actionMasked == MotionEvent.ACTION_UP) {
                val idx = ((event.y - topOffsetPx()) / itemRowHeightPx()).toInt()
                if (idx in labels.indices) {
                    boundNode?.emitter?.emit(NavRailCodec.onSelect(labels[idx]))
                }
            }
            return true
        }
        return super.onTouchEvent(event)
    }

    override fun dispatchDraw(canvas: Canvas) {
        updateChildVisibility()
        val railW = railWidthPx()
        val w = width.toFloat()
        val h = height.toFloat()
        if (railW > 0f && w > railW) {
            val save = canvas.save()
            canvas.clipRect(railW, 0f, w, h)
            super.dispatchDraw(canvas)
            canvas.restoreToCount(save)
        } else {
            super.dispatchDraw(canvas)
        }
        if (labels.isEmpty() || w <= 0f || h <= 0f) return
        drawRail(canvas, railW, h)
    }

    protected open fun drawRail(canvas: Canvas, railW: Float, h: Float) {
        val theme = themeScope ?: ViewTheme.root { ViewPalette.Light }
        val tokens = Material3ColorTokens.resolve(theme)
        val accentFill = theme.resolve(ColorRole.Accent, ColorPart.Fill)
        val accentInk = theme.resolve(ColorRole.Accent, ColorPart.Ink)
        railPaint.color = if (props.expanded) tokens.surfaceContainer else tokens.surface
        canvas.drawRect(0f, 0f, railW, h, railPaint)
        dividerPaint.color = tokens.outlineVariant
        dividerPaint.strokeWidth = 1f * hostDensity
        canvas.drawLine(railW - dividerPaint.strokeWidth * 0.5f, 0f, railW - dividerPaint.strokeWidth * 0.5f, h, dividerPaint)

        val rowH = itemRowHeightPx()
        val topStart = topOffsetPx()
        for (i in labels.indices) {
            val isSelected = i == selectedIndex
            val rowTop = topStart + i * rowH
            val iconName = icons.getOrNull(i)?.takeIf { it.isNotEmpty() }
            val badge = badges.getOrNull(i)?.takeIf { it.isNotEmpty() }
            if (props.expanded) {
                val pillLeft = 12f * hostDensity
                val pillRight = railW - 12f * hostDensity
                val pillTop = rowTop + 4f * hostDensity
                val pillBottom = rowTop + rowH - 4f * hostDensity
                val pillCy = (pillTop + pillBottom) * 0.5f
                if (isSelected) {
                    pillPaint.color = accentFill
                    rectF.set(pillLeft, pillTop, pillRight, pillBottom)
                    canvas.drawRoundRect(rectF, (pillBottom - pillTop) * 0.5f, (pillBottom - pillTop) * 0.5f, pillPaint)
                }
                val ink = if (isSelected) accentInk else tokens.onSurfaceVariant
                var textX = pillLeft + 16f * hostDensity
                if (iconName != null) {
                    ViewVectorIcons.draw(
                        canvas, iconName, pillLeft + 24f * hostDensity, pillCy, 22f * hostDensity, ink, isSelected,
                        iconPaint, labelPaint, iconPath,
                    )
                    textX = pillLeft + 46f * hostDensity
                }
                labelPaint.color = ink
                labelPaint.textSize = 14f * hostDensity
                labelPaint.textAlign = Paint.Align.LEFT
                val fm = labelPaint.fontMetrics
                val badgeSpace = if (badge != null) 34f * hostDensity else 0f
                val maxW = (pillRight - textX - 12f * hostDensity - badgeSpace).coerceAtLeast(0f)
                canvas.drawText(ellipsizePaintText(labels[i], labelPaint, maxW), textX, pillCy - (fm.ascent + fm.descent) * 0.5f, labelPaint)
                if (badge != null) {
                    drawBadge(canvas, badge, pillRight - 18f * hostDensity, pillCy, theme)
                }
            } else {
                val cx = railW * 0.5f
                val pillW = 56f * hostDensity
                val pillH = 32f * hostDensity
                val pillTop = rowTop + 6f * hostDensity
                val pillCy = pillTop + pillH * 0.5f
                if (isSelected) {
                    pillPaint.color = accentFill
                    rectF.set(cx - pillW * 0.5f, pillTop, cx + pillW * 0.5f, pillTop + pillH)
                    canvas.drawRoundRect(rectF, pillH * 0.5f, pillH * 0.5f, pillPaint)
                }
                val iconInk = if (isSelected) accentInk else tokens.onSurfaceVariant
                val labelInk = if (isSelected) tokens.onSurface else tokens.onSurfaceVariant
                if (iconName != null) {
                    ViewVectorIcons.draw(
                        canvas, iconName, cx, pillCy, 22f * hostDensity, iconInk, isSelected,
                        iconPaint, labelPaint, iconPath,
                    )
                }
                labelPaint.color = labelInk
                labelPaint.textSize = 11f * hostDensity
                labelPaint.textAlign = Paint.Align.CENTER
                val fm = labelPaint.fontMetrics
                val labelY = pillTop + pillH + 13f * hostDensity - (fm.ascent + fm.descent) * 0.5f
                canvas.drawText(ellipsizePaintText(labels[i], labelPaint, railW - 8f * hostDensity), cx, labelY, labelPaint)
                if (badge != null) {
                    drawBadge(canvas, badge, cx + 16f * hostDensity, pillTop + 6f * hostDensity, theme)
                }
            }
        }
    }

    protected fun drawBadge(canvas: Canvas, badge: String, cx: Float, cy: Float, theme: ViewTheme) {
        badgeBgPaint.color = theme.resolve(ColorRole.Critical, ColorPart.Fill)
        if (badge == "•" || badge == ".") {
            canvas.drawCircle(cx, cy, 4f * hostDensity, badgeBgPaint)
            return
        }
        badgeTextPaint.color = theme.resolve(ColorRole.Critical, ColorPart.Ink)
        badgeTextPaint.textSize = 10f * hostDensity
        val tw = badgeTextPaint.measureText(badge)
        val bh = 16f * hostDensity
        val bw = max(bh, tw + 8f * hostDensity)
        rectF.set(cx - bw * 0.5f, cy - bh * 0.5f, cx + bw * 0.5f, cy + bh * 0.5f)
        canvas.drawRoundRect(rectF, bh * 0.5f, bh * 0.5f, badgeBgPaint)
        val fm = badgeTextPaint.fontMetrics
        canvas.drawText(badge, cx, cy - (fm.ascent + fm.descent) * 0.5f, badgeTextPaint)
    }
}

internal val M3_NAV_RAIL_COLLAPSED_METRICS = ControlMetrics(
    inset = Edges(96f, 0f, 0f, 0f),
    minWidth = 96f,
    minHeight = 0f,
)

/**
 * Material 3 Expressive `WideNavigationRail` (`NavigationRailCollapsedTokens`,
 * `NavigationRailExpandedTokens`, `NavigationRail*ItemTokens`, `NavigationRailColorTokens`):
 * - Collapsed: 96dp `surface` rail, 44dp top space; items stack a 56×32dp `secondaryContainer`
 *   indicator around a 24dp icon, 4dp of space and a Label Medium label, 4dp apart.
 * - Expanded: 220dp rail; each item is a 56dp full-width indicator with 16dp side space, a 24dp
 *   icon, 8dp of space and a Label Large label.
 * - No divider: the rail sits on the same surface as the content.
 */
class Material3NavRailView(context: Context) : PerigeeNavRailView(context) {
    override val collapsedWidthDp: Float = 96f
    override val expandedWidthDp: Float = 220f
    override val topOffsetDp: Float = 44f
    override fun itemRowHeightDp(expanded: Boolean): Float = 56f

    override fun drawRail(canvas: Canvas, railW: Float, h: Float) {
        val theme = themeScope ?: ViewTheme.root { ViewPalette.Material3Light }
        val tokens = Material3ColorTokens.resolve(theme)
        railPaint.color = tokens.surface
        canvas.drawRect(0f, 0f, railW, h, railPaint)
        val rowH = itemRowHeightPx()
        val topStart = topOffsetPx()
        val d = hostDensity
        for (i in labels.indices) {
            val isSelected = i == selectedIndex
            val rowTop = topStart + i * rowH
            val iconName = icons.getOrNull(i)?.takeIf { it.isNotEmpty() }
            val badge = badges.getOrNull(i)?.takeIf { it.isNotEmpty() }
            if (props.expanded) {
                val pillLeft = 12f * d
                val pillRight = railW - 12f * d
                val pillTop = rowTop
                val pillBottom = rowTop + 56f * d
                val pillCy = (pillTop + pillBottom) * 0.5f
                if (isSelected) {
                    pillPaint.color = tokens.secondaryContainer
                    rectF.set(pillLeft, pillTop, pillRight, pillBottom)
                    canvas.drawRoundRect(rectF, 28f * d, 28f * d, pillPaint)
                }
                val ink = if (isSelected) tokens.onSecondaryContainer else tokens.onSurfaceVariant
                var textX = pillLeft + 16f * d
                if (iconName != null) {
                    ViewVectorIcons.draw(
                        canvas, iconName, textX + 12f * d, pillCy, 24f * d, ink, isSelected,
                        iconPaint, labelPaint, iconPath,
                    )
                    textX += 24f * d + 8f * d
                }
                labelPaint.color = ink
                labelPaint.textSize = 14f * d
                labelPaint.letterSpacing = 0.1f / 14f
                labelPaint.textAlign = Paint.Align.LEFT
                val fm = labelPaint.fontMetrics
                val badgeSpace = if (badge != null) 34f * d else 0f
                val maxW = (pillRight - textX - 16f * d - badgeSpace).coerceAtLeast(0f)
                canvas.drawText(ellipsizePaintText(labels[i], labelPaint, maxW), textX, pillCy - (fm.ascent + fm.descent) * 0.5f, labelPaint)
                if (badge != null) drawBadge(canvas, badge, pillRight - 24f * d, pillCy, theme)
            } else {
                val cx = railW * 0.5f
                val pillW = 56f * d
                val pillH = 32f * d
                val pillTop = rowTop
                val pillCy = pillTop + pillH * 0.5f
                if (isSelected) {
                    pillPaint.color = tokens.secondaryContainer
                    rectF.set(cx - pillW * 0.5f, pillTop, cx + pillW * 0.5f, pillTop + pillH)
                    canvas.drawRoundRect(rectF, pillH * 0.5f, pillH * 0.5f, pillPaint)
                }
                val iconInk = if (isSelected) tokens.onSecondaryContainer else tokens.onSurfaceVariant
                val labelInk = if (isSelected) tokens.secondary else tokens.onSurfaceVariant
                if (iconName != null) {
                    ViewVectorIcons.draw(
                        canvas, iconName, cx, pillCy, 24f * d, iconInk, isSelected,
                        iconPaint, labelPaint, iconPath,
                    )
                }
                labelPaint.color = labelInk
                labelPaint.textSize = 12f * d
                labelPaint.letterSpacing = 0.5f / 12f
                labelPaint.textAlign = Paint.Align.CENTER
                val fm = labelPaint.fontMetrics
                val labelY = pillTop + pillH + 4f * d + 8f * d - (fm.ascent + fm.descent) * 0.5f
                canvas.drawText(ellipsizePaintText(labels[i], labelPaint, railW - 16f * d), cx, labelY, labelPaint)
                if (badge != null) drawBadge(canvas, badge, cx + 12f * d, pillTop + 4f * d, theme)
            }
        }
        labelPaint.letterSpacing = 0f
    }
}

internal class ViewNavRailBinding(
    override val id: String = ViewBuiltinsPlugin.NAV_RAIL,
    override val design: String = ViewBuiltinsPlugin.DESIGN,
    private val createFactory: (Context) -> PerigeeNavRailView = { PerigeeNavRailView(it) },
    collapsed: ControlMetrics = VIEW_NAV_RAIL_COLLAPSED_METRICS,
) : ViewComponentBinding<NavRailProps> {
    override val codec = NavRailCodec
    override val behaviors = listOf("nav_rail", "navigation")
    override val metrics = mapOf(
        "nav_rail.bar" to collapsed,
        "nav_rail.bar.expanded" to VIEW_NAV_RAIL_EXPANDED_METRICS,
    )
    override fun createView(context: Context): View = createFactory(context)
    override fun updateView(view: View, node: ViewNodeScope<NavRailProps>) {
        (view as PerigeeNavRailView).bindRail(node)
    }
    override fun updatePalette(view: View, node: ViewNodeScope<NavRailProps>) {
        (view as PerigeeNavRailView).refreshSharedPalette()
    }
}
