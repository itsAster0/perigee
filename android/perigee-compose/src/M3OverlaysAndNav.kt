package dev.perigee.builtins

import android.app.DatePickerDialog
import android.app.TimePickerDialog
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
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
import dev.perigee.compose.Children
import dev.perigee.compose.ComponentBinding
import dev.perigee.compose.LocalTheme
import dev.perigee.compose.NodeScope
import java.util.Calendar
import java.util.Locale
import kotlinx.coroutines.delay

private val SEARCH_BAR_METRICS = ControlMetrics(Edges(0f, 0f, 0f, 0f), 200f, 56f)
private val PICKER_METRICS = ControlMetrics(Edges(0f, 0f, 0f, 0f), 180f, 48f)
private val NAV_RAIL_COLLAPSED_METRICS = ControlMetrics(Edges(80f, 0f, 0f, 0f), 80f, 0f)
private val NAV_RAIL_EXPANDED_METRICS = ControlMetrics(Edges(220f, 0f, 0f, 0f), 220f, 0f)

private fun splitDelimited(raw: String): List<String> {
    if (raw.isBlank()) return emptyList()
    val delimiter = if ('|' in raw) '|' else ','
    return raw.split(delimiter).map { it.trim() }.filter { it.isNotEmpty() }
}

private fun splitDelimitedPreserveEmpty(raw: String): List<String> {
    if (raw.isEmpty()) return emptyList()
    val delimiter = if ('|' in raw) '|' else ','
    return raw.split(delimiter).map { it.trim() }
}

internal object DialogBinding : ComponentBinding<DialogProps> {
    override val codec = DialogCodec
    override val id = "@perigee/material-dialog"
    override val design = BuiltinsPlatformPlugin.DESIGN
    override val behaviors = listOf("dialog", "modal")

    @Composable
    override fun Render(node: NodeScope<DialogProps>, modifier: Modifier) {
        val props = node.props
        if (!props.open) return
        val theme = LocalTheme.current
        Box(
            modifier = modifier
                .fillMaxSize()
                .background(Color(0x7A000000))
                .clickable {
                    if (props.canDismiss) node.emitter.emit(DialogCodec.onDismiss())
                    else node.emitter.emit(DialogCodec.onBackBlocked())
                },
            contentAlignment = Alignment.Center,
        ) {
            Surface(
                shape = RoundedCornerShape(28.dp),
                color = theme.resolve(ColorRole.SurfaceHigh, ColorPart.Fill),
                shadowElevation = 6.dp,
                modifier = Modifier
                    .padding(24.dp)
                    .clickable(enabled = false) {},
            ) {
                Column(modifier = Modifier.padding(24.dp)) {
                    if (props.title.isNotEmpty()) {
                        Text(
                            text = props.title,
                            color = theme.resolve(ColorRole.Surface, ColorPart.Ink),
                            fontSize = 22.sp,
                            fontWeight = FontWeight.Medium,
                        )
                        Spacer(modifier = Modifier.height(12.dp))
                    }
                    Children(node, Modifier.fillMaxWidth())
                }
            }
        }
    }
}

internal object SnackbarBinding : ComponentBinding<SnackbarProps> {
    override val codec = SnackbarCodec
    override val id = "@perigee/material-snackbar"
    override val design = BuiltinsPlatformPlugin.DESIGN
    override val behaviors = listOf("overlay", "snackbar")

