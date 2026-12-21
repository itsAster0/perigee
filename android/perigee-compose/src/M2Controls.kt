package dev.perigee.builtins

import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.drawable.BitmapDrawable
import android.os.Handler
import android.os.Looper
import java.io.File
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.LocalMinimumInteractiveComponentSize
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.ProgressIndicatorDefaults
import androidx.compose.material3.Slider
import androidx.compose.material3.SliderDefaults
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.graphics.ColorFilter
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.layout.Measurable
import androidx.compose.ui.layout.MeasureResult
import androidx.compose.ui.layout.MeasureScope
import androidx.compose.ui.layout.layout
import androidx.compose.ui.layout.layoutId
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.CollectionInfo
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.collectionInfo
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.constrainHeight
import androidx.compose.ui.unit.constrainWidth
import androidx.compose.ui.unit.dp
import dev.perigee.api.ColorPart
import dev.perigee.api.ColorRole
import dev.perigee.api.ControlMetrics
import dev.perigee.api.Edges
import dev.perigee.api.ImageSources
import dev.perigee.builtins.generated.FabCodec
import dev.perigee.builtins.generated.FabProps
import dev.perigee.builtins.generated.FabSize
import dev.perigee.builtins.generated.FabVariant
import dev.perigee.builtins.generated.FloatingToolbarCodec
import dev.perigee.builtins.generated.FloatingToolbarProps
import dev.perigee.builtins.generated.ImageCodec
import dev.perigee.builtins.generated.ImageFit
import dev.perigee.builtins.generated.ImageProps
import dev.perigee.builtins.generated.ListAxis
import dev.perigee.builtins.generated.ListCodec
import dev.perigee.builtins.generated.ListProps
import dev.perigee.builtins.generated.LoadingIndicatorCodec
import dev.perigee.builtins.generated.LoadingIndicatorProps
import dev.perigee.builtins.generated.PagerAxis
import dev.perigee.builtins.generated.PagerCodec
import dev.perigee.builtins.generated.PagerProps
import dev.perigee.builtins.generated.ProgressCodec
import dev.perigee.builtins.generated.ProgressProps
import dev.perigee.builtins.generated.ProgressVariant
import dev.perigee.builtins.generated.SegmentedCodec
import dev.perigee.builtins.generated.SegmentedProps
import dev.perigee.builtins.generated.SliderCodec
import dev.perigee.builtins.generated.SliderProps
import dev.perigee.builtins.generated.SplitButtonCodec
import dev.perigee.builtins.generated.SplitButtonProps
import dev.perigee.builtins.generated.SplitButtonVariant
import dev.perigee.builtins.generated.SwitchCodec
import dev.perigee.builtins.generated.SwitchProps
import dev.perigee.builtins.generated.TextInputCodec
import dev.perigee.builtins.generated.TextInputProps
import dev.perigee.compose.Children
import dev.perigee.compose.ComponentBinding
import dev.perigee.compose.LocalTheme
import dev.perigee.compose.NodeScope
import dev.perigee.compose.RenderChild
import java.util.Collections
import java.util.WeakHashMap
import kotlin.math.abs
import kotlin.math.floor
import kotlin.math.roundToInt
import kotlinx.coroutines.flow.first

private val SWITCH_METRICS = ControlMetrics(Edges(0f, 0f, 0f, 0f), 52f, 32f)
private val SLIDER_METRICS = ControlMetrics(Edges(0f, 0f, 0f, 0f), 120f, 48f)
private val IMAGE_METRICS = ControlMetrics(Edges(0f, 0f, 0f, 0f), 48f, 48f)
private val SEGMENTED_METRICS = ControlMetrics(Edges(0f, 0f, 0f, 0f), 140f, 48f)
private val PROGRESS_METRICS = ControlMetrics(Edges(0f, 0f, 0f, 0f), 40f, 40f)
private val LOADING_INDICATOR_METRICS = ControlMetrics(Edges(0f, 0f, 0f, 0f), 48f, 48f)
private val SPLIT_BUTTON_METRICS = SplitButtonVariant.entries.associate { variant ->
    "split_button.${variant.name.lowercase()}" to ControlMetrics(Edges(16f, 10f, 56f, 10f), 98f, 48f)
}
private val FAB_METRICS = mapOf(
    "fab.small" to ControlMetrics(Edges(16f, 8f, 16f, 8f), 40f, 40f),
    "fab.baseline" to ControlMetrics(Edges(16f, 12f, 16f, 12f), 56f, 56f),
    "fab.medium" to ControlMetrics(Edges(26f, 20f, 26f, 20f), 80f, 80f),
    "fab.large" to ControlMetrics(Edges(24f, 16f, 24f, 16f), 96f, 96f),
)

internal object SwitchBinding : ComponentBinding<SwitchProps> {
    override val codec = SwitchCodec
    override val id = "@perigee/material-switch"
    override val design = BuiltinsPlatformPlugin.DESIGN
    override val behaviors = listOf("accessible_name", "checked", "disabled", "focus", "keyboard", "toggle")
    override val metrics = mapOf("switch" to SWITCH_METRICS)

    @Composable
    override fun Render(node: NodeScope<SwitchProps>, modifier: Modifier) {
        val props = node.props
        val emitter = node.emitter
        val theme = LocalTheme.current
        val accent = theme.resolve(ColorRole.Accent, ColorPart.Fill)
        val accentInk = theme.resolve(ColorRole.Accent, ColorPart.Ink)
        val surface = theme.resolve(ColorRole.Surface, ColorPart.Fill)
        val semanticsModifier = modifier.semantics {
            role = Role.Switch
            props.label?.let { contentDescription = it }
        }
        CompositionLocalProvider(LocalMinimumInteractiveComponentSize provides Dp.Unspecified) {
            Switch(
                checked = props.checked,
                onCheckedChange = { checked -> emitter.emit(SwitchCodec.onChange(checked)) },
                modifier = semanticsModifier,
                enabled = !props.disabled,
                colors = SwitchDefaults.colors(
                    checkedThumbColor = accentInk,
                    checkedTrackColor = accent,
                    uncheckedTrackColor = surface,
                    uncheckedBorderColor = theme.palette.outline,
                ),
            )
        }
    }
}

internal fun sliderRange(min: Double, max: Double): ClosedFloatingPointRange<Float> {
    val start = if (min.isFinite()) min.toFloat() else 0f
    val rawEnd = if (max.isFinite()) max.toFloat() else start + 1f
    val end = if (rawEnd > start) rawEnd else start + 1e-4f
    return start..end
}

internal fun sliderSteps(min: Double, max: Double, step: Double?): Int {
    if (step == null || !step.isFinite() || step <= 0.0 || !min.isFinite() || !max.isFinite() || max <= min) {
        return 0
    }
    val intervals = floor((max - min) / step).toInt()
    return (intervals - 1).coerceAtLeast(0)
}

