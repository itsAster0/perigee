package dev.perigee.view

import android.content.Context
import android.content.res.ColorStateList
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.PorterDuff
import android.graphics.RectF
import android.graphics.drawable.BitmapDrawable
import android.graphics.drawable.Drawable
import android.text.Editable
import android.text.InputType
import android.text.TextWatcher
import android.view.KeyEvent
import android.view.View
import android.view.inputmethod.BaseInputConnection
import android.view.inputmethod.EditorInfo
import android.widget.EditText
import android.widget.ImageView
import android.widget.SeekBar
import dev.perigee.api.ColorPart
import dev.perigee.api.ColorRole
import dev.perigee.api.ControlMetrics
import dev.perigee.api.Edges
import dev.perigee.api.ImageSources
import dev.perigee.api.PxRect
import java.io.File
import dev.perigee.builtins.generated.ImageCodec
import dev.perigee.builtins.generated.ImageFit
import dev.perigee.builtins.generated.ImageProps
import dev.perigee.builtins.generated.ListAxis
import dev.perigee.builtins.generated.ListCodec
import dev.perigee.builtins.generated.ListProps
import dev.perigee.builtins.generated.ScrollAxis
import dev.perigee.builtins.generated.SliderCodec
import dev.perigee.builtins.generated.SliderProps
import dev.perigee.builtins.generated.SwitchCodec
import dev.perigee.builtins.generated.SwitchProps
import dev.perigee.builtins.generated.TextInputCodec
import dev.perigee.builtins.generated.TextInputProps
import kotlin.math.abs
import kotlin.math.floor
import kotlin.math.roundToInt

private val VIEW_SWITCH_METRICS = ControlMetrics(Edges(0f, 0f, 0f, 0f), 52f, 32f)
private val VIEW_SLIDER_METRICS = ControlMetrics(Edges(0f, 0f, 0f, 0f), 120f, 48f)
private val VIEW_IMAGE_METRICS = ControlMetrics(Edges(0f, 0f, 0f, 0f), 48f, 48f)

// --- Image ---

internal fun imageScaleTypeFor(fit: ImageFit): ImageView.ScaleType = when (fit) {
    ImageFit.Contain -> ImageView.ScaleType.FIT_CENTER
    ImageFit.Cover -> ImageView.ScaleType.CENTER_CROP
    ImageFit.Fill -> ImageView.ScaleType.FIT_XY
    ImageFit.None -> ImageView.ScaleType.CENTER
}

private fun imageSandboxRoots(context: Context): List<File> = listOfNotNull(
    runCatching { context.filesDir }.getOrNull(),
    runCatching { context.cacheDir }.getOrNull(),
    runCatching { context.noBackupFilesDir }.getOrNull(),
    runCatching { context.codeCacheDir }.getOrNull(),
)

private fun decodeBoundedBitmap(bytes: ByteArray): Bitmap? {
    val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
    BitmapFactory.decodeByteArray(bytes, 0, bytes.size, bounds)
    if (!ImageSources.validDimensions(bounds.outWidth, bounds.outHeight)) return null
    return BitmapFactory.decodeByteArray(bytes, 0, bytes.size)
}

@Suppress("DiscouragedApi")
private fun loadLocalDrawable(context: Context, source: String): Drawable? {
    val cacheKey = "src:$source"
    PerigeeImageSources.peekCachedBitmap(cacheKey)?.let {
        return BitmapDrawable(context.resources, it)
    }
    return when (val resolved = ImageSources.resolve(source, imageSandboxRoots(context))) {
        null -> null
        is ImageSources.Resolved.Bytes -> {
            val bitmap = runCatching { decodeBoundedBitmap(resolved.data) }.getOrNull() ?: return null
            PerigeeImageSources.putCachedBitmap(cacheKey, bitmap)
            BitmapDrawable(context.resources, bitmap)
        }
        is ImageSources.Resolved.Resource -> {
            val resId = runCatching {
                context.resources.getIdentifier(resolved.name, "drawable", context.packageName)
            }.getOrDefault(0)
            if (resId == 0) null else runCatching { context.getDrawable(resId) }.getOrNull()
        }
    }
}

private fun isHeavyImageSource(source: String): Boolean {
    val trimmed = source.trim()
    return trimmed.startsWith("data:", ignoreCase = true) || trimmed.startsWith("file:", ignoreCase = true)
}

