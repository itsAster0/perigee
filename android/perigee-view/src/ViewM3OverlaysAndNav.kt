package dev.perigee.view

import android.animation.ObjectAnimator
import android.app.DatePickerDialog
import android.app.TimePickerDialog
import android.content.Context
import android.content.res.ColorStateList
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.Path
import android.graphics.Rect
import android.graphics.RectF
import android.graphics.drawable.ColorDrawable
import android.graphics.drawable.GradientDrawable
import android.graphics.drawable.RippleDrawable
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.text.Editable
import android.text.TextPaint
import android.text.TextUtils
import android.text.TextWatcher
import android.util.TypedValue
import android.view.Gravity
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.VelocityTracker
import android.view.View
import android.view.ViewConfiguration
import android.view.ViewGroup
import android.view.WindowInsets
import android.view.accessibility.AccessibilityEvent
import android.view.accessibility.AccessibilityNodeInfo
import android.view.animation.LinearInterpolator
import android.view.animation.PathInterpolator
import android.view.inputmethod.EditorInfo
import android.widget.EditText
import android.widget.FrameLayout
import android.widget.LinearLayout
import android.widget.PopupWindow
import android.widget.ScrollView
import dev.perigee.api.ColorPart
import dev.perigee.api.ColorRole
import dev.perigee.api.ControlMetrics
import dev.perigee.api.Edges
import dev.perigee.api.SharedProps
import dev.perigee.api.TypeRole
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
import kotlin.math.ceil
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

internal const val M3_MENU_MIN_WIDTH_DP: Float = 112f
internal const val M3_MENU_MAX_WIDTH_DP: Float = 280f
internal const val M3_MENU_ITEM_HEIGHT_DP: Float = 48f
internal const val M3_MENU_VERTICAL_PADDING_DP: Float = 8f
internal const val M3_MENU_HORIZONTAL_PADDING_DP: Float = 12f
internal const val M3_MENU_ICON_SIZE_DP: Float = 24f
internal const val M3_MENU_ICON_GAP_DP: Float = 12f
internal const val M3_MENU_DIVIDER_MARGIN_DP: Float = 8f
internal const val M3_MENU_DIVIDER_HEIGHT_DP: Float = 1f
internal const val M3_MENU_GROUP_GAP_DP: Float = M3_MENU_DIVIDER_MARGIN_DP * 2f + M3_MENU_DIVIDER_HEIGHT_DP
internal const val M3_MENU_WINDOW_MARGIN_DP: Float = 8f
internal const val M3_MENU_ELEVATION_DP: Float = 3f
internal const val M3_MENU_SHADOW_PAD_DP: Float = 12f
internal const val M3_MENU_CORNER_DP: Float = Material3ShapeScale.EXTRA_SMALL_DP

/** Colors of one menu: container, label and icon inks, selected row, and destructive ink. */
data class ViewMenuColors(
    val container: Int,
    val ink: Int,
    val iconInk: Int,
    val selectedFill: Int,
    val selectedInk: Int,
    val destructiveInk: Int,
)

internal fun resolveDropdownMenuColors(vibrant: Boolean, theme: ViewTheme): ViewMenuColors {
    val tokens = Material3ColorTokens.resolve(theme)
    val errorColor = theme.resolve(ColorRole.Critical, ColorPart.Fill)
    return if (vibrant) {
        ViewMenuColors(
            container = tokens.tertiaryContainer,
            ink = tokens.onTertiaryContainer,
            iconInk = tokens.onTertiaryContainer,
            selectedFill = tokens.tertiary,
            selectedInk = tokens.onTertiary,
            destructiveInk = errorColor,
        )
    } else {
        ViewMenuColors(
            container = tokens.surfaceContainer,
            ink = tokens.onSurface,
            iconInk = tokens.onSurfaceVariant,
            selectedFill = tokens.secondaryContainer,
            selectedInk = tokens.onSecondaryContainer,
            destructiveInk = errorColor,
        )
    }
}

