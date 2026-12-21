package dev.perigee.builtins

import android.content.Context
import android.content.ContextWrapper
import androidx.activity.OnBackPressedCallback
import androidx.activity.OnBackPressedDispatcherOwner
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.LargeTopAppBar
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.NavigationBar
import androidx.compose.material3.NavigationBarItem
import androidx.compose.material3.NavigationBarItemDefaults
import androidx.compose.material3.SheetValue
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.material3.rememberBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import dev.perigee.api.ColorPart
import dev.perigee.api.ColorRole
import dev.perigee.api.ControlMetrics
import dev.perigee.api.Edges
import dev.perigee.builtins.generated.ScreenCodec
import dev.perigee.builtins.generated.ScreenProps
import dev.perigee.builtins.generated.SheetCodec
import dev.perigee.builtins.generated.SheetDetent
import dev.perigee.builtins.generated.SheetProps
import dev.perigee.builtins.generated.StackCodec
import dev.perigee.builtins.generated.StackOnTransitionPhase
import dev.perigee.builtins.generated.StackProps
import dev.perigee.builtins.generated.TabsCodec
import dev.perigee.builtins.generated.TabsProps
import dev.perigee.compose.Children
import dev.perigee.compose.ComponentBinding
import dev.perigee.compose.Emitter
import dev.perigee.compose.LocalTheme
import dev.perigee.compose.NodeScope
import dev.perigee.compose.ProvidePerigeeModalContext
import dev.perigee.compose.RenderChild
import dev.perigee.compose.rememberPerigeeModalContext
import java.util.Collections
import java.util.WeakHashMap

/** Result of handling a back gesture on a navigation stack. */
internal sealed interface BackOutcome {
    data object Blocked : BackOutcome
    data class Committed(val token: Int) : BackOutcome
}

/**
 * Deterministic back and predictive-back transition coordinator for one [StackBinding] node.
 *
 * Checks `canDismiss` ahead of time: blocked dismissals emit `onBackBlocked`, while permitted
 * gestures emit balanced `begin` -> `commit` / `cancel` transition tokens.
 */
internal class StackBackController {
    private var nextToken: Int = 1
    var activeToken: Int? = null
        private set
    private var activeEmitter: Emitter? = null
    private var activeRouteKey: Pair<Long?, String?>? = null

    fun advancePast(token: Int) {
        if (token >= nextToken && token < Int.MAX_VALUE) {
            nextToken = token + 1
        }
    }

    fun syncRoute(
        activeNodeId: Long?,
        activeId: String?,
        canPredictBack: Boolean,
        emitter: Emitter,
    ): Int? {
        val nextKey = activeNodeId to activeId
        val changed = activeRouteKey != null && activeRouteKey != nextKey
        activeRouteKey = nextKey
        return if (!canPredictBack || changed) {
            cancelPredictiveBack(emitter)
        } else {
            null
        }
    }

    fun handleBack(canDismiss: Boolean, emitter: Emitter): BackOutcome {
        if (!canDismiss) {
            cancelPredictiveBack(emitter)
            emitter.emit(StackCodec.onBackBlocked())
            return BackOutcome.Blocked
        }
        val token = activeToken ?: allocateToken().also {
            emitter.emit(StackCodec.onTransition(it, StackOnTransitionPhase.Begin))
        }
        activeToken = null
        activeEmitter = null
        emitter.emit(StackCodec.onTransition(token, StackOnTransitionPhase.Commit))
        return BackOutcome.Committed(token)
    }

    fun beginPredictiveBack(canDismiss: Boolean, emitter: Emitter): Int? {
        if (!canDismiss) {
            cancelPredictiveBack(emitter)
            emitter.emit(StackCodec.onBackBlocked())
            return null
        }
        if (activeToken != null) {
            cancelPredictiveBack(emitter)
        }
        val token = allocateToken()
        activeToken = token
        activeEmitter = emitter
        emitter.emit(StackCodec.onTransition(token, StackOnTransitionPhase.Begin))
        return token
    }

    fun commitPredictiveBack(emitter: Emitter): Int? {
        val token = activeToken ?: return null
        activeToken = null
        activeEmitter = null
        emitter.emit(StackCodec.onTransition(token, StackOnTransitionPhase.Commit))
        return token
    }

    fun cancelPredictiveBack(emitter: Emitter? = null): Int? {
        val token = activeToken ?: return null
        val target = emitter ?: activeEmitter
        activeToken = null
        activeEmitter = null
        target?.emit(StackCodec.onTransition(token, StackOnTransitionPhase.Cancel))
        return token
    }

    fun reset(emitter: Emitter? = null) {
        cancelPredictiveBack(emitter)
        activeToken = null
        activeEmitter = null
        activeRouteKey = null
    }