internal object SliderBinding : ComponentBinding<SliderProps> {
    override val codec = SliderCodec
    override val id = "@perigee/material-slider"
    override val design = BuiltinsPlatformPlugin.DESIGN
    override val behaviors = listOf("accessible_name", "adjustable", "disabled", "focus", "keyboard")
    override val metrics = mapOf("slider" to SLIDER_METRICS)

    private val resetCounts = Collections.synchronizedMap(
        WeakHashMap<NodeScope<SliderProps>, androidx.compose.runtime.MutableIntState>(),
    )

    private fun resetStateFor(node: NodeScope<SliderProps>) =
        synchronized(resetCounts) { resetCounts.getOrPut(node) { mutableIntStateOf(0) } }

    internal fun resetEpochFor(node: NodeScope<SliderProps>): Int =
        synchronized(resetCounts) { resetCounts[node]?.intValue ?: 0 }

    internal fun hasStateFor(node: NodeScope<SliderProps>): Boolean =
        synchronized(resetCounts) { resetCounts.containsKey(node) }

    override fun connect(node: NodeScope<SliderProps>) {
        synchronized(resetCounts) { resetCounts.putIfAbsent(node, mutableIntStateOf(0)) }
    }

    override fun reset(node: NodeScope<SliderProps>) {
        resetStateFor(node).intValue += 1
    }

    override fun disconnect(node: NodeScope<SliderProps>) {
        synchronized(resetCounts) { resetCounts.remove(node) }
    }

    @Composable
    override fun Render(node: NodeScope<SliderProps>, modifier: Modifier) {
        val props = node.props
        val emitter = node.emitter
        val theme = LocalTheme.current
        val resetEpoch = resetStateFor(node).intValue
        val range = sliderRange(props.min, props.max)
        val steps = sliderSteps(props.min, props.max, props.step)
        var dragging by remember(node, resetEpoch) { mutableStateOf<Float?>(null) }
        val displayed = (dragging ?: props.value.toFloat()).coerceIn(range.start, range.endInclusive)
        val accent = theme.resolve(ColorRole.Accent, ColorPart.Fill)
        val surface = theme.resolve(ColorRole.Surface, ColorPart.Fill)

        CompositionLocalProvider(LocalMinimumInteractiveComponentSize provides Dp.Unspecified) {
            Slider(
                value = displayed,
                onValueChange = { next ->
                    dragging = next
                    emitter.emit(SliderCodec.onChange(next.toDouble()))
                },
                modifier = modifier,
                enabled = !props.disabled,
                valueRange = range,
                steps = steps,
                onValueChangeFinished = {
                    val committed = (dragging ?: props.value.toFloat()).coerceIn(range.start, range.endInclusive)
                    dragging = null
                    emitter.emit(SliderCodec.onCommit(committed.toDouble()))
                },
                colors = SliderDefaults.colors(
                    thumbColor = accent,
                    activeTrackColor = accent,
                    inactiveTrackColor = surface,
                ),
            )
        }
    }
}