class PerigeeImageView(context: Context) : ImageView(context) {
    private var props: ImageProps = ImageCodec.initial
    private var themeScope: ViewTheme = ViewTheme.root { ViewPalette.Light }
    private var loadedSource: String? = null
    private var loadedFile: String? = null
    private var hasDrawable: Boolean = false
    private var decodeInFlight: Boolean = false
    private var decodeGeneration: Long = 0L
    private var remote: WebImages<Bitmap>.Request? = null
    private var placeholderSource: String? = null
    private var placeholder: Drawable? = null
    private val placeholderPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }

    init {
        // Parents here don't clip their children, so a `cover` image would spill over its neighbours.
        cropToPadding = true
    }

    fun cancelPendingDecode() {
        decodeGeneration += 1L
        decodeInFlight = false
        remote?.cancel()
        remote = null
    }

    internal fun resetImageForRecycle() {
        cancelPendingDecode()
        loadedSource = null
        loadedFile = null
        hasDrawable = false
        placeholderSource = null
        placeholder = null
        setImageDrawable(null)
    }

    private fun applyDecodedDrawable(drawable: Drawable?) {
        decodeInFlight = false
        hasDrawable = drawable != null
        setImageDrawable(drawable ?: placeholder)
        applyTint()
        invalidate()
    }

    fun bindImage(node: ViewNodeScope<ImageProps>) {
        props = node.props
        themeScope = node.theme
        scaleType = imageScaleTypeFor(props.fit)
        bindPlaceholder(props.placeholder)
        val file = PerigeeImageSources.storedId(props.source, props.file)
        val web = file == null && isWebImageSource(props.source)
        val targetChanged = loadedSource != props.source || loadedFile != file
        // A stored file may be written after its ID is first shown, and a server may be back, so a
        // miss is tried again.
        if (targetChanged || ((file != null || web) && !hasDrawable && !decodeInFlight)) {
            loadedSource = props.source
            loadedFile = file
            cancelPendingDecode()
            val gen = decodeGeneration
            if (targetChanged) {
                hasDrawable = false
                setImageDrawable(placeholder)
            }
            if (file != null) {
                decodeInFlight = true
                PerigeeImageSources.decodeAsync(file, context.resources) { drawable ->
                    if (gen == decodeGeneration) applyDecodedDrawable(drawable)
                }
            } else if (web) {
                decodeInFlight = true
                remote = webImages.request(props.source.trim()) { bitmap ->
                    // A failed check keeps the image that is on screen.
                    if (gen == decodeGeneration && (bitmap != null || !hasDrawable)) {
                        applyDecodedDrawable(bitmap?.let { BitmapDrawable(context.resources, it) })
                    }
                }
            } else {
                loadLocal(props.source) { if (gen == decodeGeneration) applyDecodedDrawable(it) }
            }
        }
        applyTint()
        val targetAlpha = node.shared.opacity.toFloat().coerceIn(0f, 1f)
        if (alpha != targetAlpha) alpha = targetAlpha
        val a11y = resolveAccessibilityMetadata(
            shared = node.shared,
            defaultLabel = props.alt,
            defaultRoleClassName = "android.widget.ImageView",
            density = node.density,
        )
        applyViewAccessibility(this, a11y)
        invalidate()
    }

    private fun bindPlaceholder(source: String?) {
        if (source == placeholderSource) return
        placeholderSource = source
        placeholder = null
        if (!hasDrawable) setImageDrawable(null)
        if (source.isNullOrBlank()) return
        loadLocal(source) { drawable ->
            if (source != placeholderSource) return@loadLocal
            placeholder = drawable
            if (!hasDrawable) setImageDrawable(drawable)
        }
    }

    /** Decodes off the main thread unless the image is cached or a resource. */
    private fun loadLocal(source: String, onResult: (Drawable?) -> Unit) {
        if (!isHeavyImageSource(source) || PerigeeImageSources.peekCachedBitmap("src:$source") != null) {
            onResult(loadLocalDrawable(context, source))
            return
        }
        val appContext = context.applicationContext ?: context
        PerigeeImageSources.submitOffThread(work = { loadLocalDrawable(appContext, source) }, onResult = onResult)
    }

    fun refreshPalette(theme: ViewTheme) {
        themeScope = theme
        applyTint()
        invalidate()
    }

    private fun applyTint() {
        val tint = props.tint
        if (tint != null) {
            imageTintList = ColorStateList.valueOf(themeScope.resolve(tint))
            imageTintMode = PorterDuff.Mode.SRC_IN
        } else {
            imageTintList = null
        }
    }

    override fun onDraw(canvas: Canvas) {
        if (drawable == null) {
            val base = props.tint?.let(themeScope::resolve) ?: themeScope.palette.tonal
            placeholderPaint.color = argbWithAlpha(base, 0.25f)
            canvas.drawRect(0f, 0f, width.toFloat(), height.toFloat(), placeholderPaint)
        }
        super.onDraw(canvas)
    }
}

internal object ViewImageBinding : ViewComponentBinding<ImageProps> {
    override val codec = ImageCodec
    override val id = ViewBuiltinsPlugin.IMAGE
    override val design = ViewBuiltinsPlugin.DESIGN
    override val behaviors = listOf("accessible_name")
    override val metrics = mapOf("image" to VIEW_IMAGE_METRICS)

    override fun createView(context: Context): View = PerigeeImageView(context)

    override fun updateView(view: View, node: ViewNodeScope<ImageProps>) {
        (view as PerigeeImageView).bindImage(node)
    }

    override fun updatePalette(view: View, node: ViewNodeScope<ImageProps>) {
        (view as PerigeeImageView).refreshPalette(node.theme)
    }

    override fun destroyView(view: View, node: ViewNodeScope<ImageProps>) {
        (view as PerigeeImageView).cancelPendingDecode()
    }

    override fun recycleView(view: View): Boolean {
        val img = view as? PerigeeImageView ?: return false
        img.resetImageForRecycle()
        return true
    }
}

// --- Switch ---

/** Pure Android Canvas-drawn toggle switch with zero Material theme drift and paint-only palette updates. */
class PerigeeSwitchView(context: Context) : View(context) {
    private var props: SwitchProps = SwitchCodec.initial
    private var themeScope: ViewTheme = ViewTheme.root { ViewPalette.Light }
    private var hostDensity: Float = 1f
    private var toggleCallback: (() -> Unit)? = null

    private val trackPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    private val borderPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.STROKE }
    private val thumbPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    private val trackRect = RectF()

    init {
        isClickable = true
        isFocusable = true
    }

    fun bindSwitch(node: ViewNodeScope<SwitchProps>) {
        props = node.props
        themeScope = node.theme
        hostDensity = node.density
        toggleCallback = { node.emit(SwitchCodec.onChange(!props.checked)) }
        isEnabled = !props.disabled
        bindClickAction(!props.disabled) {
            if (!props.disabled) toggleCallback?.invoke()
        }
        val targetAlpha = node.shared.opacity.toFloat().coerceIn(0f, 1f)
        if (alpha != targetAlpha) alpha = targetAlpha
        val a11y = resolveAccessibilityMetadata(
            shared = node.shared,
            defaultLabel = props.label,
            defaultRoleClassName = "android.widget.Switch",
            interactive = true,
            enabled = !props.disabled,
            checkedOverride = props.checked,
            checkable = true,
            density = node.density,
        )
        applyViewAccessibility(this, a11y)
        invalidate()
    }

    fun refreshPalette(theme: ViewTheme) {
        themeScope = theme
        invalidate()
    }

    override fun onDraw(canvas: Canvas) {
        val w = width.toFloat()
        val h = height.toFloat()
        if (w <= 0f || h <= 0f) return

        val fade = if (props.disabled) 0.38f else 1f
        val accent = themeScope.resolve(ColorRole.Accent, ColorPart.Fill)
        val accentInk = themeScope.resolve(ColorRole.Accent, ColorPart.Ink)
        val surface = themeScope.resolve(ColorRole.Surface, ColorPart.Fill)
        val outline = themeScope.palette.outline

        val trackW = (52f * hostDensity).coerceAtMost(w)
        val trackH = (32f * hostDensity).coerceAtMost(h)
        val left = (w - trackW) / 2f
        val top = (h - trackH) / 2f
        val radius = trackH / 2f

        trackRect.set(left, top, left + trackW, top + trackH)
        trackPaint.color = argbWithAlpha(if (props.checked) accent else surface, fade)
        canvas.drawRoundRect(trackRect, radius, radius, trackPaint)

        if (!props.checked) {
            borderPaint.color = argbWithAlpha(outline, fade)
            borderPaint.strokeWidth = 2f * hostDensity
            val inset = borderPaint.strokeWidth / 2f
            trackRect.set(left + inset, top + inset, left + trackW - inset, top + trackH - inset)
            canvas.drawRoundRect(trackRect, (radius - inset).coerceAtLeast(0f), (radius - inset).coerceAtLeast(0f), borderPaint)
        }

        val thumbRadius = if (props.checked) trackH * 0.375f else trackH * 0.25f
        val thumbCx = if (props.checked) left + trackW - radius else left + radius
        val thumbCy = top + radius
        thumbPaint.color = argbWithAlpha(if (props.checked) accentInk else outline, fade)
        canvas.drawCircle(thumbCx, thumbCy, thumbRadius, thumbPaint)
    }
}