internal fun parseMenuDestructiveSet(raw: String): Set<String> = parseDelimitedList(raw).toSet()

internal data class DropdownMenuPlacement(
    val x: Float,
    val y: Float,
    val width: Float,
    val height: Float,
    val opensAbove: Boolean,
    val scrolls: Boolean,
    val pivotXFraction: Float,
    val pivotYFraction: Float,
)

internal fun computeDropdownMenuContentSizeDp(
    entries: List<String>,
    icons: List<String>,
    groups: List<List<Int>>,
    measureLabelDp: (String) -> Float,
): Pair<Float, Float> {
    var maxRowWidth = M3_MENU_MIN_WIDTH_DP
    var totalHeight = M3_MENU_VERTICAL_PADDING_DP * 2f
    groups.forEachIndexed { g, rows ->
        if (g > 0) totalHeight += M3_MENU_GROUP_GAP_DP
        for (index in rows) {
            val label = entries[index]
            val hasIcon = !icons.getOrNull(index).isNullOrEmpty()
            val iconBlock = if (hasIcon) M3_MENU_ICON_SIZE_DP + M3_MENU_ICON_GAP_DP else 0f
            val rowWidth = M3_MENU_HORIZONTAL_PADDING_DP * 2f + iconBlock + ceil(measureLabelDp(label).coerceAtLeast(0f))
            if (rowWidth > maxRowWidth) maxRowWidth = rowWidth
            totalHeight += M3_MENU_ITEM_HEIGHT_DP
        }
    }
    return maxRowWidth.coerceIn(M3_MENU_MIN_WIDTH_DP, M3_MENU_MAX_WIDTH_DP) to totalHeight
}

internal fun computeDropdownMenuPlacement(
    anchorLeft: Float,
    anchorTop: Float,
    anchorRight: Float,
    anchorBottom: Float,
    windowLeft: Float,
    windowTop: Float,
    windowRight: Float,
    windowBottom: Float,
    contentWidth: Float,
    contentHeight: Float,
    margin: Float,
    rtl: Boolean,
): DropdownMenuPlacement {
    val maxWindowW = (windowRight - windowLeft - 2f * margin).coerceAtLeast(1f)
    val menuW = contentWidth.coerceAtMost(maxWindowW).coerceAtLeast(1f)
    val minX = windowLeft + margin
    val maxX = (windowRight - margin - menuW).coerceAtLeast(minX)
    val preferredX = if (rtl) anchorRight - menuW else anchorLeft
    val x = preferredX.coerceIn(minX, maxX)

    val minY = windowTop + margin
    val maxBottom = windowBottom - margin
    val maxWindowH = (maxBottom - minY).coerceAtLeast(1f)
    val spaceBelow = (maxBottom - anchorBottom).coerceAtLeast(0f)
    val spaceAbove = (anchorTop - minY).coerceAtLeast(0f)

    val opensAbove: Boolean
    val menuH: Float
    val rawY: Float
    when {
        contentHeight <= spaceBelow -> {
            opensAbove = false
            menuH = contentHeight.coerceAtMost(maxWindowH)
            rawY = anchorBottom
        }
        contentHeight <= spaceAbove -> {
            opensAbove = true
            menuH = contentHeight.coerceAtMost(maxWindowH)
            rawY = anchorTop - menuH
        }
        spaceBelow >= spaceAbove && spaceBelow > 0f -> {
            opensAbove = false
            menuH = spaceBelow.coerceAtMost(contentHeight).coerceAtMost(maxWindowH)
            rawY = anchorBottom
        }
        spaceAbove > 0f -> {
            opensAbove = true
            menuH = spaceAbove.coerceAtMost(contentHeight).coerceAtMost(maxWindowH)
            rawY = anchorTop - menuH
        }
        else -> {
            opensAbove = false
            menuH = contentHeight.coerceAtMost(maxWindowH)
            rawY = minY
        }
    }
    val maxY = (maxBottom - menuH).coerceAtLeast(minY)
    val y = rawY.coerceIn(minY, maxY)
    val scrolls = contentHeight > menuH + 0.5f

    val menuRight = x + menuW
    val menuBottom = y + menuH
    val pivotX = when {
        x >= anchorRight -> 0f
        menuRight <= anchorLeft -> 1f
        menuW <= 0f -> if (rtl) 1f else 0f
        else -> (((max(anchorLeft, x) + min(anchorRight, menuRight)) * 0.5f - x) / menuW).coerceIn(0f, 1f)
    }
    val pivotY = when {
        y >= anchorBottom -> 0f
        menuBottom <= anchorTop -> 1f
        menuH <= 0f -> 0f
        else -> (((max(anchorTop, y) + min(anchorBottom, menuBottom)) * 0.5f - y) / menuH).coerceIn(0f, 1f)
    }
    return DropdownMenuPlacement(
        x = x,
        y = y,
        width = menuW,
        height = menuH,
        opensAbove = opensAbove,
        scrolls = scrolls,
        pivotXFraction = pivotX,
        pivotYFraction = pivotY,
    )
}