    private fun allocateToken(): Int = nextToken++
}

internal fun activeStackChild(children: List<NodeScope<*>>, activeId: String?): NodeScope<*>? {
    if (children.isEmpty()) return null
    if (!activeId.isNullOrEmpty()) {
        children.firstOrNull { (it.props as? ScreenProps)?.routeId == activeId }?.let { return it }
    }
    return children.last()
}

internal fun effectiveStackCanDismiss(stackProps: StackProps, activeChild: NodeScope<*>?): Boolean {
    val childDismissible = (activeChild?.props as? ScreenProps)?.canDismiss ?: true
    return stackProps.canDismiss && childDismissible
}

private fun Context.findBackDispatcherOwner(): OnBackPressedDispatcherOwner? {
    var current: Context? = this
    while (current != null) {
        if (current is OnBackPressedDispatcherOwner) return current
        current = (current as? ContextWrapper)?.baseContext
    }
    return null
}

@Composable
private fun SystemBackHandler(
    enabled: Boolean,
    onBack: () -> Unit,
    onBackStarted: (() -> Unit)? = null,
    onBackCancelled: (() -> Unit)? = null,
) {
    val owner = LocalContext.current.findBackDispatcherOwner() ?: return
    val currentOnBack by rememberUpdatedState(onBack)
    val currentOnStart by rememberUpdatedState(onBackStarted)
    val currentOnCancel by rememberUpdatedState(onBackCancelled)
    val callback = remember {
        object : OnBackPressedCallback(enabled) {
            override fun handleOnBackStarted(backEvent: androidx.activity.BackEventCompat) {
                currentOnStart?.invoke()
            }

            override fun handleOnBackPressed() {
                currentOnBack()
            }

            override fun handleOnBackCancelled() {
                currentOnCancel?.invoke()
            }
        }
    }
    SideEffect {
        callback.isEnabled = enabled
    }
    DisposableEffect(owner, callback) {
        owner.onBackPressedDispatcher.addCallback(callback)
        onDispose {
            callback.remove()
            currentOnCancel?.invoke()
        }
    }
}

internal object StackBinding : ComponentBinding<StackProps> {
    override val codec = StackCodec
    override val id = "@perigee/material-stack"
    override val design = BuiltinsPlatformPlugin.DESIGN
    override val behaviors = listOf("navigation", "predictive_back")

    private val controllers = Collections.synchronizedMap(
        WeakHashMap<NodeScope<StackProps>, StackBackController>(),
    )

    internal fun controllerFor(node: NodeScope<StackProps>): StackBackController =
        synchronized(controllers) {
            controllers.getOrPut(node) { StackBackController() }
        }

    override fun connect(node: NodeScope<StackProps>) {
        val controller = controllerFor(node)
        val pending = node.props.pendingToken
        if (pending > 0) {
            controller.advancePast(pending)
            if (controller.activeToken == null) {
                node.emitter.emit(StackCodec.onTransition(pending, StackOnTransitionPhase.Cancel))
            }
        }
    }

    override fun reset(node: NodeScope<StackProps>) {
        val controller = synchronized(controllers) { controllers[node] }
        controller?.reset(node.emitter)
    }

    override fun disconnect(node: NodeScope<StackProps>) {
        val controller = synchronized(controllers) { controllers.remove(node) }
        controller?.cancelPredictiveBack(node.emitter)
    }

    @Composable
    override fun Render(node: NodeScope<StackProps>, modifier: Modifier) {
        val props = node.props
        val emitter = node.emitter
        val currentEmitter by rememberUpdatedState(emitter)
        val children = node.children
        val active = activeStackChild(children, props.activeId)
        val canDismiss = effectiveStackCanDismiss(props, active)
        val controller = controllerFor(node)
        val handlesBack = emitter.handles(StackCodec.ON_BACK_BLOCKED) ||
            emitter.handles(StackCodec.ON_TRANSITION) ||
            (active?.emitter?.handles(ScreenCodec.ON_BACK_BLOCKED) == true)
        val canPredictBack = handlesBack && children.size > 1 && canDismiss

        DisposableEffect(node, canPredictBack, active?.id, props.activeId) {
            controller.syncRoute(active?.id, props.activeId, canPredictBack, currentEmitter)
            onDispose {
                controller.cancelPredictiveBack(currentEmitter)
            }
        }

        SystemBackHandler(
            enabled = handlesBack && (children.size > 1 || !canDismiss),
            onBackStarted = {
                if (canDismiss) {
                    controller.beginPredictiveBack(true, currentEmitter)
                }
            },
            onBack = {
                if (!canDismiss) {
                    active?.let { screen ->
                        val screenProps = screen.props as? ScreenProps
                        if (screenProps?.canDismiss == false) {
                            screen.emitter.emit(ScreenCodec.onBackBlocked())
                        }
                    }
                    controller.handleBack(false, currentEmitter)
                } else {
                    controller.handleBack(true, currentEmitter)
                }
            },
            onBackCancelled = {
                controller.cancelPredictiveBack(currentEmitter)
            },
        )

        if (active != null && children.size > 1) {
            Box(modifier) { RenderChild(active) }
        } else {
            Children(node, modifier)
        }
    }
}