internal object ViewSwitchBinding : ViewComponentBinding<SwitchProps> {
    override val codec = SwitchCodec
    override val id = ViewBuiltinsPlugin.SWITCH
    override val design = ViewBuiltinsPlugin.DESIGN
    override val behaviors = listOf("accessible_name", "checked", "disabled", "focus", "keyboard", "toggle")
    override val metrics = mapOf("switch" to VIEW_SWITCH_METRICS)

    override fun createView(context: Context): View = PerigeeSwitchView(context)

    override fun updateView(view: View, node: ViewNodeScope<SwitchProps>) {
        (view as PerigeeSwitchView).bindSwitch(node)
    }

    override fun updatePalette(view: View, node: ViewNodeScope<SwitchProps>) {
        (view as PerigeeSwitchView).refreshPalette(node.theme)
    }
}

// --- Slider ---

internal fun viewSliderRange(min: Double, max: Double): Pair<Double, Double> {
    val start = if (min.isFinite()) min else 0.0
    val rawEnd = if (max.isFinite()) max else start + 1.0
    val end = if (rawEnd > start) rawEnd else start + 1e-4
    return start to end
}

internal fun viewSliderIntervals(min: Double, max: Double, step: Double?): Int {
    if (step == null || !step.isFinite() || step <= 0.0 || !min.isFinite() || !max.isFinite() || max <= min) {
        return 1000
    }
    return floor((max - min) / step).toInt().coerceAtLeast(1)
}

internal fun sliderValueToProgress(value: Double, min: Double, max: Double, intervals: Int): Int {
    val (lo, hi) = viewSliderRange(min, max)
    val clamped = value.coerceIn(lo, hi)
    val fraction = ((clamped - lo) / (hi - lo)).coerceIn(0.0, 1.0)
    return (fraction * intervals).roundToInt().coerceIn(0, intervals)
}

internal fun sliderProgressToValue(progress: Int, min: Double, max: Double, intervals: Int): Double {
    val (lo, hi) = viewSliderRange(min, max)
    val fraction = (progress.coerceIn(0, intervals)).toDouble() / intervals.coerceAtLeast(1).toDouble()
    return lo + fraction * (hi - lo)
}

/** Native Android [SeekBar] bound to `@perigee/slider` emitting `onChange` and `onCommit`. */
class PerigeeSliderView(context: Context) : SeekBar(context) {
    private var props: SliderProps = SliderCodec.initial
    private var themeScope: ViewTheme = ViewTheme.root { ViewPalette.Light }
    private var intervals: Int = 1000
    private var syncing: Boolean = false
    private var dragging: Boolean = false
    private var onChangeCallback: ((Double) -> Unit)? = null
    private var onCommitCallback: ((Double) -> Unit)? = null

    init {
        setOnSeekBarChangeListener(object : OnSeekBarChangeListener {
            override fun onProgressChanged(seekBar: SeekBar?, progress: Int, fromUser: Boolean) {
                if (syncing || !fromUser || props.disabled) return
                val value = sliderProgressToValue(progress, props.min, props.max, intervals)
                onChangeCallback?.invoke(value)
            }

            override fun onStartTrackingTouch(seekBar: SeekBar?) {
                dragging = true
            }

            override fun onStopTrackingTouch(seekBar: SeekBar?) {
                dragging = false
                if (!props.disabled) {
                    val value = sliderProgressToValue(progress, props.min, props.max, intervals)
                    onCommitCallback?.invoke(value)
                }
            }
        })
    }

    fun bindSlider(node: ViewNodeScope<SliderProps>) {
        props = node.props
        themeScope = node.theme
        onChangeCallback = { v -> node.emit(SliderCodec.onChange(v)) }
        onCommitCallback = { v -> node.emit(SliderCodec.onCommit(v)) }
        isEnabled = !props.disabled

        val nextIntervals = viewSliderIntervals(props.min, props.max, props.step)
        if (!dragging) {
            syncing = true
            try {
                if (intervals != nextIntervals) {
                    intervals = nextIntervals
                    max = nextIntervals
                }
                val targetProgress = sliderValueToProgress(props.value, props.min, props.max, intervals)
                if (progress != targetProgress) {
                    progress = targetProgress
                }
            } finally {
                syncing = false
            }
        }
        applyPaletteColors()
        val a11y = resolveAccessibilityMetadata(
            shared = node.shared,
            defaultRoleClassName = "android.widget.SeekBar",
            interactive = true,
            enabled = !props.disabled,
            density = node.density,
        )
        applyViewAccessibility(this, a11y)
    }

    fun refreshPalette(theme: ViewTheme) {
        themeScope = theme
        applyPaletteColors()
        invalidate()
    }

    private fun applyPaletteColors() {
        val accent = themeScope.resolve(ColorRole.Accent, ColorPart.Fill)
        progressDrawable?.setTint(accent)
        thumb?.setTint(accent)
    }
}