internal fun contentScaleFor(fit: ImageFit): ContentScale = when (fit) {
    ImageFit.Contain -> ContentScale.Fit
    ImageFit.Cover -> ContentScale.Crop
    ImageFit.Fill -> ContentScale.FillBounds
    ImageFit.None -> ContentScale.None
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
private fun loadLocalDrawableBitmap(context: Context, source: String): ImageBitmap? =
    when (val resolved = ImageSources.resolve(source, imageSandboxRoots(context))) {
        null -> null
        is ImageSources.Resolved.Bytes -> {
            runCatching { decodeBoundedBitmap(resolved.data)?.asImageBitmap() }.getOrNull()
        }
        is ImageSources.Resolved.Resource -> {
            val resId = runCatching {
                context.resources.getIdentifier(resolved.name, "drawable", context.packageName)
            }.getOrDefault(0)
            if (resId == 0) {
                null
            } else {
                val drawable = runCatching { context.getDrawable(resId) }.getOrNull()
                (drawable as? BitmapDrawable)?.bitmap?.asImageBitmap()
            }
        }
    }

internal object ImageBinding : ComponentBinding<ImageProps> {
    override val codec = ImageCodec
    override val id = "@perigee/compose-image"
    override val design = BuiltinsPlatformPlugin.DESIGN
    override val behaviors = listOf("accessible_name")
    override val metrics = mapOf("image" to IMAGE_METRICS)

    @Composable
    override fun Render(node: NodeScope<ImageProps>, modifier: Modifier) {
        val props = node.props
        val theme = LocalTheme.current
        val context = LocalContext.current
        val bitmap = remember(context, props.source) { loadLocalDrawableBitmap(context, props.source) }
        val tintColor = props.tint?.let(theme::resolve)
        val filter = tintColor?.let { ColorFilter.tint(it) }
        if (bitmap != null) {
            Image(
                bitmap = bitmap,
                contentDescription = props.alt,
                modifier = modifier,
                contentScale = contentScaleFor(props.fit),
                colorFilter = filter,
            )
        } else {
            val fill = tintColor ?: theme.palette.tonal
            Box(
                modifier
                    .background(fill.copy(alpha = fill.alpha * 0.25f))
                    .semantics {
                        role = Role.Image
                        props.alt?.let { contentDescription = it }
                    },
            )
        }
    }
}

/** One validated edit event produced by [TextInputEditorState]. */
internal data class EditEmission(
    val text: String,
    val seq: Int,
    val selectionStart: Int,
    val selectionEnd: Int,
)

/**
 * Native editor state for one [TextInputBinding] node.
 *
 * Owns composition, cursor and selection in UTF-16 code units, rejects stale programmatic
 * replacements whose [editSeq] precedes live local edits, and defers replacements while IME
 * composition is active.
 */
internal class TextInputEditorState(initialText: String = "", initialSeq: Int = 0) {
    var fieldValue by mutableStateOf(
        TextFieldValue(text = initialText, selection = TextRange(initialText.length)),
    )
        private set

    var localSeq: Int = initialSeq
        private set

    var lastAppliedSeq: Int = initialSeq
        private set

    var deferredReplacement: Pair<String, Int>? = null
        private set

    fun onUserValueChange(next: TextFieldValue): EditEmission? {
        val clamped = clampSelection(next)
        val prev = fieldValue
        val textChanged = clamped.text != prev.text
        val selectionChanged = clamped.selection != prev.selection
        val compositionEnded = prev.composition != null && clamped.composition == null
        fieldValue = clamped

        var emission: EditEmission? = null
        if (textChanged || selectionChanged) {
            localSeq += 1
            emission = EditEmission(
                text = clamped.text,
                seq = localSeq,
                selectionStart = minOf(clamped.selection.start, clamped.selection.end),
                selectionEnd = maxOf(clamped.selection.start, clamped.selection.end),
            )
        }

        if (compositionEnded) {
            val pending = deferredReplacement
            deferredReplacement = null
            if (pending != null) {
                val (pendingText, pendingSeq) = pending
                if (pendingSeq >= localSeq && pendingSeq >= lastAppliedSeq) {
                    applyImmediate(pendingText, pendingSeq)
                }
            }
        }
        return emission
    }

    fun applyProgrammatic(text: String, editSeq: Int): Boolean {
        if (editSeq < localSeq || editSeq < lastAppliedSeq) {
            return false
        }
        if (fieldValue.composition != null) {
            val existing = deferredReplacement
            if (existing == null || editSeq >= existing.second) {
                deferredReplacement = text to editSeq
            }
            return false
        }
        if (text == fieldValue.text && editSeq == lastAppliedSeq) {
            return false
        }
        applyImmediate(text, editSeq)
        return true
    }

    fun reset(initialText: String = "", initialSeq: Int = 0) {
        fieldValue = TextFieldValue(text = initialText, selection = TextRange(initialText.length))
        localSeq = initialSeq
        lastAppliedSeq = initialSeq
        deferredReplacement = null
    }

    private fun applyImmediate(text: String, editSeq: Int) {
        val prev = fieldValue
        val wasAtEnd = prev.selection.collapsed && prev.selection.end == prev.text.length
        val selection = if (wasAtEnd) {
            TextRange(text.length)
        } else {
            TextRange(
                clampIndex(text, prev.selection.start),
                clampIndex(text, prev.selection.end),
            )
        }
        fieldValue = TextFieldValue(text = text, selection = selection, composition = null)
        lastAppliedSeq = maxOf(lastAppliedSeq, editSeq)
        localSeq = maxOf(localSeq, editSeq)
        deferredReplacement = null
    }

    companion object {
        private fun clampIndex(text: String, rawIndex: Int): Int {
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

        fun clampSelection(value: TextFieldValue): TextFieldValue {
            val text = value.text
            val start = clampIndex(text, value.selection.start)
            val end = clampIndex(text, value.selection.end)
            val comp = value.composition?.let { range ->
                TextRange(clampIndex(text, range.start), clampIndex(text, range.end))
            }
            return if (start == value.selection.start && end == value.selection.end && comp == value.composition) {
                value
            } else {
                value.copy(selection = TextRange(start, end), composition = comp)
            }
        }
    }
}

internal fun textInputKeyboardOptions(props: TextInputProps): KeyboardOptions {
    val imeAction = if (props.multiline) ImeAction.Default else ImeAction.Done
    return if (props.secure) {
        KeyboardOptions(
            capitalization = KeyboardCapitalization.None,
            autoCorrectEnabled = false,
            keyboardType = KeyboardType.Password,
            imeAction = imeAction,
        )
    } else {
        KeyboardOptions(imeAction = imeAction)
    }
}

/**
 * Relaxes exact height constraints imposed by engine placement so [OutlinedTextField] measures
 * its natural single-line or wrapped multiline height instead of echoing the engine's estimate.
 */
internal fun textInputMeasureConstraints(constraints: Constraints): Constraints =
    Constraints(
        minWidth = constraints.minWidth,
        maxWidth = constraints.maxWidth,
        minHeight = 0,
        maxHeight = Constraints.Infinity,
    )

private val mainHandler by lazy { Handler.createAsync(Looper.getMainLooper()) }

private fun postTextInputMeasure(work: () -> Unit) {
    mainHandler.post(work)
}

/**
 * Deduplicates island size reports for one [TextInputBinding] node instance by `(measureRev, size)`
 * so natural-size changes and fresh [NodeScope.measureRev] values both emit a fresh report.
 */
internal class TextInputSizeReporter {
    private data class PendingMeasurement(val rev: Long, val widthPx: Int, val heightPx: Int)

    var lastReportedRev: Long? = null
        private set

    var lastReportedSize: IntSize? = null
        private set

    private var pending: PendingMeasurement? = null
    private var flushScheduled: Boolean = false

    fun scheduleReport(
        node: NodeScope<TextInputProps>,
        rev: Long?,
        widthPx: Int,
        heightPx: Int,
        schedule: (() -> Unit) -> Unit = ::postTextInputMeasure,
    ): Boolean {
        if (rev == null || widthPx <= 0 || heightPx <= 0) return false
        val size = IntSize(widthPx, heightPx)
        if (lastReportedRev == rev && lastReportedSize == size) {
            pending = null
            return false
        }
        pending = PendingMeasurement(rev, widthPx, heightPx)
        if (!flushScheduled) {
            flushScheduled = true
            schedule { flush(node) }
        }
        return true
    }

    fun flush(node: NodeScope<TextInputProps>): Boolean {
        flushScheduled = false
        val next = pending ?: return false
        pending = null
        return report(node, next.rev, next.widthPx, next.heightPx)
    }

    fun cancelPending() {
        pending = null
        flushScheduled = false
    }

    fun report(node: NodeScope<TextInputProps>, rev: Long?, widthPx: Int, heightPx: Int): Boolean {
        if (rev == null || widthPx <= 0 || heightPx <= 0) return false
        val size = IntSize(widthPx, heightPx)
        if (lastReportedRev == rev && lastReportedSize == size) {
            return false
        }
        lastReportedRev = rev
        lastReportedSize = size
        node.reportSize(widthPx, heightPx)
        return true
    }

    fun reset() {
        lastReportedRev = null
        lastReportedSize = null
        pending = null
        flushScheduled = false
    }
}

internal fun MeasureScope.measureTextInput(
    node: NodeScope<TextInputProps>,
    sizeReporter: TextInputSizeReporter,
    measurable: Measurable,
    constraints: Constraints,
    schedule: (() -> Unit) -> Unit = ::postTextInputMeasure,
): MeasureResult {
    // Reading measureRev inside measure registers the snapshot dependency so engine
    // re-measure invalidations re-run this pass even when the placed rect is unchanged.
    val rev = node.measureRev
    val placeable = measurable.measure(textInputMeasureConstraints(constraints))
    // Defer FFI island reporting off Compose's measure phase via a coalesced main callback.
    sizeReporter.scheduleReport(node, rev, placeable.width, placeable.height, schedule)
    val layoutWidth = constraints.constrainWidth(placeable.width)
    val layoutHeight = constraints.constrainHeight(placeable.height)
    return layout(layoutWidth, layoutHeight) {
        placeable.placeRelative(0, 0)
    }
}

internal object TextInputBinding : ComponentBinding<TextInputProps> {
    override val codec = TextInputCodec
    override val id = "@perigee/material-text-input"
    override val design = BuiltinsPlatformPlugin.DESIGN
    override val behaviors = listOf("accessible_name", "disabled", "editable", "focus", "ime", "keyboard")

    private class NodeState(
        val editor: TextInputEditorState,
        val sizeReporter: TextInputSizeReporter = TextInputSizeReporter(),
    )

    private val states = Collections.synchronizedMap(
        WeakHashMap<NodeScope<TextInputProps>, NodeState>(),
    )

    private fun nodeStateFor(node: NodeScope<TextInputProps>): NodeState =
        synchronized(states) {
            states.getOrPut(node) { NodeState(TextInputEditorState(node.props.value, node.props.editSeq)) }
        }

    internal fun stateFor(node: NodeScope<TextInputProps>): TextInputEditorState =
        nodeStateFor(node).editor

    internal fun sizeReporterFor(node: NodeScope<TextInputProps>): TextInputSizeReporter =
        nodeStateFor(node).sizeReporter

    internal fun hasStateFor(node: NodeScope<TextInputProps>): Boolean =
        synchronized(states) { states.containsKey(node) }

    override fun connect(node: NodeScope<TextInputProps>) {
        synchronized(states) {
            states.putIfAbsent(node, NodeState(TextInputEditorState(node.props.value, node.props.editSeq)))
        }
    }

    override fun reset(node: NodeScope<TextInputProps>) {
        val state = nodeStateFor(node)
        state.editor.reset(node.props.value, node.props.editSeq)
        state.sizeReporter.reset()
    }

    override fun disconnect(node: NodeScope<TextInputProps>) {
        val removed = synchronized(states) { states.remove(node) }
        removed?.sizeReporter?.cancelPending()
    }

    @Composable
    override fun Render(node: NodeScope<TextInputProps>, modifier: Modifier) {
        val props = node.props
        val emitter = node.emitter
        val theme = LocalTheme.current
        val nodeState = nodeStateFor(node)
        val editor = nodeState.editor
        val sizeReporter = nodeState.sizeReporter

        LaunchedEffect(node, editor, props.value, props.editSeq) {
            editor.applyProgrammatic(props.value, props.editSeq)
        }
        DisposableEffect(node, sizeReporter) {
            onDispose { sizeReporter.cancelPending() }
        }

        val ink = theme.resolve(ColorRole.Surface, ColorPart.Ink)
        val accent = theme.resolve(ColorRole.Accent, ColorPart.Fill)
        val measured = modifier
            .clipToBounds()
            .layout { measurable, constraints ->
                measureTextInput(node, sizeReporter, measurable, constraints)
            }

        OutlinedTextField(
            value = editor.fieldValue,
            onValueChange = { next ->
                editor.onUserValueChange(next)?.let { edit ->
                    emitter.emit(
                        TextInputCodec.onEdit(
                            text = edit.text,
                            seq = edit.seq,
                            selectionStart = edit.selectionStart,
                            selectionEnd = edit.selectionEnd,
                        ),
                    )
                }
            },
            modifier = measured,
            enabled = !props.disabled,
            singleLine = !props.multiline,
            placeholder = props.placeholder?.let { hint ->
                { Text(hint, color = ink.copy(alpha = 0.6f)) }
            },
            visualTransformation = if (props.secure) PasswordVisualTransformation() else VisualTransformation.None,
            keyboardOptions = textInputKeyboardOptions(props),
            keyboardActions = KeyboardActions(
                onDone = { emitter.emit(TextInputCodec.onSubmit(editor.fieldValue.text)) },
            ),
            colors = OutlinedTextFieldDefaults.colors(
                focusedTextColor = ink,
                unfocusedTextColor = ink,
                focusedBorderColor = accent,
                unfocusedBorderColor = theme.palette.outline,
                cursorColor = accent,
            ),
        )
    }
}

/** One throttled viewport sample emitted by [ListBinding]. */
internal data class ViewportSample(val topPx: Int, val heightPx: Int, val velocity: Double)

/** Coalesces rapid scroll offsets so viewport events stay bounded. */
internal class ViewportThrottle(private val minDeltaPx: Int = 8) {
    private var lastTopPx: Int? = null
    private var lastHeightPx: Int? = null
    private var lastTimeMs: Long? = null

    fun sample(
        firstVisibleIndex: Int,
        firstVisibleOffsetPx: Int,
        estimatedRowHeightPx: Double,
        viewportHeightPx: Int,
        nowMs: Long,
    ): ViewportSample? {
        val rowHeight = estimatedRowHeightPx.coerceAtLeast(1.0)
        val topPx = (firstVisibleIndex.coerceAtLeast(0) * rowHeight).roundToInt() +
            firstVisibleOffsetPx.coerceAtLeast(0)
        return sampleOffset(topPx, viewportHeightPx, nowMs, moving = true)
    }

    fun sampleOffset(topPx: Int, viewportHeightPx: Int, nowMs: Long, moving: Boolean): ViewportSample? {
        val heightPx = viewportHeightPx.coerceAtLeast(0)
        val prevTop = lastTopPx
        val prevHeight = lastHeightPx
        val prevTime = lastTimeMs
        if (prevTop != null && prevHeight == heightPx) {
            if (topPx == prevTop || moving && abs(topPx - prevTop) < minDeltaPx) return null
        }
        val velocity = if (prevTop != null && prevTime != null && nowMs > prevTime) {
            (topPx - prevTop).toDouble() * 1000.0 / (nowMs - prevTime).toDouble()
        } else {
            0.0
        }
        lastTopPx = topPx
        lastHeightPx = heightPx
        lastTimeMs = nowMs
        return ViewportSample(topPx, heightPx, velocity)
    }

    fun reset() {
        lastTopPx = null
        lastHeightPx = null
        lastTimeMs = null
    }
}

/** Only this conversion uses density. Child rectangles already contain physical pixels. */
internal data class ListWindow(val extentPx: Int?, val originPx: Int, val topPx: Int) {
    fun position(localPx: Int): Int = originPx + localPx

    companion object {
        // Compose's measured dimensions must fit in 24 bits. Individual rows are measured
        // separately so the full extent never has to fit inside a packed Constraints value.
        const val MAX_EXTENT = (1 shl 24) - 1

        fun from(props: ListProps, density: Float): ListWindow {
            fun px(value: Double) = (value * density).roundToInt().coerceIn(0, MAX_EXTENT)
            return ListWindow(props.contentExtent?.let(::px), px(props.windowOffset), px(props.viewportTop))
        }
    }
}

internal fun listCollectionInfo(props: ListProps, childCount: Int): CollectionInfo {
    val count = if (props.contentExtent != null) -1 else childCount
    return if (props.axis == ListAxis.Horizontal) {
        CollectionInfo(rowCount = 1, columnCount = count)
    } else {
        CollectionInfo(rowCount = count, columnCount = 1)
    }
}

internal object ListBinding : ComponentBinding<ListProps> {
    override val codec = ListCodec
    override val id = "@perigee/compose-list"
    override val design = BuiltinsPlatformPlugin.DESIGN
    override val behaviors = listOf("scroll", "virtualized")

    private val resetCounts = Collections.synchronizedMap(
        WeakHashMap<NodeScope<ListProps>, androidx.compose.runtime.MutableIntState>(),
    )

    private fun resetStateFor(node: NodeScope<ListProps>) =
        synchronized(resetCounts) { resetCounts.getOrPut(node) { mutableIntStateOf(0) } }

    internal fun resetEpochFor(node: NodeScope<ListProps>): Int =
        synchronized(resetCounts) { resetCounts[node]?.intValue ?: 0 }

    internal fun hasStateFor(node: NodeScope<ListProps>): Boolean =
        synchronized(resetCounts) { resetCounts.containsKey(node) }

    override fun connect(node: NodeScope<ListProps>) {
        synchronized(resetCounts) { resetCounts.putIfAbsent(node, mutableIntStateOf(0)) }
    }

    override fun reset(node: NodeScope<ListProps>) {
        resetStateFor(node).intValue += 1
    }

    override fun disconnect(node: NodeScope<ListProps>) {
        synchronized(resetCounts) { resetCounts.remove(node) }
    }

    @Composable
    override fun Render(node: NodeScope<ListProps>, modifier: Modifier) {
        val props = node.props
        val emitter = node.emitter
        val children = node.children
        val density = LocalDensity.current.density
        val window = ListWindow.from(props, density)
        val horizontal = props.axis == ListAxis.Horizontal
        val resetEpoch = resetStateFor(node).intValue
        val state = key(resetEpoch) { rememberScrollState(window.topPx) }
        val scroll = if (horizontal) Modifier.horizontalScroll(state) else Modifier.verticalScroll(state)
        val listSemantics = Modifier.semantics {
            collectionInfo = listCollectionInfo(props, children.size)
        }

        // Luau already selects a bounded set of children, including any distant focused row.
        // Scrolling this full extent keeps a fling independent of window replacement.
        Layout(
            content = { for (child in children) key(child.id) { RenderChild(child) } },
            modifier = modifier.then(listSemantics).then(scroll),
        ) { measurables, constraints ->
            val content = node.contentSize
            val fallback = if (horizontal) content?.width else content?.height
            val extent = window.extentPx ?: (fallback ?: 0).coerceIn(0, ListWindow.MAX_EXTENT)
            val width = if (horizontal) extent else constraints.maxWidth
            val height = if (horizontal) constraints.maxHeight else extent
            val rows = measurables.map { measurable ->
                val child = measurable.layoutId as NodeScope<*>
                measurable.measure(Constraints()) to child.rect
            }
            layout(width, height) {
                for ((row, rect) in rows) {
                    if (horizontal) row.placeRelative(window.position(rect.x), rect.y)
                    else row.placeRelative(rect.x, window.position(rect.y))
                }
            }
        }

        // An ordinary window response echoes the last viewport. Only an explicit jump or
        // anchor correction advances the revision and may move the live native scroll state.
        val revision = props.scrollRevision
        val overscan = props.overscan
        val hasExtent = window.extentPx != null
        var appliedRevision by remember(node.id, state, horizontal, density) { mutableIntStateOf(-1) }
        LaunchedEffect(node.id, state, horizontal, density, revision, emitter, overscan, hasExtent) {
            if (hasExtent && appliedRevision != revision) {
                // A prepend at the end may put the corrected offset past the old scroll limit.
                snapshotFlow {
                    val extent = ListWindow.from(node.props, density).extentPx
                    extent == null || state.viewportSize > 0 &&
                        state.maxValue == (extent - state.viewportSize).coerceAtLeast(0)
                }.first { it }
                // Apply the adjustment without cancelling an in-progress native fling.
                state.dispatchRawDelta((window.topPx - state.value).toFloat())
                appliedRevision = revision
            }
            if (!emitter.handles(ListCodec.ON_VIEWPORT)) return@LaunchedEffect
            val throttle = ViewportThrottle()
            var lastCross = 0
            snapshotFlow {
                val rect = node.rect
                val cross = if (horizontal) rect.height else rect.width
                Triple(state.value, state.viewportSize, cross) to state.isScrollInProgress
            }.collect { (viewport, moving) ->
                val (top, size, cross) = viewport
                if (size <= 0 || cross <= 0) return@collect
                if (cross != lastCross) throttle.reset()
                lastCross = cross
                val sample = throttle.sampleOffset(top, size, System.nanoTime() / 1_000_000, moving)
                    ?: return@collect
                emitter.emit(
                    ListCodec.onViewport(
                        sample.topPx, sample.heightPx, sample.velocity, density.toDouble(),
                        overscan, revision, cross,
                    ),
                )
            }
        }
    }
}

internal fun parseSegmentedOptions(options: String): List<String> {
    if (options.isBlank()) return emptyList()
    val delimiter = if ('|' in options) '|' else ','
    return options.split(delimiter).map(String::trim).filter(String::isNotEmpty)
}

internal fun clampProgressValue(value: Double): Float =
    if (value.isFinite()) value.toFloat().coerceIn(0f, 1f) else 0f

internal object SegmentedBinding : ComponentBinding<SegmentedProps> {
    override val codec = SegmentedCodec
    override val id = "@perigee/material-segmented"
    override val design = BuiltinsPlatformPlugin.DESIGN
    override val behaviors = listOf("accessible_name", "disabled", "focus", "keyboard", "selection")
    override val metrics = mapOf("segmented" to SEGMENTED_METRICS)

    @Composable
    override fun Render(node: NodeScope<SegmentedProps>, modifier: Modifier) {
        val props = node.props
        val emitter = node.emitter
        val theme = LocalTheme.current
        val options = remember(props.options) { parseSegmentedOptions(props.options) }
        val surface = theme.resolve(ColorRole.Surface, ColorPart.Fill)
        val surfaceInk = theme.resolve(ColorRole.Surface, ColorPart.Ink)
        val shape = RoundedCornerShape(percent = 50)
        val semanticsModifier = modifier.semantics {
            props.label?.let { contentDescription = it }
        }
        Row(
            modifier = semanticsModifier
                .clip(shape)
                .background(surface)
                .border(1.dp, theme.palette.outline.copy(alpha = if (props.disabled) 0.3f else 0.7f), shape)
                .padding(2.dp),
            horizontalArrangement = Arrangement.spacedBy(2.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            options.forEachIndexed { index, option ->
                val isSelected = option == props.selected
                val itemShape = RoundedCornerShape(percent = 50)
                val bg = if (isSelected) theme.palette.tonal else surface.copy(alpha = 0f)
                val fg = (if (isSelected) theme.palette.tonalInk else surfaceInk)
                    .copy(alpha = if (props.disabled) 0.38f else 1f)
                Box(
                    modifier = Modifier
                        .weight(1f)
                        .fillMaxHeight()
                        .clip(itemShape)
                        .background(bg)
                        .semantics {
                            role = Role.RadioButton
                            selected = isSelected
                        }
                        .clickable(enabled = !props.disabled) {
                            emitter.emit(SegmentedCodec.onChange(option, index))
                        }
                        .padding(horizontal = 8.dp),
                    contentAlignment = Alignment.Center,
                ) {
                    Text(
                        text = option,
                        color = fg,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        fontWeight = if (isSelected) FontWeight.SemiBold else FontWeight.Normal,
                    )
                }
            }
        }
    }
}

internal object ProgressBinding : ComponentBinding<ProgressProps> {
    override val codec = ProgressCodec
    override val id = "@perigee/material-progress"
    override val design = BuiltinsPlatformPlugin.DESIGN
    override val behaviors = listOf("accessible_name", "progress")
    override val variants = ProgressVariant.entries.map { it.name.lowercase() }
    override val metrics = mapOf("progress" to PROGRESS_METRICS)

    @Composable
    override fun Render(node: NodeScope<ProgressProps>, modifier: Modifier) {
        val props = node.props
        val theme = LocalTheme.current
        val customColor = props.color?.let(theme::resolve)
        val activeColor = customColor ?: theme.resolve(ColorRole.Accent, ColorPart.Fill)
        val trackColor = props.trackColor?.let(theme::resolve)
            ?: customColor?.copy(alpha = 0.22f)
            ?: theme.palette.tonal
        val strokeDp = props.strokeWidth?.dp
        val semanticsModifier = modifier.semantics {
            val label = props.label ?: props.value?.let { "${(clampProgressValue(it) * 100f).roundToInt()}%" } ?: "Loading"
            contentDescription = label
        }
        Box(modifier = semanticsModifier, contentAlignment = Alignment.Center) {
            when (props.variant) {
                ProgressVariant.Linear -> {
                    val value = props.value
                    val barMod = if (strokeDp != null) Modifier.fillMaxWidth().height(strokeDp) else Modifier.fillMaxWidth()
                    if (value != null) {
                        val fraction = clampProgressValue(value)
                        LinearProgressIndicator(
                            progress = { fraction },
                            modifier = barMod,
                            color = activeColor,
                            trackColor = trackColor,
                        )
                    } else {
                        LinearProgressIndicator(
                            modifier = barMod,
                            color = activeColor,
                            trackColor = trackColor,
                        )
                    }
                }
                ProgressVariant.Circular -> {
                    val value = props.value
                    if (value != null) {
                        val fraction = clampProgressValue(value)
                        CircularProgressIndicator(
                            progress = { fraction },
                            color = activeColor,
                            trackColor = trackColor,
                            strokeWidth = strokeDp ?: ProgressIndicatorDefaults.CircularStrokeWidth,
                        )
                    } else {
                        CircularProgressIndicator(
                            color = activeColor,
                            trackColor = trackColor,
                            strokeWidth = strokeDp ?: ProgressIndicatorDefaults.CircularStrokeWidth,
                        )
                    }
                }
            }
        }
    }
}

internal object LoadingIndicatorBinding : ComponentBinding<LoadingIndicatorProps> {
    override val codec = LoadingIndicatorCodec
    override val id = "@perigee/material-loading-indicator"
    override val design = BuiltinsPlatformPlugin.DESIGN
    override val behaviors = listOf("accessible_name", "progress")
    override val metrics = mapOf("loading_indicator" to LOADING_INDICATOR_METRICS)

    @Composable
    override fun Render(node: NodeScope<LoadingIndicatorProps>, modifier: Modifier) {
        val props = node.props
        val theme = LocalTheme.current
        val indicatorColor = props.color?.let(theme::resolve) ?: if (props.contained) {
            theme.palette.tonalInk
        } else {
            theme.resolve(ColorRole.Accent, ColorPart.Fill)
        }
        val containerMod = if (props.contained) {
            modifier.clip(CircleShape).background(theme.palette.tonal)
        } else {
            modifier
        }
        Box(
            modifier = containerMod.semantics { contentDescription = props.label ?: "Loading" },
            contentAlignment = Alignment.Center,
        ) {
            CircularProgressIndicator(
                modifier = Modifier.size(32.dp),
                color = indicatorColor,
                trackColor = indicatorColor.copy(alpha = 0.2f),
            )
        }
    }
}

internal object FloatingToolbarBinding : ComponentBinding<FloatingToolbarProps> {
    override val codec = FloatingToolbarCodec
    override val id = "@perigee/material-floating-toolbar"
    override val design = BuiltinsPlatformPlugin.DESIGN
    override val behaviors = listOf("accessible_name", "toolbar")

    @Composable
    override fun Render(node: NodeScope<FloatingToolbarProps>, modifier: Modifier) {
        val props = node.props
        val theme = LocalTheme.current
        val shape = RoundedCornerShape(percent = 50)
        val bg = if (props.vibrant) theme.palette.tonal else theme.resolve(ColorRole.Surface, ColorPart.Fill)
        val rim = theme.palette.outline.copy(alpha = 0.24f)
        Children(
            node,
            modifier
                .shadow(4.dp, shape)
                .clip(shape)
                .background(bg)
                .border(1.dp, rim, shape),
        )
    }
}

internal object SplitButtonBinding : ComponentBinding<SplitButtonProps> {
    override val codec = SplitButtonCodec
    override val id = "@perigee/material-split-button"
    override val design = BuiltinsPlatformPlugin.DESIGN
    override val behaviors = listOf("accessible_name", "disabled", "focus", "keyboard", "press", "toggle")
    override val variants = SplitButtonVariant.entries.map { it.name.lowercase() }
    override val metrics = SPLIT_BUTTON_METRICS

    @Composable
    override fun Render(node: NodeScope<SplitButtonProps>, modifier: Modifier) {
        val props = node.props
        val emitter = node.emitter
        val theme = LocalTheme.current
        val fill = theme.resolve(ColorRole.Accent, ColorPart.Fill)
        val ink = theme.resolve(ColorRole.Accent, ColorPart.Ink)
        val bg = when (props.variant) {
            SplitButtonVariant.Filled -> fill
            SplitButtonVariant.Tonal -> theme.palette.tonal
            SplitButtonVariant.Outlined -> theme.resolve(ColorRole.Surface, ColorPart.Fill).copy(alpha = 0f)
        }
        val fg = when (props.variant) {
            SplitButtonVariant.Filled -> ink
            SplitButtonVariant.Tonal -> theme.palette.tonalInk
            SplitButtonVariant.Outlined -> fill
        }
        val borderColor = if (props.variant == SplitButtonVariant.Outlined) theme.palette.outline else null
        val leadShape = RoundedCornerShape(topStart = 20.dp, bottomStart = 20.dp, topEnd = 4.dp, bottomEnd = 4.dp)
        val trailShape = if (props.expanded) {
            CircleShape
        } else {
            RoundedCornerShape(topStart = 4.dp, bottomStart = 4.dp, topEnd = 20.dp, bottomEnd = 20.dp)
        }
        Row(
            modifier = modifier,
            horizontalArrangement = Arrangement.spacedBy(2.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            val leadMod = Modifier
                .weight(1f)
                .height(40.dp)
                .clip(leadShape)
                .background(bg.copy(alpha = if (props.disabled) 0.12f else bg.alpha))
                .let { if (borderColor != null) it.border(1.dp, borderColor, leadShape) else it }
                .semantics {
                    role = Role.Button
                    contentDescription = props.label
                }
                .clickable(enabled = !props.disabled) { emitter.emit(SplitButtonCodec.onPress()) }
                .padding(horizontal = 16.dp)
            Box(modifier = leadMod, contentAlignment = Alignment.Center) {
                Text(
                    text = props.label,
                    color = fg.copy(alpha = if (props.disabled) 0.38f else 1f),
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    fontWeight = FontWeight.Medium,
                )
            }
            val trailMod = Modifier
                .width(44.dp)
                .height(40.dp)
                .clip(trailShape)
                .background(bg.copy(alpha = if (props.disabled) 0.12f else bg.alpha))
                .let { if (borderColor != null) it.border(1.dp, borderColor, trailShape) else it }
                .semantics {
                    role = Role.Button
                    contentDescription = props.toggleLabel ?: "More options"
                }
                .clickable(enabled = !props.disabled) {
                    emitter.emit(SplitButtonCodec.onToggle(!props.expanded))
                }
            Box(modifier = trailMod, contentAlignment = Alignment.Center) {
                Text(
                    text = if (props.expanded) "^" else "v",
                    color = fg.copy(alpha = if (props.disabled) 0.38f else 1f),
                    fontWeight = FontWeight.Bold,
                )
            }
        }
    }
}

internal object FabBinding : ComponentBinding<FabProps> {
    override val codec = FabCodec
    override val id = "@perigee/material-fab"
    override val design = BuiltinsPlatformPlugin.DESIGN
    override val behaviors = listOf("accessible_name", "disabled", "focus", "keyboard", "press")
    override val variants = FabSize.entries.map { it.name.lowercase() }
    override val metrics = FAB_METRICS

    @Composable
    override fun Render(node: NodeScope<FabProps>, modifier: Modifier) {
        val props = node.props
        val emitter = node.emitter
        val theme = LocalTheme.current
        val corner = when (props.size) {
            FabSize.Small -> 12.dp
            FabSize.Baseline -> 16.dp
            FabSize.Medium -> 20.dp
            FabSize.Large -> 28.dp
        }
        val shape = RoundedCornerShape(corner)
        val bg = when (props.variant) {
            FabVariant.Primary, FabVariant.Secondary, FabVariant.Tertiary -> theme.palette.tonal
            FabVariant.Surface -> theme.resolve(ColorRole.Surface, ColorPart.Fill)
        }
        val fg = when (props.variant) {
            FabVariant.Primary, FabVariant.Secondary, FabVariant.Tertiary -> theme.palette.tonalInk
            FabVariant.Surface -> theme.resolve(ColorRole.Accent, ColorPart.Fill)
        }
        val iconGlyph = when (props.icon.trim().lowercase()) {
            "add", "plus", "+" -> "+"
            "close", "x", "clear" -> "x"
            "check", "done" -> "v"
            else -> props.icon.trim().take(2).ifEmpty { "+" }
        }
        val labelText = props.label.ifBlank { iconGlyph }
        Box(
            modifier = modifier
                .shadow(if (props.disabled) 0.dp else 6.dp, shape)
                .clip(shape)
                .background(bg.copy(alpha = if (props.disabled) 0.24f else 1f))
                .semantics {
                    role = Role.Button
                    contentDescription = props.label.ifBlank { props.icon }
                }
                .clickable(enabled = !props.disabled) { emitter.emit(FabCodec.onPress()) }
                .padding(horizontal = 12.dp),
            contentAlignment = Alignment.Center,
        ) {
            Text(
                text = if (props.label.isNotBlank()) "$iconGlyph $labelText" else iconGlyph,
                color = fg.copy(alpha = if (props.disabled) 0.38f else 1f),
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                fontWeight = FontWeight.SemiBold,
            )
        }
    }
}

internal object PagerBinding : ComponentBinding<PagerProps> {
    override val codec = PagerCodec
    override val id = "@perigee/material-pager"
    override val design = BuiltinsPlatformPlugin.DESIGN
    override val behaviors = listOf("pager")

    @Composable
    override fun Render(node: NodeScope<PagerProps>, modifier: Modifier) {
        val props = node.props
        val children = node.children
        val activeIndex = if (children.isEmpty()) 0 else props.page.coerceIn(0, children.lastIndex)
        val state = rememberScrollState()
        val scroll = when (props.axis) {
            PagerAxis.Horizontal -> Modifier.horizontalScroll(state, enabled = props.userScrollEnabled)
            PagerAxis.Vertical -> Modifier.verticalScroll(state, enabled = props.userScrollEnabled)
        }
        val density = LocalDensity.current.density
        val spacingPx = (props.pageSpacing.coerceAtLeast(0.0) * density).roundToInt()
        LaunchedEffect(activeIndex, children.size, spacingPx, props.axis) {
            if (children.isNotEmpty() && state.maxValue > 0 && children.size > 1) {
                val stride = state.maxValue / (children.size - 1)
                state.animateScrollTo((activeIndex * stride).coerceIn(0, state.maxValue))
            }
        }
        Layout(
            content = {
                for (i in children.indices) {
                    val child = children[i]
                    key(child.id) {
                        Box(Modifier.layoutId(i)) {
                            RenderChild(child)
                        }
                    }
                }
            },
            modifier = modifier.clipToBounds().then(scroll),
        ) { measurables, constraints ->
            val pageW = if (constraints.hasBoundedWidth) constraints.maxWidth else constraints.minWidth
            val pageH = if (constraints.hasBoundedHeight) constraints.maxHeight else constraints.minHeight
            val placeables = measurables.map { it.measure(Constraints.fixed(pageW.coerceAtLeast(0), pageH.coerceAtLeast(0))) }
            val count = placeables.size.coerceAtLeast(1)
            val totalW = if (props.axis == PagerAxis.Horizontal) count * pageW + (count - 1) * spacingPx else pageW
            val totalH = if (props.axis == PagerAxis.Vertical) count * pageH + (count - 1) * spacingPx else pageH
            layout(totalW.coerceAtLeast(pageW), totalH.coerceAtLeast(pageH)) {
                placeables.forEachIndexed { index, placeable ->
                    val x = if (props.axis == PagerAxis.Horizontal) index * (pageW + spacingPx) else 0
                    val y = if (props.axis == PagerAxis.Vertical) index * (pageH + spacingPx) else 0
                    placeable.place(x, y)
                }
            }
        }
    }
}

internal object PdfBinding : ComponentBinding<dev.perigee.builtins.generated.PdfProps> {
    override val codec = dev.perigee.builtins.generated.PdfCodec
    override val id = "@perigee/material-pdf"
    override val design = BuiltinsPlatformPlugin.DESIGN
    override val behaviors = listOf("pdf")

    @Composable
    override fun Render(node: NodeScope<dev.perigee.builtins.generated.PdfProps>, modifier: Modifier) {
        Box(modifier)
    }
}

internal object WebBinding : ComponentBinding<dev.perigee.builtins.generated.WebProps> {
    override val codec = dev.perigee.builtins.generated.WebCodec
    override val id = "@perigee/material-web"
    override val design = BuiltinsPlatformPlugin.DESIGN
    override val behaviors = listOf("web")

    @Composable
    override fun Render(node: NodeScope<dev.perigee.builtins.generated.WebProps>, modifier: Modifier) {
        Box(modifier)
    }
}

internal object CanvasBinding : ComponentBinding<dev.perigee.builtins.generated.CanvasProps> {
    override val codec = dev.perigee.builtins.generated.CanvasCodec
    override val id = "@perigee/material-canvas"
    override val design = BuiltinsPlatformPlugin.DESIGN
    override val behaviors = listOf("canvas")

    @Composable
    override fun Render(node: NodeScope<dev.perigee.builtins.generated.CanvasProps>, modifier: Modifier) {
        Box(modifier)
    }
}

internal object OverlayBinding : ComponentBinding<dev.perigee.builtins.generated.OverlayProps> {
    override val codec = dev.perigee.builtins.generated.OverlayCodec
    override val id = "@perigee/material-overlay"
    override val design = BuiltinsPlatformPlugin.DESIGN
    override val behaviors = listOf("overlay")

    @Composable
    override fun Render(node: NodeScope<dev.perigee.builtins.generated.OverlayProps>, modifier: Modifier) {
        Box(modifier)
    }
}

internal object CardBinding : ComponentBinding<dev.perigee.builtins.generated.CardProps> {
    override val codec = dev.perigee.builtins.generated.CardCodec
    override val id = "@perigee/material-card"
    override val design = BuiltinsPlatformPlugin.DESIGN
    override val behaviors = listOf("accessible_name", "disabled", "press")
    override val variants = dev.perigee.builtins.generated.CardVariant.entries.map { it.name.lowercase() }

    @Composable
    override fun Render(node: NodeScope<dev.perigee.builtins.generated.CardProps>, modifier: Modifier) {
        Box(modifier)
    }
}

internal object BadgeBinding : ComponentBinding<dev.perigee.builtins.generated.BadgeProps> {
    override val codec = dev.perigee.builtins.generated.BadgeCodec
    override val id = "@perigee/material-badge"
    override val design = BuiltinsPlatformPlugin.DESIGN
    override val behaviors = listOf("accessible_name")
    override val metrics = mapOf("badge" to ControlMetrics(Edges(0f, 0f, 0f, 0f), 16f, 16f))

    @Composable
    override fun Render(node: NodeScope<dev.perigee.builtins.generated.BadgeProps>, modifier: Modifier) {
        Box(modifier)
    }
}

internal object DividerBinding : ComponentBinding<dev.perigee.builtins.generated.DividerProps> {
    override val codec = dev.perigee.builtins.generated.DividerCodec
    override val id = "@perigee/material-divider"
    override val design = BuiltinsPlatformPlugin.DESIGN
    override val behaviors = listOf("divider")
    override val metrics = mapOf(
        "divider.horizontal" to ControlMetrics(Edges(0f, 0f, 0f, 0f), 0f, 1f),
        "divider.vertical" to ControlMetrics(Edges(0f, 0f, 0f, 0f), 1f, 0f),
    )

    @Composable
    override fun Render(node: NodeScope<dev.perigee.builtins.generated.DividerProps>, modifier: Modifier) {
        Box(modifier)
    }
}

internal object ListItemBinding : ComponentBinding<dev.perigee.builtins.generated.ListItemProps> {
    override val codec = dev.perigee.builtins.generated.ListItemCodec
    override val id = "@perigee/material-list-item"
    override val design = BuiltinsPlatformPlugin.DESIGN
    override val behaviors = listOf("accessible_name", "disabled", "press")
    override val metrics = mapOf(
        "list_item" to ControlMetrics(Edges(16f, 16f, 16f, 16f), 0f, 56f),
        "list_item.supporting" to ControlMetrics(Edges(16f, 12f, 16f, 28f), 0f, 72f),
    )

    @Composable
    override fun Render(node: NodeScope<dev.perigee.builtins.generated.ListItemProps>, modifier: Modifier) {
        Box(modifier)
    }
}

internal object TooltipBinding : ComponentBinding<dev.perigee.builtins.generated.TooltipProps> {
    override val codec = dev.perigee.builtins.generated.TooltipCodec
    override val id = "@perigee/material-tooltip"
    override val design = BuiltinsPlatformPlugin.DESIGN
    override val behaviors = listOf("overlay", "tooltip")

    @Composable
    override fun Render(node: NodeScope<dev.perigee.builtins.generated.TooltipProps>, modifier: Modifier) {
        Box(modifier)
    }
}

internal object NavigationDrawerBinding : ComponentBinding<dev.perigee.builtins.generated.NavigationDrawerProps> {
    override val codec = dev.perigee.builtins.generated.NavigationDrawerCodec
    override val id = "@perigee/material-navigation-drawer"
    override val design = BuiltinsPlatformPlugin.DESIGN
    override val behaviors = listOf("modal", "navigation")

    @Composable
    override fun Render(node: NodeScope<dev.perigee.builtins.generated.NavigationDrawerProps>, modifier: Modifier) {
        Box(modifier)
    }
}

internal object BottomAppBarBinding : ComponentBinding<dev.perigee.builtins.generated.BottomAppBarProps> {
    override val codec = dev.perigee.builtins.generated.BottomAppBarCodec
    override val id = "@perigee/material-bottom-app-bar"
    override val design = BuiltinsPlatformPlugin.DESIGN
    override val behaviors = listOf("toolbar")
    override val metrics = mapOf("bottom_app_bar" to ControlMetrics(Edges(0f, 0f, 0f, 0f), 0f, 80f))

    @Composable
    override fun Render(node: NodeScope<dev.perigee.builtins.generated.BottomAppBarProps>, modifier: Modifier) {
        Box(modifier)
    }
}

internal object CarouselBinding : ComponentBinding<dev.perigee.builtins.generated.CarouselProps> {
    override val codec = dev.perigee.builtins.generated.CarouselCodec
    override val id = "@perigee/material-carousel"
    override val design = BuiltinsPlatformPlugin.DESIGN
    override val behaviors = listOf("carousel", "scroll")

    @Composable
    override fun Render(node: NodeScope<dev.perigee.builtins.generated.CarouselProps>, modifier: Modifier) {
        Box(modifier)
    }
}
