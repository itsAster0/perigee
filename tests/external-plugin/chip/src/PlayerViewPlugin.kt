package dev.example.chips

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicText
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.graphics.ColorProducer
import androidx.compose.ui.unit.dp
import dev.example.chips.generated.PlayerViewCodec
import dev.example.chips.generated.PlayerViewProps
import dev.perigee.api.ColorPart
import dev.perigee.api.ColorRole
import dev.perigee.api.ControllerLeaseRegistry
import dev.perigee.api.HandleLease
import dev.perigee.api.handleKindHash
import dev.perigee.compose.ComponentBinding
import dev.perigee.compose.LocalTheme
import dev.perigee.compose.NodeScope
import dev.perigee.compose.PerigeePlugin
import dev.perigee.compose.PlatformRegistrar
import java.util.concurrent.atomic.AtomicInteger

public val PLAYER_KIND_HASH: Long = handleKindHash("@example/player", "session")

/**
 * Synthetic native media controller owned independently of any view attachment.
 *
 * View detach/rotation detaches views without destroying the controller; only explicit owner
 * cleanup or revocation calls [destroy].
 */
public class FakePlayerController(public val id: String) {
    private val lock = Any()
    private val views = LinkedHashSet<Pair<Long, Long>>()
    private var _playing = false
    private var _positionMs = 0L
    private var _commandCount = 0
    private var _destroyed = false
    private var _attachCount = 0
    private var _detachCount = 0

    public val playing: Boolean get() = synchronized(lock) { _playing }
    public val positionMs: Long get() = synchronized(lock) { _positionMs }
    public val commandCount: Int get() = synchronized(lock) { _commandCount }
    public val destroyed: Boolean get() = synchronized(lock) { _destroyed }
    public val attachCount: Int get() = synchronized(lock) { _attachCount }
    public val detachCount: Int get() = synchronized(lock) { _detachCount }
    public val attachedViewCount: Int get() = synchronized(lock) { views.size }

    public fun attachView(attachment: Long, nodeId: Long) {
        synchronized(lock) {
            check(!_destroyed) { "cannot attach view to destroyed controller $id" }
            if (views.add(attachment to nodeId)) {
                _attachCount++
            }
        }
    }

    public fun detachView(attachment: Long, nodeId: Long) {
        synchronized(lock) {
            if (views.remove(attachment to nodeId)) {
                _detachCount++
            }
        }
    }

    public fun play() {
        synchronized(lock) {
            check(!_destroyed) { "controller $id is destroyed" }
            check(views.isNotEmpty()) { "controller $id has no attached view" }
            _playing = true
            _commandCount++
        }
    }

    public fun seek(positionMs: Long) {
        synchronized(lock) {
            check(!_destroyed) { "controller $id is destroyed" }
            check(views.isNotEmpty()) { "controller $id has no attached view" }
            _positionMs = positionMs
            _commandCount++
        }
    }

    public fun destroy() {
        synchronized(lock) {
            _destroyed = true
            views.clear()
        }
    }
}

/**
 * External `@example/player-view` binding using only public `dev.perigee.api` and
 * `dev.perigee.compose` contracts.
 *
 * Acquires [FakePlayerController] exclusively via [ControllerLeaseRegistry.acquire] against
 * `node.attachment`, `node.id`, and [PLAYER_KIND_HASH]. Releases view leases on disconnect
 * without destroying the underlying controller, and rebinds cleanly on rotation.
 */