internal const val TOP_BAR_HEIGHT_DP: Float = 64f
internal const val LARGE_TOP_BAR_HEIGHT_DP: Float = 152f
internal const val TAB_BAR_HEIGHT_DP: Float = 80f

internal val SCREEN_TOP_BAR_METRICS = ControlMetrics(
    inset = Edges(0f, TOP_BAR_HEIGHT_DP, 0f, 0f),
    minWidth = 0f,
    minHeight = TOP_BAR_HEIGHT_DP,
)

internal val SCREEN_LARGE_TOP_BAR_METRICS = ControlMetrics(
    inset = Edges(0f, LARGE_TOP_BAR_HEIGHT_DP, 0f, 0f),
    minWidth = 0f,
    minHeight = LARGE_TOP_BAR_HEIGHT_DP,
)

internal val TABS_BAR_METRICS = ControlMetrics(
    inset = Edges(0f, 0f, 0f, TAB_BAR_HEIGHT_DP),
    minWidth = 0f,
    minHeight = TAB_BAR_HEIGHT_DP,
)

internal fun screenBarHeightDp(props: ScreenProps): Float = when {
    props.title.isBlank() -> 0f
    props.largeTitle -> LARGE_TOP_BAR_HEIGHT_DP
    else -> TOP_BAR_HEIGHT_DP
}

internal fun tabsBarHeightDp(props: TabsProps): Float =
    if (parseTabLabels(props.labels).isEmpty()) 0f else TAB_BAR_HEIGHT_DP

internal object ScreenBinding : ComponentBinding<ScreenProps> {
    override val codec = ScreenCodec
    override val id = "@perigee/material-screen"
    override val design = BuiltinsPlatformPlugin.DESIGN
    override val behaviors = listOf("navigation", "top_bar")
    override val metrics = mapOf(
        "screen.bar" to SCREEN_TOP_BAR_METRICS,
        "screen.bar.large_title" to SCREEN_LARGE_TOP_BAR_METRICS,
    )

    @OptIn(ExperimentalMaterial3Api::class)
    @Composable
    override fun Render(node: NodeScope<ScreenProps>, modifier: Modifier) {
        val props = node.props
        val theme = LocalTheme.current
        val barHeight = screenBarHeightDp(props)
        if (barHeight <= 0f) {
            Children(node, modifier)
            return
        }
        val surface = theme.resolve(ColorRole.Surface, ColorPart.Fill)
        val ink = theme.resolve(ColorRole.Surface, ColorPart.Ink)
        val colors = TopAppBarDefaults.topAppBarColors(
            containerColor = surface,
            titleContentColor = ink,
        )
        Box(modifier) {
            // Children already carry Rust-resolved rects offset below the top bar chrome.
            Children(node, Modifier.fillMaxSize())
            val barModifier = Modifier
                .align(Alignment.TopStart)
                .fillMaxWidth()
                .height(barHeight.dp)
            val titleContent: @Composable () -> Unit = {
                if (props.subtitle.isBlank()) {
                    Text(props.title)
                } else {
                    androidx.compose.foundation.layout.Column {
                        Text(props.title)
                        Text(
                            text = props.subtitle,
                            color = ink.copy(alpha = 0.72f),
                            fontSize = 13.sp,
                        )
                    }
                }
            }
            if (props.largeTitle) {
                LargeTopAppBar(
                    title = titleContent,
                    modifier = barModifier,
                    windowInsets = WindowInsets(0, 0, 0, 0),
                    colors = colors,
                )
            } else {
                TopAppBar(
                    title = titleContent,
                    modifier = barModifier,
                    windowInsets = WindowInsets(0, 0, 0, 0),
                    colors = colors,
                )
            }
        }
    }
}

internal fun parseTabLabels(labels: String): List<String> {
    if (labels.isBlank()) return emptyList()
    val delimiter = if ('|' in labels) '|' else ','
    return labels.split(delimiter).map(String::trim).filter(String::isNotEmpty)
}