internal object ViewSliderBinding : ViewComponentBinding<SliderProps> {
    override val codec = SliderCodec
    override val id = ViewBuiltinsPlugin.SLIDER
    override val design = ViewBuiltinsPlugin.DESIGN
    override val behaviors = listOf("accessible_name", "adjustable", "disabled", "focus", "keyboard")
    override val metrics = mapOf("slider" to VIEW_SLIDER_METRICS)

    override fun createView(context: Context): View = PerigeeSliderView(context)

    override fun updateView(view: View, node: ViewNodeScope<SliderProps>) {
        (view as PerigeeSliderView).bindSlider(node)
    }

    override fun updatePalette(view: View, node: ViewNodeScope<SliderProps>) {
        (view as PerigeeSliderView).refreshPalette(node.theme)
    }
}

// --- TextInput ---

/** One validated edit event emitted by [ViewTextInputEditorState]. */
data class ViewEditEmission(
    val text: String,
    val seq: Int,
    val selectionStart: Int,
    val selectionEnd: Int,
)

/**
 * Pure Kotlin editor state machine for `@perigee/text-input`.
 * Owns composition state, `editSeq` monotonicity guard, deferred programmatic replacement while
 * IME composing spans are active, and UTF-16 surrogate-pair boundary clamping.
 */
class ViewTextInputEditorState(initialText: String = "", initialSeq: Int = 0) {
    var text: String = initialText
        private set

    var selectionStart: Int = initialText.length
        private set

    var selectionEnd: Int = initialText.length
        private set

    var isComposing: Boolean = false
        private set

    var localSeq: Int = initialSeq
        private set

    var lastAppliedSeq: Int = initialSeq
        private set

    var deferredReplacement: Pair<String, Int>? = null
        private set

    private var lastProgrammaticValue: String = initialText
    private val pendingUserEdits = ArrayDeque<String>()

    fun onUserEdit(
        nextText: String,
        rawSelStart: Int,
        rawSelEnd: Int,
        composing: Boolean,
    ): ViewEditEmission? {
        val clampedStart = clampUtf16Boundary(nextText, rawSelStart)
        val clampedEnd = clampUtf16Boundary(nextText, rawSelEnd)
        val lo = minOf(clampedStart, clampedEnd)
        val hi = maxOf(clampedStart, clampedEnd)
        val textChanged = nextText != text
        val selectionChanged = lo != selectionStart || hi != selectionEnd
        val compositionEnded = isComposing && !composing

        text = nextText
        selectionStart = lo
        selectionEnd = hi
        isComposing = composing

        var emission: ViewEditEmission? = null
        if (textChanged || selectionChanged) {
            localSeq += 1
            if (textChanged) {
                pendingUserEdits.addLast(nextText)
                while (pendingUserEdits.size > 64) {
                    pendingUserEdits.removeFirst()
                }
            }
            emission = ViewEditEmission(text = nextText, seq = localSeq, selectionStart = lo, selectionEnd = hi)
        }

        if (compositionEnded) {
            val pending = deferredReplacement
            deferredReplacement = null
            if (pending != null) {
                val (pendingText, pendingSeq) = pending
                if (pendingSeq == 0 || (pendingSeq >= localSeq && pendingSeq >= lastAppliedSeq)) {
                    if (pendingText == text) {
                        lastAppliedSeq = maxOf(lastAppliedSeq, pendingSeq)
                        localSeq = maxOf(localSeq, pendingSeq)
                        lastProgrammaticValue = pendingText
                        pendingUserEdits.clear()
                    } else {
                        applyImmediate(pendingText, pendingSeq)
                    }
                }
            }
        }
        return emission
    }

    fun applyProgrammatic(nextText: String, editSeq: Int): Boolean {
        // Untracked controlled inputs (`edit_seq == 0` when the pack only binds `value = v`):
        // ignore stale echoes of the user's own earlier keystrokes while still honoring genuine
        // external replacements (e.g. a Clear button setting `value = ""`).
        if (editSeq == 0 && lastAppliedSeq == 0 && localSeq > 0) {
            if (nextText == text) {
                lastProgrammaticValue = nextText
                pendingUserEdits.clear()
                return false
            }
            val echoIndex = pendingUserEdits.indexOf(nextText)
            if (echoIndex >= 0) {
                repeat(echoIndex + 1) { pendingUserEdits.removeFirst() }
                lastProgrammaticValue = nextText
                return false
            }
            if (nextText == lastProgrammaticValue) {
                return false
            }
            if (isComposing) {
                deferredReplacement = nextText to 0
                lastProgrammaticValue = nextText
                return false
            }
            lastProgrammaticValue = nextText
            pendingUserEdits.clear()
            applyImmediate(nextText, 0)
            return true
        }
        if (editSeq < localSeq || editSeq < lastAppliedSeq) {
            return false
        }
        // Acknowledgement of the text already displayed: advance lastAppliedSeq and drop any
        // older deferred replacement, but never ask the view to call setText() with equal text
        // (which breaks Android IME composition and drops/duplicates typed characters).
        if (nextText == text) {
            lastAppliedSeq = maxOf(lastAppliedSeq, editSeq)
            localSeq = maxOf(localSeq, editSeq)
            lastProgrammaticValue = nextText
            pendingUserEdits.clear()
            val existing = deferredReplacement
            if (existing != null && editSeq >= existing.second) {
                deferredReplacement = null
            }
            return false
        }
        if (isComposing) {
            val existing = deferredReplacement
            if (existing == null || editSeq >= existing.second) {
                deferredReplacement = nextText to editSeq
            }
            return false
        }
        lastProgrammaticValue = nextText
        pendingUserEdits.clear()
        applyImmediate(nextText, editSeq)
        return true
    }

    fun reset(initialText: String = "", initialSeq: Int = 0) {
        text = initialText
        selectionStart = initialText.length
        selectionEnd = initialText.length
        isComposing = false
        localSeq = initialSeq
        lastAppliedSeq = initialSeq
        deferredReplacement = null
        lastProgrammaticValue = initialText
        pendingUserEdits.clear()
    }