/**
 * Retained View for `@perigee/menu` rendering a Material 3 dropdown menu in a window-layer
 * [PopupWindow] anchored to its enclosing view (never clipped by ancestors and never participating
 * in parent layout). An item that is only `-` starts a new group separated by a divider.
 */
open class PerigeeMenuView(context: Context) : View(context) {
    protected var props: MenuProps = MenuCodec.initial
    protected var themeScope: ViewTheme = ViewTheme.root { ViewPalette.Light }
    protected var sharedProps: SharedProps = SharedProps()
    protected var textEnv: ViewTextEnvironment? = null
    protected var hostDensity: Float = 1f
    protected var rtlMirror: Boolean = false
    private var boundNode: ViewNodeScope<MenuProps>? = null
    private var entries: List<String> = emptyList()
    private var icons: List<String> = emptyList()
    private var destructiveSet: Set<String> = emptySet()

    /** Indices into the entries for each group, in order. Separators are not in any group. */
    protected var groups: List<List<Int>> = emptyList()

    private var popup: PopupWindow? = null
    private var popupCard: FrameLayout? = null
    private var popupScroll: ScrollView? = null
    private var popupList: LinearLayout? = null
    private var dismissingProgrammatically: Boolean = false
    private var pendingPopupSync: Boolean = false
    private val measurePaint = TextPaint(Paint.ANTI_ALIAS_FLAG)
    private val anchorLayoutListener = OnLayoutChangeListener { _, l, t, r, b, ol, ot, or, ob ->
        if ((l != ol || t != ot || r != or || b != ob) && props.open && groups.isNotEmpty()) {
            schedulePopupSync(animateOpen = false)
        }
    }
    private var observedAnchor: View? = null

    init {
        setWillNotDraw(true)
        isClickable = false
        isFocusable = false
        importantForAccessibility = IMPORTANT_FOR_ACCESSIBILITY_NO
        visibility = INVISIBLE
    }

    protected open val cardCornerDp: Float
        get() = if (sharedProps.radius > 0.0) sharedProps.radius.toFloat() else M3_MENU_CORNER_DP

    protected open fun resolveMenuColors(theme: ViewTheme): ViewMenuColors =
        resolveDropdownMenuColors(props.vibrant, theme)

    open fun bind(node: ViewNodeScope<MenuProps>) {
        val wasShown = props.open && groups.isNotEmpty()
        boundNode = node
        props = node.props
        themeScope = node.theme
        sharedProps = node.shared
        textEnv = node.textEnvironment
        hostDensity = node.density
        rtlMirror = node.rtl
        entries = parseDelimitedList(props.items)
        icons = parseDelimitedListPreserveEmpty(props.icons)
        destructiveSet = parseMenuDestructiveSet(props.destructive)
        groups = menuGroups(entries)
        val shouldShow = props.open && groups.isNotEmpty()
        if (!shouldShow) {
            detachAnchorObserver()
            dismissPopup()
        } else {
            attachAnchorObserver()
            syncPopup(animateOpen = !wasShown)
        }
    }