internal object TabsBinding : ComponentBinding<TabsProps> {
    override val codec = TabsCodec
    override val id = "@perigee/material-tabs"
    override val design = BuiltinsPlatformPlugin.DESIGN
    override val behaviors = listOf("navigation", "tabs")
    override val metrics = mapOf("tabs.bar" to TABS_BAR_METRICS)

    @Composable
    override fun Render(node: NodeScope<TabsProps>, modifier: Modifier) {
        val props = node.props
        val emitter = node.emitter
        val theme = LocalTheme.current
        val tabs = remember(props.labels) { parseTabLabels(props.labels) }
        if (tabs.isEmpty()) {
            Children(node, modifier)
            return
        }
        val surface = theme.resolve(ColorRole.Surface, ColorPart.Fill)
        val ink = theme.resolve(ColorRole.Surface, ColorPart.Ink)
        val accent = theme.resolve(ColorRole.Accent, ColorPart.Fill)
        val accentInk = theme.resolve(ColorRole.Accent, ColorPart.Ink)

        Box(modifier) {
            // Keep Children in a stable slot so toggling barVisible never unmounts content or resets scroll state.
            Children(node, Modifier.fillMaxSize())
            if (props.barVisible) {
                NavigationBar(
                    modifier = Modifier
                        .align(Alignment.BottomStart)
                        .fillMaxWidth()
                        .height(TAB_BAR_HEIGHT_DP.dp),
                    containerColor = surface,
                    contentColor = ink,
                    windowInsets = WindowInsets(0, 0, 0, 0),
                ) {
                    for (tab in tabs) {
                        val isSelected = tab == props.selected
                        NavigationBarItem(
                            selected = isSelected,
                            onClick = { emitter.emit(TabsCodec.onSelect(tab)) },
                            icon = {},
                            label = { Text(tab) },
                            colors = NavigationBarItemDefaults.colors(
                                selectedTextColor = accent,
                                unselectedTextColor = ink,
                                indicatorColor = accent.copy(alpha = 0.16f),
                                selectedIconColor = accentInk,
                                unselectedIconColor = ink,
                            ),
                        )
                    }
                }
            }
        }
    }
}

/** Handles a sheet dismiss request, checking [canDismiss] before emitting dismiss or back-blocked. */
internal fun handleSheetDismissAttempt(canDismiss: Boolean, emitter: Emitter): Boolean {
    return if (canDismiss) {
        emitter.emit(SheetCodec.onDismiss())
        true
    } else {
        emitter.emit(SheetCodec.onBackBlocked())
        false
    }
}

/** Evaluates a sheet state transition against the current dismissibility and detent rules. */
@OptIn(ExperimentalMaterial3Api::class)
internal fun confirmSheetValueChange(
    target: SheetValue,
    canDismiss: Boolean,
    skipPartial: Boolean,
    emitter: Emitter,
): Boolean = when {
    target == SheetValue.Hidden && !canDismiss -> {
        emitter.emit(SheetCodec.onBackBlocked())
        false
    }
    target == SheetValue.PartiallyExpanded && skipPartial -> false
    else -> true
}

internal object SheetBinding : ComponentBinding<SheetProps> {
    override val codec = SheetCodec
    override val id = "@perigee/material-sheet"
    override val design = BuiltinsPlatformPlugin.DESIGN
    override val behaviors = listOf("modal", "sheet")

    @OptIn(ExperimentalMaterial3Api::class)
    @Composable
    override fun Render(node: NodeScope<SheetProps>, modifier: Modifier) {
        val props = node.props
        val emitter = node.emitter
        // Capture logical theme and text environment so the modal window inherits nested overrides.
        val currentTheme = LocalTheme.current
        val modalContext = rememberPerigeeModalContext()

        Box(modifier)

        if (props.open) {
            val skipPartial = props.detent == SheetDetent.Large || props.detent == SheetDetent.Fit
            val currentCanDismiss by rememberUpdatedState(props.canDismiss)
            val currentSkipPartial by rememberUpdatedState(skipPartial)
            val currentEmitter by rememberUpdatedState(emitter)
            val sheetState = rememberBottomSheetState(
                initialValue = SheetValue.Hidden,
                confirmValueChange = { target ->
                    confirmSheetValueChange(target, currentCanDismiss, currentSkipPartial, currentEmitter)
                },
            )
            ModalBottomSheet(
                onDismissRequest = { handleSheetDismissAttempt(currentCanDismiss, currentEmitter) },
                sheetState = sheetState,
                containerColor = currentTheme.resolve(ColorRole.Surface, ColorPart.Fill),
                contentColor = currentTheme.resolve(ColorRole.Surface, ColorPart.Ink),
            ) {
                ProvidePerigeeModalContext(modalContext) {
                    Children(node, Modifier.fillMaxWidth())
                }
            }
        }
    }
}