    private fun applyImmediate(nextText: String, editSeq: Int) {
        val wasAtEnd = selectionStart == selectionEnd && selectionEnd == text.length
        text = nextText
        if (wasAtEnd) {
            selectionStart = nextText.length
            selectionEnd = nextText.length
        } else {
            selectionStart = clampUtf16Boundary(nextText, selectionStart)
            selectionEnd = clampUtf16Boundary(nextText, selectionEnd)
        }
        isComposing = false
        lastAppliedSeq = maxOf(lastAppliedSeq, editSeq)
        localSeq = maxOf(localSeq, editSeq)
        deferredReplacement = null
    }

    companion object {
        /** Clamps [rawIndex] to a valid UTF-16 boundary in [text], never splitting a surrogate pair. */
        fun clampUtf16Boundary(text: String, rawIndex: Int): Int {
            val index = rawIndex.coerceIn(0, text.length)
            return if (
                index in 1 until text.length &&
                Character.isLowSurrogate(text[index]) &&
                Character.isHighSurrogate(text[index - 1])
            ) {
                index - 1
            } else {
                index
            }
        }
    }
}

/** Deduplicates island `reportSize` emissions per `(measureRev, widthPx, heightPx)`. */
internal class ViewTextInputSizeReporter {
    var lastReportedRev: Long? = null
        private set
    var lastReportedWidth: Int = -1
        private set
    var lastReportedHeight: Int = -1
        private set

    fun report(node: ViewNodeScope<TextInputProps>, widthPx: Int, heightPx: Int): Boolean {
        val rev = node.measureRev ?: return false
        if (widthPx <= 0 || heightPx <= 0) return false
        if (lastReportedRev == rev && lastReportedWidth == widthPx && lastReportedHeight == heightPx) {
            return false
        }
        lastReportedRev = rev
        lastReportedWidth = widthPx
        lastReportedHeight = heightPx
        node.reportSize(widthPx, heightPx)
        return true
    }

    fun reset() {
        lastReportedRev = null
        lastReportedWidth = -1
        lastReportedHeight = -1
    }
}

/**
 * Platform-independent input-config and `syncing` guard shared by [PerigeeTextInputView] and JVM tests.
 * Keeps `TextView.setInputType()` / `setSingleLine()` internal text and selection resets from firing
 * spurious [ViewTextInputEditorState.onUserEdit] emissions and jumping the cursor to index 0.
 */
internal class ViewTextInputController(
    val editorState: ViewTextInputEditorState = ViewTextInputEditorState(),
) {
    var syncing: Boolean = false
        private set
    var hasAppliedInputConfig: Boolean = false
        private set
    private var lastAppliedInputType: Int? = null

    fun <T> withSyncing(block: () -> T): T {
        val wasSyncing = syncing
        syncing = true
        return try {
            block()
        } finally {
            syncing = wasSyncing
        }
    }

    fun onAfterTextChanged(
        text: String,
        rawSelStart: Int,
        rawSelEnd: Int,
        composing: Boolean,
    ): ViewEditEmission? {
        if (syncing) return null
        return editorState.onUserEdit(
            nextText = text,
            rawSelStart = rawSelStart.coerceAtLeast(0),
            rawSelEnd = rawSelEnd.coerceAtLeast(0),
            composing = composing,
        )
    }

    fun applyInputConfigIfNeeded(
        prev: TextInputProps,
        next: TextInputProps,
        readSelection: () -> Pair<Int, Int>,
        readTextLength: () -> Int,
        applySingleLine: (Boolean) -> Unit,
        applyInputType: (Int) -> Unit,
        applySelection: (Int, Int) -> Unit,
    ): Boolean {
        val hadApplied = hasAppliedInputConfig
        val multilineChanged = !hadApplied || prev.multiline != next.multiline
        val nextInputType = resolveTextInputType(next)
        val inputTypeChanged = !hadApplied || lastAppliedInputType != nextInputType
        val inputChanged = multilineChanged ||
            inputTypeChanged ||
            prev.secure != next.secure ||
            prev.contentType != next.contentType ||
            prev.keyboardType != next.keyboardType ||
            prev.capitalization != next.capitalization ||
            prev.autocorrect != next.autocorrect ||
            prev.imeAction != next.imeAction
        if (!inputChanged) return false

        hasAppliedInputConfig = true
        if (multilineChanged || inputTypeChanged) {
            val (savedSelStart, savedSelEnd) = readSelection()
            withSyncing {
                if (multilineChanged) {
                    applySingleLine(!next.multiline)
                }
                if (inputTypeChanged) {
                    lastAppliedInputType = nextInputType
                    applyInputType(nextInputType)
                }
                val len = readTextLength()
                if (savedSelStart >= 0 && savedSelEnd >= 0) {
                    val restoredStart = savedSelStart.coerceIn(0, len)
                    val restoredEnd = savedSelEnd.coerceIn(0, len)
                    val (curStart, curEnd) = readSelection()
                    if (curStart != restoredStart || curEnd != restoredEnd) {
                        applySelection(restoredStart, restoredEnd)
                    }
                }
            }
        }
        return true
    }
}

/** Native Android [EditText] with composing-span IME guard, `editSeq` guard, and island `reportSize`. */
open class PerigeeTextInputView(context: Context) : EditText(context) {
    internal val controller: ViewTextInputController = ViewTextInputController()
    val editorState: ViewTextInputEditorState
        get() = controller.editorState
    private val sizeReporter = ViewTextInputSizeReporter()
    private var boundNode: ViewNodeScope<TextInputProps>? = null
    protected var props: TextInputProps = TextInputCodec.initial
    protected var themeScope: ViewTheme = ViewTheme.root { ViewPalette.Light }
    protected var hostDensity: Float = 1f
    private var lastLineCount: Int = 1

