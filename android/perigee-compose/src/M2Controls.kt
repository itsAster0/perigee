package dev.perigee.builtins

import android.content.Context
import android.graphics.drawable.BitmapDrawable
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.requiredSize
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.LocalMinimumInteractiveComponentSize
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.Slider
import androidx.compose.material3.SliderDefaults
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.ColorFilter
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntSize
import dev.perigee.api.ColorPart
import dev.perigee.api.ColorRole
import dev.perigee.api.ControlMetrics
import dev.perigee.api.Edges
import dev.perigee.builtins.generated.ImageCodec
import dev.perigee.builtins.generated.ImageFit
import dev.perigee.builtins.generated.ImageProps
import dev.perigee.builtins.generated.ListAxis
import dev.perigee.builtins.generated.ListCodec
import dev.perigee.builtins.generated.ListProps
import dev.perigee.builtins.generated.SliderCodec
import dev.perigee.builtins.generated.SliderProps
import dev.perigee.builtins.generated.SwitchCodec
import dev.perigee.builtins.generated.SwitchProps
import dev.perigee.builtins.generated.TextInputCodec
import dev.perigee.builtins.generated.TextInputProps
import dev.perigee.compose.ComponentBinding
import dev.perigee.compose.Draw
import dev.perigee.compose.LocalTheme
import dev.perigee.compose.NodeScope
import java.util.concurrent.ConcurrentHashMap
import kotlin.math.abs
import kotlin.math.floor
import kotlin.math.roundToInt

private val SWITCH_METRICS = ControlMetrics(Edges(0f, 0f, 0f, 0f), 52f, 32f)
private val SLIDER_METRICS = ControlMetrics(Edges(0f, 0f, 0f, 0f), 120f, 48f)
private val IMAGE_METRICS = ControlMetrics(Edges(0f, 0f, 0f, 0f), 48f, 48f)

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

    private val resetCounts = ConcurrentHashMap<Long, androidx.compose.runtime.MutableIntState>()

    private fun resetStateFor(id: Long) = resetCounts.computeIfAbsent(id) { mutableIntStateOf(0) }

    override fun reset(node: NodeScope<SliderProps>) {
        resetStateFor(node.id).intValue += 1
    }

    override fun disconnect(node: NodeScope<SliderProps>) {
        resetCounts.remove(node.id)
    }

    @Composable
    override fun Render(node: NodeScope<SliderProps>, modifier: Modifier) {
        val props = node.props
        val emitter = node.emitter
        val theme = LocalTheme.current
        val resetEpoch = resetStateFor(node.id).intValue
        val range = sliderRange(props.min, props.max)
        val steps = sliderSteps(props.min, props.max, props.step)
        var dragging by remember(node.id, resetEpoch) { mutableStateOf<Float?>(null) }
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

@Suppress("DiscouragedApi")
private fun loadLocalDrawableBitmap(context: Context, source: String): ImageBitmap? {
    val name = source.removePrefix("drawable:").trim()
    if (name.isEmpty() || name.contains("://") || name.contains('/')) return null
    val resId = runCatching { context.resources.getIdentifier(name, "drawable", context.packageName) }
        .getOrDefault(0)
    if (resId == 0) return null
    val drawable = runCatching { context.getDrawable(resId) }.getOrNull() ?: return null
    return (drawable as? BitmapDrawable)?.bitmap?.asImageBitmap()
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
                selectionStart = clamped.selection.start,
                selectionEnd = clamped.selection.end,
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
                prev.selection.start.coerceIn(0, text.length),
                prev.selection.end.coerceIn(0, text.length),
            )
        }
        fieldValue = TextFieldValue(text = text, selection = selection, composition = null)
        lastAppliedSeq = maxOf(lastAppliedSeq, editSeq)
        localSeq = maxOf(localSeq, editSeq)
        deferredReplacement = null
    }

    companion object {
        fun clampSelection(value: TextFieldValue): TextFieldValue {
            val len = value.text.length
            val start = value.selection.start.coerceIn(0, len)
            val end = value.selection.end.coerceIn(0, len)
            val comp = value.composition?.let { range ->
                TextRange(range.start.coerceIn(0, len), range.end.coerceIn(0, len))
            }
            return if (start == value.selection.start && end == value.selection.end && comp == value.composition) {
                value
            } else {
                value.copy(selection = TextRange(start, end), composition = comp)
            }
        }
    }
}

internal object TextInputBinding : ComponentBinding<TextInputProps> {
    override val codec = TextInputCodec
    override val id = "@perigee/material-text-input"
    override val design = BuiltinsPlatformPlugin.DESIGN
    override val behaviors = listOf("accessible_name", "disabled", "editable", "focus", "ime", "keyboard")