    @Composable
    override fun Render(node: NodeScope<SnackbarProps>, modifier: Modifier) {
        val props = node.props
        if (!props.open) return
        val theme = LocalTheme.current
        LaunchedEffect(props.open, props.message, props.durationMs) {
            if (props.durationMs > 0) {
                delay(props.durationMs.toLong())
                node.emitter.emit(SnackbarCodec.onDismiss())
            }
        }
        Box(
            modifier = modifier
                .fillMaxSize()
                .padding(16.dp),
            contentAlignment = Alignment.BottomCenter,
        ) {
            Surface(
                shape = RoundedCornerShape(12.dp),
                color = theme.resolve(ColorRole.Surface, ColorPart.Ink),
                shadowElevation = 6.dp,
            ) {
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(horizontal = 16.dp, vertical = 12.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.SpaceBetween,
                ) {
                    Text(
                        text = props.message,
                        color = theme.resolve(ColorRole.Surface, ColorPart.Fill),
                        fontSize = 14.sp,
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.weight(1f),
                    )
                    if (props.actionLabel.isNotEmpty()) {
                        Spacer(modifier = Modifier.width(12.dp))
                        Text(
                            text = props.actionLabel,
                            color = theme.resolve(ColorRole.Accent, ColorPart.Fill),
                            fontSize = 14.sp,
                            fontWeight = FontWeight.SemiBold,
                            modifier = Modifier.clickable {
                                node.emitter.emit(SnackbarCodec.onAction())
                            },
                        )
                    }
                }
            }
        }
    }
}

internal object SearchBarBinding : ComponentBinding<SearchBarProps> {
    override val codec = SearchBarCodec
    override val id = "@perigee/material-search-bar"
    override val design = BuiltinsPlatformPlugin.DESIGN
    override val behaviors = listOf("accessible_name", "disabled", "editable", "focus", "ime", "keyboard")
    override val metrics = mapOf("search_bar" to SEARCH_BAR_METRICS)