    fun refreshPalette(theme: ViewTheme) {
        themeScope = theme
        if (popup?.isShowing == true && props.open && groups.isNotEmpty()) {
            syncPopup(animateOpen = false)
        }
    }

    fun unbindBack() {
        detachAnchorObserver()
        dismissPopup()
    }

    override fun onAttachedToWindow() {
        super.onAttachedToWindow()
        if (props.open && groups.isNotEmpty()) {
            attachAnchorObserver()
            schedulePopupSync(animateOpen = true)
        }
    }

    override fun onDetachedFromWindow() {
        detachAnchorObserver()
        dismissPopup()
        super.onDetachedFromWindow()
    }

    private fun resolveAnchorView(): View = (parent as? View) ?: this

    private fun attachAnchorObserver() {
        val anchor = resolveAnchorView()
        if (observedAnchor === anchor) return
        detachAnchorObserver()
        observedAnchor = anchor
        anchor.addOnLayoutChangeListener(anchorLayoutListener)
    }

    private fun detachAnchorObserver() {
        observedAnchor?.removeOnLayoutChangeListener(anchorLayoutListener)
        observedAnchor = null
    }

    private fun schedulePopupSync(animateOpen: Boolean) {
        if (pendingPopupSync) return
        pendingPopupSync = true
        post {
            pendingPopupSync = false
            syncPopup(animateOpen = animateOpen)
        }
    }

    private fun dismissPopup() {
        val current = popup ?: return
        dismissingProgrammatically = true
        try {
            current.dismiss()
        } finally {
            dismissingProgrammatically = false
            popup = null
            popupCard = null
            popupScroll = null
            popupList = null
        }
    }

    private fun resolveLabelStyle(): Triple<Float, android.graphics.Typeface, Float> {
        val env = textEnv
        val sizePx = spToPx(14f, hostDensity, env?.fontScale ?: 1f, env?.displayMetrics)
        val typeface = resolvedLabelTypeface(env, 500)
        val letterSpacingEm = 0.1f / 14f
        return Triple(sizePx, typeface, letterSpacingEm)
    }