public class PlayerViewBinding(
    public val leases: ControllerLeaseRegistry = ControllerLeaseRegistry(),
) : ComponentBinding<PlayerViewProps> {
    private data class BoundView(
        val lease: HandleLease,
        val attachment: Long,
        val nodeId: Long,
        val controller: FakePlayerController,
    )

    private val lock = Any()
    private val boundByScope = HashMap<NodeScope<PlayerViewProps>, BoundView>()
    private val _rejectedLeases = AtomicInteger(0)
    private val _connectCount = AtomicInteger(0)
    private val _disconnectCount = AtomicInteger(0)

    override val codec = PlayerViewCodec
    override val id = ID
    override val design = "@perigee/material"
    override val behaviors = listOf("accessible_name")

    public val rejectedLeaseCount: Int get() = _rejectedLeases.get()
    public val connectCount: Int get() = _connectCount.get()
    public val disconnectCount: Int get() = _disconnectCount.get()
    public val boundViewCount: Int get() = synchronized(lock) { boundByScope.size }

    public fun boundController(nodeId: Long): FakePlayerController? = synchronized(lock) {
        boundByScope.values.firstOrNull { it.nodeId == nodeId }?.controller
    }

    public fun boundLease(nodeId: Long): HandleLease? = synchronized(lock) {
        boundByScope.values.firstOrNull { it.nodeId == nodeId }?.lease
    }

    override fun connect(node: NodeScope<PlayerViewProps>) {
        _connectCount.incrementAndGet()
        reconcile(node)
    }

    override fun reset(node: NodeScope<PlayerViewProps>) {
        reconcile(node)
    }

    override fun disconnect(node: NodeScope<PlayerViewProps>) {
        _disconnectCount.incrementAndGet()
        val previous = synchronized(lock) { boundByScope.remove(node) } ?: return
        previous.controller.detachView(previous.attachment, previous.nodeId)
        leases.releaseLease(previous.lease.leaseId)
    }

    private fun reconcile(node: NodeScope<PlayerViewProps>) {
        val nextLease = node.props.controller
        val attachment = node.attachment
        val previous = synchronized(lock) { boundByScope[node] }

        if (previous != null && previous.lease == nextLease && previous.attachment == attachment) {
            return
        }
        if (previous != null) {
            synchronized(lock) { boundByScope.remove(node) }
            previous.controller.detachView(previous.attachment, previous.nodeId)
            leases.releaseLease(previous.lease.leaseId)
        }
        if (nextLease == null) {
            return
        }
        val controller = leases.acquire(
            lease = nextLease,
            expectedAttachment = attachment,
            expectedNodeId = node.id,
            expectedKindHash = PLAYER_KIND_HASH,
            type = FakePlayerController::class.java,
        )
        if (controller == null) {
            _rejectedLeases.incrementAndGet()
            return
        }
        controller.attachView(attachment, node.id)
        synchronized(lock) {
            boundByScope[node] = BoundView(nextLease, attachment, node.id, controller)
        }
    }

    @Composable
    override fun Render(node: NodeScope<PlayerViewProps>, modifier: Modifier) {
        val theme = LocalTheme.current
        val props = node.props
        val measureRev = node.measureRev
        val controller = boundController(node.id)

        LaunchedEffect(node.attachment, props.controller) {
            reconcile(node)
        }

        LaunchedEffect(measureRev) {
            if (measureRev != null) {
                node.reportSize(DEFAULT_WIDTH_PX, DEFAULT_HEIGHT_PX)
            }
        }

        val statusText = buildString {
            append(props.label ?: "Player")
            if (controller != null) {
                append(if (controller.playing) " [playing]" else " [paused]")
            } else {
                append(" [unbound]")
            }
        }

        Box(
            modifier
                .clip(RoundedCornerShape(12.dp))
                .drawBehind { drawRect(theme.resolve(ColorRole.Surface, ColorPart.Fill)) }
                .padding(horizontal = 12.dp, vertical = 8.dp),
            contentAlignment = Alignment.Center,
        ) {
            BasicText(
                text = statusText,
                color = ColorProducer { theme.resolve(ColorRole.Surface, ColorPart.Ink) },
            )
        }
    }

    public companion object {
        public const val ID: String = "@example/material-player-view"
        private const val DEFAULT_WIDTH_PX: Int = 200
        private const val DEFAULT_HEIGHT_PX: Int = 96
    }
}

/** Standalone [PerigeePlugin] registering [PlayerViewBinding] for tests that mount it alone. */
public class PlayerViewPlugin(
    public val binding: PlayerViewBinding = PlayerViewBinding(),
) : PerigeePlugin {
    override val id: String = "@example/player-view-plugin"

    override fun register(registrar: PlatformRegistrar) {
        registrar.component(binding)
    }
}