    init {
        isSingleLine = true
        addTextChangedListener(object : TextWatcher {
            override fun beforeTextChanged(s: CharSequence?, start: Int, count: Int, after: Int) = Unit
            override fun onTextChanged(s: CharSequence?, start: Int, before: Int, count: Int) = Unit
            override fun afterTextChanged(editable: Editable?) {
                if (controller.syncing || editable == null) return
                val composingStart = BaseInputConnection.getComposingSpanStart(editable)
                val composingEnd = BaseInputConnection.getComposingSpanEnd(editable)
                val composing = composingStart >= 0 && composingEnd > composingStart
                val emission = controller.onAfterTextChanged(
                    text = editable.toString(),
                    rawSelStart = selectionStart,
                    rawSelEnd = selectionEnd,
                    composing = composing,
                )
                if (emission != null) {
                    boundNode?.emit(
                        TextInputCodec.onEdit(
                            text = emission.text,
                            seq = emission.seq,
                            selectionStart = emission.selectionStart,
                            selectionEnd = emission.selectionEnd,
                        ),
                    )
                }
                // Apply deferred programmatic text if composition just finished.
                if (!composing && editable.toString() != editorState.text) {
                    syncTextFromEditorState()
                }
                if (props.multiline && lineCount > 0 && lineCount != lastLineCount) {
                    lastLineCount = lineCount
                    requestLayout()
                }
            }
        })
        setOnEditorActionListener { _, actionId, event ->
            val submitted = actionId == EditorInfo.IME_ACTION_DONE ||
                actionId == EditorInfo.IME_ACTION_GO ||
                actionId == EditorInfo.IME_ACTION_NEXT ||
                actionId == EditorInfo.IME_ACTION_SEARCH ||
                actionId == EditorInfo.IME_ACTION_SEND ||
                (!props.multiline && event?.keyCode == KeyEvent.KEYCODE_ENTER && event.action == KeyEvent.ACTION_UP)
            if (submitted) {
                boundNode?.emit(TextInputCodec.onSubmit(editorState.text))
                true
            } else {
                false
            }
        }
    }

    open fun bindTextInput(node: ViewNodeScope<TextInputProps>) {
        boundNode = node
        val prev = props
        props = node.props
        themeScope = node.theme
        hostDensity = node.density

        val enabled = !props.disabled
        if (isEnabled != enabled) {
            isEnabled = enabled
        }
        if (hint?.toString() != props.placeholder) {
            hint = props.placeholder
        }
        val inputChanged = controller.applyInputConfigIfNeeded(
            prev = prev,
            next = props,
            readSelection = { selectionStart to selectionEnd },
            readTextLength = { text?.length ?: 0 },
            applySingleLine = { isSingleLine = it },
            applyInputType = { inputType = it },
            applySelection = { start, end -> setSelection(start, end) },
        )
        if (inputChanged) {
            imeOptions = when (props.imeAction) {
                dev.perigee.builtins.generated.TextInputImeAction.Done -> EditorInfo.IME_ACTION_DONE
                dev.perigee.builtins.generated.TextInputImeAction.Next -> EditorInfo.IME_ACTION_NEXT
                dev.perigee.builtins.generated.TextInputImeAction.Search -> EditorInfo.IME_ACTION_SEARCH
                dev.perigee.builtins.generated.TextInputImeAction.Send -> EditorInfo.IME_ACTION_SEND
                dev.perigee.builtins.generated.TextInputImeAction.Go -> EditorInfo.IME_ACTION_GO
                dev.perigee.builtins.generated.TextInputImeAction.Default ->
                    if (props.multiline) EditorInfo.IME_ACTION_NONE else EditorInfo.IME_ACTION_DONE
            }
            if (android.os.Build.VERSION.SDK_INT >= 26) {
                val hintStr = when (props.contentType) {
                    dev.perigee.builtins.generated.TextInputContentType.Username -> View.AUTOFILL_HINT_USERNAME
                    dev.perigee.builtins.generated.TextInputContentType.Password -> View.AUTOFILL_HINT_PASSWORD
                    dev.perigee.builtins.generated.TextInputContentType.NewPassword -> "newPassword"
                    dev.perigee.builtins.generated.TextInputContentType.OneTimeCode -> "smsOTPCode"
                    dev.perigee.builtins.generated.TextInputContentType.Email -> View.AUTOFILL_HINT_EMAIL_ADDRESS
                    dev.perigee.builtins.generated.TextInputContentType.None -> null
                }
                if (hintStr != null) {
                    setAutofillHints(hintStr)
                    importantForAutofill = View.IMPORTANT_FOR_AUTOFILL_YES
                } else {
                    importantForAutofill = View.IMPORTANT_FOR_AUTOFILL_AUTO
                }
            }
        }
        // Apply typeface / font features AFTER `inputType` because `TextView.setInputType()`
        // resets password fields to monospace/default typeface internally.
        val textEnv = node.textEnvironment
        val targetTypeface = resolvedLabelTypeface(textEnv, 400)
        if (inputChanged || typeface != targetTypeface) {
            typeface = targetTypeface
        }
        val targetFeatures = textEnv?.styles?.body?.fontFeatureSettings
            ?: textEnv?.styles?.label?.fontFeatureSettings
        if (inputChanged || fontFeatureSettings != targetFeatures) {
            fontFeatureSettings = targetFeatures
        }
        val fontScale = (textEnv?.fontScale ?: 1f).coerceAtLeast(0.5f)
        val bodySp = textEnv?.styles?.body?.fontSizeSp ?: 16f
        val targetTextSizePx = bodySp * fontScale * hostDensity
        if (abs(textSize - targetTextSizePx) > 0.25f) {
            setTextSize(android.util.TypedValue.COMPLEX_UNIT_PX, targetTextSizePx)
        }
        if (editorState.applyProgrammatic(props.value, props.editSeq)) {
            syncTextFromEditorState()
        }
        applyPaletteColors()
        val a11y = resolveAccessibilityMetadata(
            shared = node.shared,
            defaultLabel = props.label.ifEmpty { props.placeholder },
            defaultRoleClassName = "android.widget.EditText",
            interactive = true,
            enabled = !props.disabled,
            density = node.density,
        )
        applyViewAccessibility(this, a11y)
    }

    open fun refreshPalette(theme: ViewTheme) {
        themeScope = theme
        applyPaletteColors()
        invalidate()
    }

    fun resetEditor(node: ViewNodeScope<TextInputProps>) {
        editorState.reset(node.props.value, node.props.editSeq)
        sizeReporter.reset()
        syncTextFromEditorState()
    }

    private fun syncTextFromEditorState() {
        controller.withSyncing {
            if (text?.toString() != editorState.text) {
                setText(editorState.text)
            }
            setSelection(
                editorState.selectionStart.coerceIn(0, editorState.text.length),
                editorState.selectionEnd.coerceIn(0, editorState.text.length),
            )
        }
    }