    private val editors = ConcurrentHashMap<Long, TextInputEditorState>()
    private val reportedSizes = ConcurrentHashMap<Long, Pair<Long?, IntSize>>()

    internal fun stateFor(node: NodeScope<TextInputProps>): TextInputEditorState =
        editors.computeIfAbsent(node.id) { TextInputEditorState(node.props.value, node.props.editSeq) }

    override fun connect(node: NodeScope<TextInputProps>) {
        editors.putIfAbsent(node.id, TextInputEditorState(node.props.value, node.props.editSeq))
    }

    override fun reset(node: NodeScope<TextInputProps>) {
        stateFor(node).reset(node.props.value, node.props.editSeq)
        reportedSizes.remove(node.id)
    }

    override fun disconnect(node: NodeScope<TextInputProps>) {
        editors.remove(node.id)
        reportedSizes.remove(node.id)
    }

    @Composable
    override fun Render(node: NodeScope<TextInputProps>, modifier: Modifier) {
        val props = node.props
        val emitter = node.emitter
        val theme = LocalTheme.current
        val editor = stateFor(node)

        LaunchedEffect(node.id, props.value, props.editSeq) {
            editor.applyProgrammatic(props.value, props.editSeq)
        }

        val ink = theme.resolve(ColorRole.Surface, ColorPart.Ink)
        val accent = theme.resolve(ColorRole.Accent, ColorPart.Fill)
        val measured = modifier.onSizeChanged { size ->
            if (size.width > 0 && size.height > 0) {
                val rev = node.measureRev
                val prev = reportedSizes[node.id]
                if (prev == null || prev.first != rev || prev.second != size) {
                    reportedSizes[node.id] = rev to size
                    node.reportSize(size.width, size.height)
                }
            }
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
            keyboardOptions = KeyboardOptions(
                imeAction = if (props.multiline) ImeAction.Default else ImeAction.Done,
            ),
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
        val heightPx = viewportHeightPx.coerceAtLeast(0)
        val prevTop = lastTopPx
        val prevHeight = lastHeightPx
        val prevTime = lastTimeMs
        if (prevTop != null && prevHeight == heightPx && abs(topPx - prevTop) < minDeltaPx) {
            return null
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

internal object ListBinding : ComponentBinding<ListProps> {
    override val codec = ListCodec
    override val id = "@perigee/compose-list"
    override val design = BuiltinsPlatformPlugin.DESIGN
    override val behaviors = listOf("scroll", "virtualized")

    @Composable
    override fun Render(node: NodeScope<ListProps>, modifier: Modifier) {
        val props = node.props
        val emitter = node.emitter
        val children = node.node.look.children
        val density = LocalDensity.current
        val listState = rememberLazyListState()
        val throttle = remember(node.id) { ViewportThrottle() }

        LaunchedEffect(node.id, listState, props.axis, props.estimatedRowHeight, emitter) {
            if (!emitter.handles(ListCodec.ON_VIEWPORT)) return@LaunchedEffect
            snapshotFlow {
                val viewport = listState.layoutInfo.viewportSize
                val extent = if (props.axis == ListAxis.Horizontal) viewport.width else viewport.height
                Triple(listState.firstVisibleItemIndex, listState.firstVisibleItemScrollOffset, extent)
            }.collect { (index, offset, extent) ->
                val estimatedPx = props.estimatedRowHeight * density.density.toDouble()
                val sample = throttle.sample(
                    firstVisibleIndex = index,
                    firstVisibleOffsetPx = offset,
                    estimatedRowHeightPx = estimatedPx,
                    viewportHeightPx = extent,
                    nowMs = System.currentTimeMillis(),
                )
                if (sample != null) {
                    emitter.emit(ListCodec.onViewport(sample.topPx, sample.heightPx, sample.velocity))
                }
            }
        }

        when (props.axis) {
            ListAxis.Vertical -> LazyColumn(state = listState, modifier = modifier) {
                items(children, key = { it.id }) { child ->
                    val rect = child.place.rect
                    Box(
                        Modifier.requiredSize(
                            width = with(density) { rect.width.toDp() },
                            height = with(density) { rect.height.toDp() },
                        ),
                    ) {
                        Draw(child)
                    }
                }
            }
            ListAxis.Horizontal -> LazyRow(state = listState, modifier = modifier) {
                items(children, key = { it.id }) { child ->
                    val rect = child.place.rect
                    Box(
                        Modifier.requiredSize(
                            width = with(density) { rect.width.toDp() },
                            height = with(density) { rect.height.toDp() },
                        ),
                    ) {
                        Draw(child)
                    }
                }
            }
        }
    }
}