    private fun syncPopup(animateOpen: Boolean) {
        val shouldShow = props.open && groups.isNotEmpty() && isAttachedToWindow && windowToken != null
        if (!shouldShow) {
            dismissPopup()
            return
        }
        val anchor = resolveAnchorView()
        if (anchor.width <= 0 && anchor.height <= 0) {
            schedulePopupSync(animateOpen = animateOpen)
            return
        }

        val (fontSizePx, typeface, letterSpacingEm) = resolveLabelStyle()
        measurePaint.textSize = fontSizePx
        measurePaint.typeface = typeface
        measurePaint.letterSpacing = letterSpacingEm

        val density = hostDensity.coerceAtLeast(0.5f)
        val (contentWidthDp, contentHeightDp) = computeDropdownMenuContentSizeDp(
            entries = entries,
            icons = icons,
            groups = groups,
            measureLabelDp = { label -> measurePaint.measureText(label) / density },
        )
        val contentWidthPx = contentWidthDp * density
        val contentHeightPx = contentHeightDp * density

        val anchorLoc = IntArray(2)
        anchor.getLocationInWindow(anchorLoc)
        val anchorLeft = anchorLoc[0].toFloat()
        val anchorTop = anchorLoc[1].toFloat()
        val anchorRight = anchorLeft + anchor.width.toFloat()
        val anchorBottom = anchorTop + anchor.height.toFloat()

        val root = anchor.rootView
        val rootOnScreen = IntArray(2)
        root.getLocationOnScreen(rootOnScreen)
        val visibleScreen = Rect()
        root.getWindowVisibleDisplayFrame(visibleScreen)
        val rootW = root.width.toFloat().coerceAtLeast(1f)
        val rootH = root.height.toFloat().coerceAtLeast(1f)
        var winLeft = (visibleScreen.left - rootOnScreen[0]).toFloat().coerceIn(0f, rootW)
        var winTop = (visibleScreen.top - rootOnScreen[1]).toFloat().coerceIn(0f, rootH)
        var winRight = (visibleScreen.right - rootOnScreen[0]).toFloat().coerceIn(0f, rootW)
        var winBottom = (visibleScreen.bottom - rootOnScreen[1]).toFloat().coerceIn(0f, rootH)
        if (Build.VERSION.SDK_INT >= 30) {
            val sysInsets = root.rootWindowInsets?.getInsets(
                WindowInsets.Type.systemBars() or WindowInsets.Type.displayCutout() or WindowInsets.Type.ime(),
            )
            if (sysInsets != null) {
                winLeft = max(winLeft, sysInsets.left.toFloat())
                winTop = max(winTop, sysInsets.top.toFloat())
                winRight = min(winRight, rootW - sysInsets.right.toFloat())
                winBottom = min(winBottom, rootH - sysInsets.bottom.toFloat())
            }
        }
        if (winRight <= winLeft || winBottom <= winTop) {
            winLeft = 0f
            winTop = 0f
            winRight = rootW
            winBottom = rootH
        }

        val placement = computeDropdownMenuPlacement(
            anchorLeft = anchorLeft,
            anchorTop = anchorTop,
            anchorRight = anchorRight,
            anchorBottom = anchorBottom,
            windowLeft = winLeft,
            windowTop = winTop,
            windowRight = winRight,
            windowBottom = winBottom,
            contentWidth = contentWidthPx,
            contentHeight = contentHeightPx,
            margin = M3_MENU_WINDOW_MARGIN_DP * density,
            rtl = rtlMirror,
        )

        val colors = resolveMenuColors(themeScope)
        val tokens = Material3ColorTokens.resolve(themeScope)
        val shadowPadPx = (M3_MENU_SHADOW_PAD_DP * density).roundToInt()
        val menuWPx = placement.width.roundToInt().coerceAtLeast(1)
        val menuHPx = placement.height.roundToInt().coerceAtLeast(1)
        val popupWPx = menuWPx + shadowPadPx * 2
        val popupHPx = menuHPx + shadowPadPx * 2

        val existing = popup
        val card: FrameLayout
        val list: LinearLayout
        val wrapper: FrameLayout
        if (existing == null || popupCard == null || popupList == null) {
            val newCard = FrameLayout(context).apply {
                clipToOutline = true
                layoutDirection = if (rtlMirror) LAYOUT_DIRECTION_RTL else LAYOUT_DIRECTION_LTR
            }
            val newList = LinearLayout(context).apply {
                orientation = LinearLayout.VERTICAL
                layoutDirection = if (rtlMirror) LAYOUT_DIRECTION_RTL else LAYOUT_DIRECTION_LTR
            }
            val newScroll = ScrollView(context).apply {
                isVerticalScrollBarEnabled = true
                isFillViewport = false
                overScrollMode = OVER_SCROLL_IF_CONTENT_SCROLLS
                addView(
                    newList,
                    FrameLayout.LayoutParams(
                        ViewGroup.LayoutParams.MATCH_PARENT,
                        ViewGroup.LayoutParams.WRAP_CONTENT,
                    ),
                )
            }
            newCard.addView(
                newScroll,
                FrameLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT,
                    ViewGroup.LayoutParams.MATCH_PARENT,
                ),
            )
            wrapper = object : FrameLayout(context) {
                override fun onTouchEvent(event: MotionEvent): Boolean {
                    if (event.actionMasked == MotionEvent.ACTION_DOWN) {
                        val hit = event.x >= newCard.left && event.x <= newCard.right &&
                            event.y >= newCard.top && event.y <= newCard.bottom
                        if (!hit) {
                            popup?.dismiss()
                            return true
                        }
                    }
                    return super.onTouchEvent(event)
                }

                override fun dispatchKeyEvent(event: KeyEvent): Boolean {
                    if (event.action == KeyEvent.ACTION_UP &&
                        (event.keyCode == KeyEvent.KEYCODE_BACK || event.keyCode == KeyEvent.KEYCODE_ESCAPE)
                    ) {
                        popup?.dismiss()
                        return true
                    }
                    return super.dispatchKeyEvent(event)
                }
            }.apply {
                clipChildren = false
                clipToPadding = false
                setPadding(shadowPadPx, shadowPadPx, shadowPadPx, shadowPadPx)
                addView(newCard, FrameLayout.LayoutParams(menuWPx, menuHPx))
            }
            card = newCard
            list = newList
            popupCard = newCard
            popupScroll = newScroll
            popupList = newList
            val newPopup = PopupWindow(wrapper, popupWPx, popupHPx, true).apply {
                isTouchable = true
                isFocusable = true
                isOutsideTouchable = true
                isClippingEnabled = false
                setBackgroundDrawable(ColorDrawable(0))
                animationStyle = 0
                setOnDismissListener {
                    val wasProgrammatic = dismissingProgrammatically
                    popup = null
                    popupCard = null
                    popupScroll = null
                    popupList = null
                    if (!wasProgrammatic && props.open) {
                        boundNode?.emitter?.emit(MenuCodec.onDismiss())
                    }
                }
            }
            popup = newPopup
            populatePopupCard(card, list, colors, tokens, fontSizePx, typeface, letterSpacingEm, menuWPx, menuHPx)
            val popupX = (placement.x - shadowPadPx).roundToInt()
            val popupY = (placement.y - shadowPadPx).roundToInt()
            newPopup.showAtLocation(anchor, Gravity.NO_GRAVITY, popupX, popupY)
            if (animateOpen && canRunViewAnimators()) {
                card.pivotX = placement.pivotXFraction * menuWPx
                card.pivotY = placement.pivotYFraction * menuHPx
                card.scaleX = 0.8f
                card.scaleY = 0.8f
                card.alpha = 0f
                card.animate().cancel()
                card.animate()
                    .scaleX(1f)
                    .scaleY(1f)
                    .setDuration(120L)
                    .setInterpolator(PathInterpolator(0f, 0f, 0.2f, 1f))
                    .start()
                ObjectAnimator.ofFloat(card, ALPHA, 0f, 1f).apply {
                    duration = 30L
                    interpolator = LinearInterpolator()
                    start()
                }
            } else {
                card.scaleX = 1f
                card.scaleY = 1f
                card.alpha = 1f
            }
            focusInitialMenuItem(card, list)
        } else {
            card = popupCard!!
            list = popupList!!
            card.layoutDirection = if (rtlMirror) LAYOUT_DIRECTION_RTL else LAYOUT_DIRECTION_LTR
            list.layoutDirection = if (rtlMirror) LAYOUT_DIRECTION_RTL else LAYOUT_DIRECTION_LTR
            populatePopupCard(card, list, colors, tokens, fontSizePx, typeface, letterSpacingEm, menuWPx, menuHPx)
            val popupX = (placement.x - shadowPadPx).roundToInt()
            val popupY = (placement.y - shadowPadPx).roundToInt()
            existing.update(popupX, popupY, popupWPx, popupHPx)
        }
    }

    private fun populatePopupCard(
        card: FrameLayout,
        list: LinearLayout,
        colors: ViewMenuColors,
        tokens: Material3ColorTokens,
        fontSizePx: Float,
        typeface: android.graphics.Typeface,
        letterSpacingEm: Float,
        menuWPx: Int,
        menuHPx: Int,
    ) {
        val density = hostDensity.coerceAtLeast(0.5f)
        val cornerPx = cardCornerDp * density
        card.background = GradientDrawable().apply {
            shape = GradientDrawable.RECTANGLE
            cornerRadius = cornerPx
            setColor(colors.container)
        }
        card.elevation = M3_MENU_ELEVATION_DP * density
        card.layoutParams = FrameLayout.LayoutParams(menuWPx, menuHPx)

        val itemCount = groups.sumOf { it.size }
        card.accessibilityDelegate = object : AccessibilityDelegate() {
            override fun onInitializeAccessibilityNodeInfo(host: View, info: AccessibilityNodeInfo) {
                super.onInitializeAccessibilityNodeInfo(host, info)
                info.className = "android.widget.PopupMenu"
                if (info.contentDescription.isNullOrEmpty()) {
                    info.contentDescription = sharedProps.label ?: "Menu"
                }
                @Suppress("DEPRECATION")
                info.collectionInfo = AccessibilityNodeInfo.CollectionInfo.obtain(itemCount, 1, false)
            }
        }

        val vPadPx = (M3_MENU_VERTICAL_PADDING_DP * density).roundToInt()
        list.setPadding(0, vPadPx, 0, vPadPx)
        list.removeAllViews()

        val rowHeightPx = (M3_MENU_ITEM_HEIGHT_DP * density).roundToInt()
        val dividerHeightPx = (M3_MENU_DIVIDER_HEIGHT_DP * density).roundToInt().coerceAtLeast(1)
        val dividerMarginPx = (M3_MENU_DIVIDER_MARGIN_DP * density).roundToInt()
        val hasSelection = props.selected.isNotEmpty()
        var flatRowPosition = 0

        groups.forEachIndexed { g, rows ->
            if (g > 0) {
                val divider = View(context).apply {
                    setBackgroundColor(tokens.outlineVariant)
                    importantForAccessibility = IMPORTANT_FOR_ACCESSIBILITY_NO
                }
                val lp = LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, dividerHeightPx).apply {
                    topMargin = dividerMarginPx
                    bottomMargin = dividerMarginPx
                }
                list.addView(divider, lp)
            }
            for (entryIndex in rows) {
                val label = entries[entryIndex]
                val iconName = icons.getOrNull(entryIndex)?.takeIf { it.isNotEmpty() }
                val isSelected = hasSelection && label == props.selected
                val isDestructive = label in destructiveSet
                val textColor = when {
                    isDestructive -> colors.destructiveInk
                    isSelected -> colors.selectedInk
                    else -> colors.ink
                }
                val iconColor = when {
                    isDestructive -> colors.destructiveInk
                    isSelected -> colors.selectedInk
                    else -> colors.iconInk
                }
                val rippleColor = argbWithAlpha(
                    if (isDestructive) colors.destructiveInk else colors.ink,
                    0.12f,
                )
                val rowPos = flatRowPosition++
                val rowView = MenuDropdownItemView(
                    context = context,
                    label = label,
                    iconName = iconName,
                    isItemSelected = isSelected,
                    textColor = textColor,
                    iconColor = iconColor,
                    fontSizePx = fontSizePx,
                    typeface = typeface,
                    letterSpacingEm = letterSpacingEm,
                    density = density,
                    rtl = rtlMirror,
                ).apply {
                    isClickable = true
                    isFocusable = true
                    layoutDirection = if (rtlMirror) LAYOUT_DIRECTION_RTL else LAYOUT_DIRECTION_LTR
                    val baseBg = if (isSelected) ColorDrawable(colors.selectedFill) else null
                    background = RippleDrawable(
                        ColorStateList.valueOf(rippleColor),
                        baseBg,
                        ColorDrawable(0xFFFFFFFF.toInt()),
                    )
                    accessibilityDelegate = object : AccessibilityDelegate() {
                        override fun onInitializeAccessibilityNodeInfo(host: View, info: AccessibilityNodeInfo) {
                            super.onInitializeAccessibilityNodeInfo(host, info)
                            info.className = "android.widget.Button"
                            info.text = label
                            info.isClickable = true
                            info.isSelected = isSelected
                            if (hasSelection) {
                                info.isCheckable = true
                                @Suppress("DEPRECATION")
                                info.isChecked = isSelected
                            }
                            @Suppress("DEPRECATION")
                            info.collectionItemInfo = AccessibilityNodeInfo.CollectionItemInfo.obtain(
                                rowPos,
                                1,
                                0,
                                1,
                                false,
                                isSelected,
                            )
                        }
                    }
                    setOnClickListener {
                        boundNode?.emitter?.emit(MenuCodec.onSelect(label, entryIndex))
                    }
                }
                list.addView(rowView, LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, rowHeightPx))
            }
        }
    }

    private fun focusInitialMenuItem(card: FrameLayout, list: LinearLayout) {
        var firstItem: View? = null
        var selectedItem: View? = null
        for (i in 0 until list.childCount) {
            val child = list.getChildAt(i) as? MenuDropdownItemView ?: continue
            if (firstItem == null) firstItem = child
            if (child.isItemSelected) {
                selectedItem = child
                break
            }
        }
        val target = selectedItem ?: firstItem ?: return
        target.post {
            target.requestFocus()
            card.sendAccessibilityEvent(AccessibilityEvent.TYPE_WINDOW_STATE_CHANGED)
        }
    }

    private class MenuDropdownItemView(
        context: Context,
        private val label: String,
        private val iconName: String?,
        val isItemSelected: Boolean,
        private val textColor: Int,
        private val iconColor: Int,
        fontSizePx: Float,
        typeface: android.graphics.Typeface,
        letterSpacingEm: Float,
        private val density: Float,
        private val rtl: Boolean,
    ) : View(context) {
        private val textPaint = TextPaint(Paint.ANTI_ALIAS_FLAG).apply {
            textSize = fontSizePx
            this.typeface = typeface
            letterSpacing = letterSpacingEm
            color = textColor
            textAlign = if (rtl) Paint.Align.RIGHT else Paint.Align.LEFT
        }
        private val iconPaint = Paint(Paint.ANTI_ALIAS_FLAG)
        private val iconPath = Path()

        override fun onDraw(canvas: Canvas) {
            val w = width.toFloat()
            val h = height.toFloat()
            if (w <= 0f || h <= 0f) return
            val hPad = M3_MENU_HORIZONTAL_PADDING_DP * density
            val iconSize = M3_MENU_ICON_SIZE_DP * density
            val iconGap = M3_MENU_ICON_GAP_DP * density
            val cy = h * 0.5f

            val textStartOffset = if (iconName != null) {
                val iconCx = if (rtl) w - hPad - iconSize * 0.5f else hPad + iconSize * 0.5f
                ViewVectorIcons.draw(
                    canvas = canvas,
                    name = iconName,
                    cx = iconCx,
                    cy = cy,
                    sizePx = iconSize,
                    color = iconColor,
                    filled = isItemSelected,
                    paint = iconPaint,
                    textPaint = textPaint,
                    path = iconPath,
                )
                hPad + iconSize + iconGap
            } else {
                hPad
            }

            textPaint.color = textColor
            textPaint.textAlign = if (rtl) Paint.Align.RIGHT else Paint.Align.LEFT
            val maxW = (w - textStartOffset - hPad).coerceAtLeast(0f)
            val drawn = ellipsizePaintText(label, textPaint, maxW)
            val fm = textPaint.fontMetrics
            val baseline = cy - (fm.ascent + fm.descent) * 0.5f
            val textX = if (rtl) w - textStartOffset else textStartOffset
            canvas.drawText(drawn, textX, baseline, textPaint)
        }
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
 * Material 3 dropdown menu (`MenuTokens`): `surfaceContainer` (or vibrant `tertiaryContainer`),
 * elevation level 2 (3dp), `extraSmall` (4dp) corner, anchored in a window-layer [PopupWindow].
 */
class Material3MenuView(context: Context) : PerigeeMenuView(context)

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