    protected open fun applyPaletteColors() {
        val ink = themeScope.resolve(ColorRole.Surface, ColorPart.Ink)
        setTextColor(ink)
        setHintTextColor(argbWithAlpha(ink, 0.6f))
    }

    override fun onMeasure(widthMeasureSpec: Int, heightMeasureSpec: Int) {
        val unconstrainedHeight = MeasureSpec.makeMeasureSpec(0, MeasureSpec.UNSPECIFIED)
        super.onMeasure(widthMeasureSpec, unconstrainedHeight)
        val naturalW = measuredWidth
        val naturalH = measuredHeight
        boundNode?.let { node -> sizeReporter.report(node, naturalW, naturalH) }
        val finalW = resolveSize(naturalW, widthMeasureSpec)
        val finalH = resolveSize(naturalH, heightMeasureSpec)
        setMeasuredDimension(finalW, finalH)
    }
}

internal fun resolveTextInputType(props: TextInputProps): Int {
    // Visual masking is controlled strictly by `props.secure` (decoupled from autofill
    // `content_type` so password fields can toggle visibility cleanly).
    val secure = props.secure
    val isPasswordContent =
        props.contentType == dev.perigee.builtins.generated.TextInputContentType.Password ||
        props.contentType == dev.perigee.builtins.generated.TextInputContentType.NewPassword

    fun textFlags(noSuggestions: Boolean): Int {
        var flags = 0
        if (props.multiline) flags = flags or InputType.TYPE_TEXT_FLAG_MULTI_LINE
        if (noSuggestions || !props.autocorrect) flags = flags or InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS
        flags = flags or when (props.capitalization) {
            dev.perigee.builtins.generated.TextInputCapitalization.Characters -> InputType.TYPE_TEXT_FLAG_CAP_CHARACTERS
            dev.perigee.builtins.generated.TextInputCapitalization.Words -> InputType.TYPE_TEXT_FLAG_CAP_WORDS
            dev.perigee.builtins.generated.TextInputCapitalization.Sentences -> InputType.TYPE_TEXT_FLAG_CAP_SENTENCES
            dev.perigee.builtins.generated.TextInputCapitalization.None -> 0
        }
        return flags
    }

    val passwordVariation = when {
        secure -> InputType.TYPE_TEXT_VARIATION_PASSWORD
        isPasswordContent -> InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD
        else -> 0
    }

    return when (props.keyboardType) {
        dev.perigee.builtins.generated.TextInputKeyboardType.Number ->
            InputType.TYPE_CLASS_NUMBER or if (secure) InputType.TYPE_NUMBER_VARIATION_PASSWORD else 0
        dev.perigee.builtins.generated.TextInputKeyboardType.Decimal ->
            InputType.TYPE_CLASS_NUMBER or InputType.TYPE_NUMBER_FLAG_DECIMAL
        dev.perigee.builtins.generated.TextInputKeyboardType.Phone ->
            InputType.TYPE_CLASS_PHONE
        dev.perigee.builtins.generated.TextInputKeyboardType.Email ->
            InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_EMAIL_ADDRESS
        dev.perigee.builtins.generated.TextInputKeyboardType.Url ->
            InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_URI
        dev.perigee.builtins.generated.TextInputKeyboardType.Ascii ->
            InputType.TYPE_CLASS_TEXT or passwordVariation or textFlags(noSuggestions = true)
        dev.perigee.builtins.generated.TextInputKeyboardType.Text ->
            InputType.TYPE_CLASS_TEXT or passwordVariation or textFlags(noSuggestions = isPasswordContent)
        dev.perigee.builtins.generated.TextInputKeyboardType.Default -> when {
            secure -> InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_PASSWORD
            isPasswordContent -> InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD
            props.contentType == dev.perigee.builtins.generated.TextInputContentType.Email ->
                InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_EMAIL_ADDRESS
            // One-time codes may be alphanumeric / printable ASCII; keep text keyboard with
            // suggestions off (matching iOS `.default`) while preserving SMS OTP autofill hint.
            props.contentType == dev.perigee.builtins.generated.TextInputContentType.OneTimeCode ->
                InputType.TYPE_CLASS_TEXT or textFlags(noSuggestions = true)
            else -> InputType.TYPE_CLASS_TEXT or textFlags(noSuggestions = false)
        }
    }
}

internal object ViewTextInputBinding : ViewComponentBinding<TextInputProps> {
    override val codec = TextInputCodec
    override val id = ViewBuiltinsPlugin.TEXT_INPUT
    override val design = ViewBuiltinsPlugin.DESIGN
    override val behaviors = listOf("accessible_name", "disabled", "editable", "focus", "ime", "keyboard")

    override fun createView(context: Context): View = PerigeeTextInputView(context)

    override fun updateView(view: View, node: ViewNodeScope<TextInputProps>) {
        (view as PerigeeTextInputView).bindTextInput(node)
    }

    override fun updatePalette(view: View, node: ViewNodeScope<TextInputProps>) {
        (view as PerigeeTextInputView).refreshPalette(node.theme)
    }
}

// --- List ---

/** Pure virtualized window geometry in physical pixels. */
internal data class ViewListWindow(val extentPx: Int?, val originPx: Int, val topPx: Int) {
    fun position(localPx: Int): Int = originPx + localPx

    companion object {
        const val MAX_EXTENT: Int = (1 shl 24) - 1

        fun from(props: ListProps, density: Float): ViewListWindow {
            fun px(value: Double) = (value * density).roundToInt().coerceIn(0, MAX_EXTENT)
            return ViewListWindow(
                extentPx = props.contentExtent?.let(::px),
                originPx = px(props.windowOffset),
                topPx = px(props.viewportTop),
            )
        }
    }
}

internal data class ViewViewportSample(val topPx: Int, val heightPx: Int, val velocity: Double)

internal class ViewViewportThrottle(private val minDeltaPx: Int = 8) {
    private var lastTopPx: Int? = null
    private var lastHeightPx: Int? = null
    private var lastTimeMs: Long? = null