    @Composable
    override fun Render(node: NodeScope<SearchBarProps>, modifier: Modifier) {
        val props = node.props
        val theme = LocalTheme.current
        var text by remember(node.id) { mutableStateOf(props.value) }
        var seq by remember(node.id) { mutableIntStateOf(props.editSeq) }
        if (props.editSeq >= seq) {
            seq = props.editSeq
            if (text != props.value) text = props.value
        }
        val bg = theme.resolve(ColorRole.SurfaceHigh, ColorPart.Fill)
        val ink = theme.resolve(ColorRole.Surface, ColorPart.Ink)
        Row(
            modifier = modifier
                .clip(CircleShape)
                .background(bg)
                .padding(horizontal = 16.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(text = "⌕", color = ink.copy(alpha = 0.7f), fontSize = 18.sp)
            Spacer(modifier = Modifier.width(10.dp))
            Box(modifier = Modifier.weight(1f)) {
                if (text.isEmpty() && props.placeholder.isNotEmpty()) {
                    Text(
                        text = props.placeholder,
                        color = ink.copy(alpha = 0.55f),
                        fontSize = 16.sp,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
                BasicTextField(
                    value = text,
                    onValueChange = { next ->
                        text = next
                        seq += 1
                        node.emitter.emit(SearchBarCodec.onEdit(next, seq))
                    },
                    enabled = !props.disabled,
                    singleLine = true,
                    textStyle = TextStyle(color = ink, fontSize = 16.sp),
                    cursorBrush = SolidColor(theme.resolve(ColorRole.Accent, ColorPart.Fill)),
                    keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
                    keyboardActions = KeyboardActions(
                        onSearch = { node.emitter.emit(SearchBarCodec.onSubmit(text)) },
                    ),
                    modifier = Modifier.fillMaxWidth(),
                )
            }
            if (text.isNotEmpty() && !props.disabled) {
                Text(
                    text = "×",
                    color = ink.copy(alpha = 0.7f),
                    fontSize = 18.sp,
                    modifier = Modifier
                        .padding(start = 8.dp)
                        .clickable {
                            text = ""
                            seq += 1
                            node.emitter.emit(SearchBarCodec.onEdit("", seq))
                            node.emitter.emit(SearchBarCodec.onClear())
                        },
                )
            }
        }
    }
}

internal object MenuBinding : ComponentBinding<MenuProps> {
    override val codec = MenuCodec
    override val id = "@perigee/material-menu"
    override val design = BuiltinsPlatformPlugin.DESIGN
    override val behaviors = listOf("menu", "modal")

    @Composable
    override fun Render(node: NodeScope<MenuProps>, modifier: Modifier) {
        val props = node.props
        // An item that is only `-` starts a new group; indices count it, so they match `icons`.
        val items = splitDelimited(props.items)
        if (!props.open || items.none { it != "-" }) return
        val theme = LocalTheme.current
        Box(
            modifier = modifier
                .fillMaxSize()
                .background(Color(0x52000000))
                .clickable { node.emitter.emit(MenuCodec.onDismiss()) },
            contentAlignment = Alignment.Center,
        ) {
            Surface(
                shape = RoundedCornerShape(16.dp),
                color = theme.resolve(ColorRole.SurfaceContainer, ColorPart.Fill),
                shadowElevation = 3.dp,
                modifier = Modifier
                    .width(240.dp)
                    .clickable(enabled = false) {},
            ) {
                Column(modifier = Modifier.padding(vertical = 8.dp)) {
                    items.forEachIndexed { idx, label ->
                        if (label == "-") {
                            if (idx > 0 && idx < items.lastIndex) {
                                Box(
                                    Modifier
                                        .fillMaxWidth()
                                        .padding(vertical = 8.dp)
                                        .height(1.dp)
                                        .background(theme.resolve(ColorRole.Outline, ColorPart.Fill).copy(alpha = 0.4f)),
                                )
                            }
                            return@forEachIndexed
                        }
                        val isSelected = label == props.selected && props.selected.isNotEmpty()
                        val rowBg = if (isSelected) theme.resolve(ColorRole.Secondary, ColorPart.Fill) else Color.Transparent
                        val rowInk = if (isSelected) theme.resolve(ColorRole.Secondary, ColorPart.Ink) else theme.resolve(ColorRole.Surface, ColorPart.Ink)
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .padding(horizontal = 8.dp, vertical = 2.dp)
                                .clip(RoundedCornerShape(12.dp))
                                .background(rowBg)
                                .clickable { node.emitter.emit(MenuCodec.onSelect(label, idx)) }
                                .padding(horizontal = 12.dp, vertical = 12.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Text(
                                text = label,
                                color = rowInk,
                                fontSize = 15.sp,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                    }
                }
            }
        }
    }
}

internal object PickerBinding : ComponentBinding<PickerProps> {
    override val codec = PickerCodec
    override val id = "@perigee/material-picker"
    override val design = BuiltinsPlatformPlugin.DESIGN
    override val behaviors = listOf("accessible_name", "disabled", "focus", "keyboard", "picker")
    override val metrics = mapOf("picker" to PICKER_METRICS)

    @Composable
    override fun Render(node: NodeScope<PickerProps>, modifier: Modifier) {
        val props = node.props
        val theme = LocalTheme.current
        val context = LocalContext.current
        val bg = theme.resolve(ColorRole.SurfaceHigh, ColorPart.Fill)
        val ink = theme.resolve(ColorRole.Surface, ColorPart.Ink)
        val borderColor = theme.resolve(ColorRole.Outline, ColorPart.Fill)
        val display = props.value.ifEmpty { if (props.mode == PickerMode.Date) "Select date" else "Select time" }
        Row(
            modifier = modifier
                .clip(RoundedCornerShape(12.dp))
                .background(bg)
                .border(1.dp, borderColor, RoundedCornerShape(12.dp))
                .semantics {
                    role = Role.Button
                    if (props.label.isNotEmpty()) contentDescription = props.label
                }
                .clickable(enabled = !props.disabled) {
                    val cal = Calendar.getInstance()
                    if (props.mode == PickerMode.Date) {
                        val parts = props.value.split('-')
                        val y = parts.getOrNull(0)?.toIntOrNull() ?: cal.get(Calendar.YEAR)
                        val m = (parts.getOrNull(1)?.toIntOrNull()?.minus(1)) ?: cal.get(Calendar.MONTH)
                        val d = parts.getOrNull(2)?.toIntOrNull() ?: cal.get(Calendar.DAY_OF_MONTH)
                        DatePickerDialog(context, { _, year, month, day ->
                            node.emitter.emit(
                                PickerCodec.onChange(String.format(Locale.US, "%04d-%02d-%02d", year, month + 1, day)),
                            )
                        }, y, m, d).show()
                    } else {
                        val parts = props.value.split(':')
                        val h = parts.getOrNull(0)?.toIntOrNull() ?: cal.get(Calendar.HOUR_OF_DAY)
                        val min = parts.getOrNull(1)?.toIntOrNull() ?: cal.get(Calendar.MINUTE)
                        TimePickerDialog(context, { _, hour, minute ->
                            node.emitter.emit(
                                PickerCodec.onChange(String.format(Locale.US, "%02d:%02d", hour, minute)),
                            )
                        }, h, min, true).show()
                    }
                }
                .padding(horizontal = 14.dp, vertical = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.SpaceBetween,
        ) {
            Column(modifier = Modifier.weight(1f)) {
                if (props.label.isNotEmpty()) {
                    Text(text = props.label, color = ink.copy(alpha = 0.65f), fontSize = 11.sp, maxLines = 1)
                }
                Text(text = display, color = ink, fontSize = 15.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
            }
            Text(text = "⌄", color = ink.copy(alpha = 0.7f), fontSize = 14.sp)
        }
    }
}

internal object NavRailBinding : ComponentBinding<NavRailProps> {
    override val codec = NavRailCodec
    override val id = "@perigee/material-nav-rail"
    override val design = BuiltinsPlatformPlugin.DESIGN
    override val behaviors = listOf("nav_rail", "navigation")
    override val metrics = mapOf(
        "nav_rail.bar" to NAV_RAIL_COLLAPSED_METRICS,
        "nav_rail.bar.expanded" to NAV_RAIL_EXPANDED_METRICS,
    )

    @Composable
    override fun Render(node: NodeScope<NavRailProps>, modifier: Modifier) {
        val props = node.props
        val labels = splitDelimited(props.labels)
        val badges = splitDelimitedPreserveEmpty(props.badges)
        val selectedIndex = labels.indexOf(props.selected).let { if (it >= 0) it else 0 }
        val theme = LocalTheme.current
        val railWidth = if (props.expanded) 220.dp else 80.dp
        val accentFill = theme.resolve(ColorRole.Accent, ColorPart.Fill)
        val accentInk = theme.resolve(ColorRole.Accent, ColorPart.Ink)
        val surfaceInk = theme.resolve(ColorRole.Surface, ColorPart.Ink)
        Box(modifier = modifier) {
            Children(node, Modifier.fillMaxSize())
            if (labels.isNotEmpty()) {
                Column(
                    modifier = Modifier
                        .width(railWidth)
                        .fillMaxHeight()
                        .background(theme.resolve(ColorRole.SurfaceContainer, ColorPart.Fill))
                        .padding(vertical = 16.dp, horizontal = 10.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    labels.forEachIndexed { idx, label ->
                        val isSelected = idx == selectedIndex
                        val badge = badges.getOrNull(idx).orEmpty()
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .clip(CircleShape)
                                .background(if (isSelected) accentFill else Color.Transparent)
                                .semantics {
                                    role = Role.Tab
                                    selected = isSelected
                                }
                                .clickable { node.emitter.emit(NavRailCodec.onSelect(label)) }
                                .padding(horizontal = 12.dp, vertical = 10.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = if (props.expanded) Arrangement.SpaceBetween else Arrangement.Center,
                        ) {
                            Text(
                                text = label,
                                color = if (isSelected) accentInk else surfaceInk,
                                fontSize = if (props.expanded) 14.sp else 11.sp,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                            if (props.expanded && badge.isNotEmpty()) {
                                Text(
                                    text = badge,
                                    color = if (isSelected) accentInk else surfaceInk.copy(alpha = 0.7f),
                                    fontSize = 11.sp,
                                )
                            }
                        }
                    }
                }
            }
        }
    }
}