    fun sampleOffset(topPx: Int, viewportHeightPx: Int, nowMs: Long, moving: Boolean): ViewViewportSample? {
        val heightPx = viewportHeightPx.coerceAtLeast(0)
        val prevTop = lastTopPx
        val prevHeight = lastHeightPx
        val prevTime = lastTimeMs
        if (prevTop != null && prevHeight == heightPx) {
            if (topPx == prevTop || (moving && abs(topPx - prevTop) < minDeltaPx)) return null
        }
        val velocity = if (prevTop != null && prevTime != null && nowMs > prevTime) {
            (topPx - prevTop).toDouble() * 1000.0 / (nowMs - prevTime).toDouble()
        } else {
            0.0
        }
        lastTopPx = topPx
        lastHeightPx = heightPx
        lastTimeMs = nowMs
        return ViewViewportSample(topPx, heightPx, velocity)
    }

    fun reset() {
        lastTopPx = null
        lastHeightPx = null
        lastTimeMs = null
    }
}

/** Content canvas for [PerigeeListView] that offsets windowed children by [windowOriginPx]. */
internal class PerigeeListContentGroup(context: Context) : PerigeeCanvasGroup(context) {
    var horizontal: Boolean = false
    var windowOriginPx: Int = 0

    override fun layoutManagedChildren(parentWidth: Int) {
        val horiz = horizontal
        val origin = windowOriginPx
        val rtl = rtlMirror
        for (i in 0 until childCount) {
            val child = getChildAt(i)
            val lp = child.layoutParams as? LayoutParams ?: continue
            val r = lp.rect
            val cw = r.width.coerceAtLeast(0)
            val ch = r.height.coerceAtLeast(0)
            val adjX = if (horiz) r.x + origin else r.x
            val adjY = if (horiz) r.y else r.y + origin
            val left = if (rtl) parentWidth - adjX - cw else adjX
            val top = adjY
            placeChild(child, lp, left, top, cw, ch)
        }
    }
}

/** Virtualized scrollable list emitting throttled `onViewport` events. */
class PerigeeListView(context: Context) : PerigeeScrollView(context, PerigeeListContentGroup(context)) {
    private val listContent: PerigeeListContentGroup get() = contentGroup as PerigeeListContentGroup
    private var boundNode: ViewNodeScope<ListProps>? = null
    private var props: ListProps = ListCodec.initial
    private var appliedScrollRevision: Int = -1
    private val throttle = ViewViewportThrottle()

    fun bindList(node: ViewNodeScope<ListProps>) {
        boundNode = node
        props = node.props
        val horizontal = props.axis == ListAxis.Horizontal
        scrollAxis = if (horizontal) ScrollAxis.Horizontal else ScrollAxis.Vertical
        val window = ViewListWindow.from(props, node.density)
        val fallbackExtent = if (horizontal) node.contentSize?.width else node.contentSize?.height
        val extent = window.extentPx ?: (fallbackExtent ?: 0).coerceIn(0, ViewListWindow.MAX_EXTENT)
        val nextW = if (horizontal) extent else node.rect.width
        val nextH = if (horizontal) node.rect.height else extent

        val changed = nextW != contentWidthPx ||
            nextH != contentHeightPx ||
            listContent.horizontal != horizontal ||
            listContent.windowOriginPx != window.originPx

        contentWidthPx = nextW.coerceAtLeast(0)
        contentHeightPx = nextH.coerceAtLeast(0)
        listContent.horizontal = horizontal
        listContent.windowOriginPx = window.originPx

        applyContainerShared(node.shared, node.theme, node.density)
        stickyIndices = parseStickyIndices(props.stickyIndices)
        configureRefresh(
            refreshing = props.refreshing,
            onRefresh = if (node.emitter.handles(ListCodec.ON_REFRESH)) {
                { node.emit(ListCodec.onRefresh()) }
            } else {
                null
            },
        )
        if (changed) {
            requestLayout()
            listContent.requestLayout()
        }
        if (window.extentPx != null && appliedScrollRevision != props.scrollRevision) {
            appliedScrollRevision = props.scrollRevision
            if (horizontal) scrollTo(window.topPx.coerceIn(0, maxScrollX()), 0)
            else scrollTo(0, window.topPx.coerceIn(0, maxScrollY()))
        }
        requestScroll(props.scrollSeq, props.scrollCommand)
    }

    override fun onScrollPositionChanged(moving: Boolean) {
        super.onScrollPositionChanged(moving)
        val node = boundNode ?: return
        val horizontal = props.axis == ListAxis.Horizontal
        val top = if (horizontal) scrollX else scrollY
        val viewport = if (horizontal) width else height
        val cross = if (horizontal) height else width
        if (node.emitter.handles(ListCodec.ON_SCROLL) && viewport > 0) {
            val scale = node.density.coerceAtLeast(0.01f).toDouble()
            val contentExtentPx = if (horizontal) contentWidthPx else contentHeightPx
            node.emit(
                ListCodec.onScroll(
                    offset = top / scale,
                    viewportHeight = viewport / scale,
                    contentHeight = contentExtentPx / scale,
                ),
            )
        }
        if (!node.emitter.handles(ListCodec.ON_VIEWPORT)) return
        if (viewport <= 0 || cross <= 0) return
        val sample = throttle.sampleOffset(top, viewport, System.nanoTime() / 1_000_000L, moving) ?: return
        node.emit(
            ListCodec.onViewport(
                topPx = sample.topPx,
                heightPx = sample.heightPx,
                velocity = sample.velocity,
                density = node.density.toDouble(),
                overscan = props.overscan,
                scrollRevision = props.scrollRevision,
                crossPx = cross,
            ),
        )
    }
}

internal object ViewListBinding : ViewComponentBinding<ListProps> {
    override val codec = ListCodec
    override val id = ViewBuiltinsPlugin.LIST
    override val design = ViewBuiltinsPlugin.DESIGN
    override val behaviors = listOf("scroll", "virtualized")

    override fun createView(context: Context): View = PerigeeListView(context)

    override fun updateView(view: View, node: ViewNodeScope<ListProps>) {
        (view as PerigeeListView).bindList(node)
    }

    override fun updatePalette(view: View, node: ViewNodeScope<ListProps>) {
        (view as PerigeeListView).refreshPalette(node.theme)
    }

    override fun childContainer(view: View): PerigeeCanvasGroup = (view as PerigeeListView).contentGroup
}
