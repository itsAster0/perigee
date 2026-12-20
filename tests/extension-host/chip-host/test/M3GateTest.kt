package dev.example.chiphost

import dev.example.chips.ChipNativePlugin
import dev.example.chips.ChipPlugin
import dev.example.chips.FakePlayerController
import dev.example.chips.PLAYER_KIND_HASH
import dev.example.chips.PlayerViewBinding
import dev.example.chips.generated.PlayerViewProps
import dev.perigee.api.*
import dev.perigee.builtins.BuiltinsPlatformPlugin
import dev.perigee.compose.PlatformRegistry
import dev.perigee.compose.SurfaceReplay
import java.util.concurrent.atomic.AtomicInteger
import kotlin.test.*

/**
 * End-to-end M3 Android gate suite using only public `dev.perigee.api` and `dev.perigee.compose`
 * contracts (`HandleLease`, `handleKindHash`, `ControllerLeaseRegistry`, `NodeScope.attachment`,
 * `PermissionChecker`, `NativeIntegrationHost`, and `SurfaceReplay`).
 */
class M3GateTest {
    @Test
    fun playerViewBindingAuthorizationRejectionRotationAndOwnerCleanup() {
        val leaseRegistry = ControllerLeaseRegistry()
        val playerBinding = PlayerViewBinding(leaseRegistry)
        val registry = PlatformRegistry(
            listOf(
                ChipPlugin(playerBinding),
                BuiltinsPlatformPlugin(),
            ),
        )
        val choices = listOf(
            ComponentChoice("@perigee/view", "@perigee/compose-view"),
            ComponentChoice("@example/player-view", PlayerViewBinding.ID),
        )
        val mount = MountId(1, 1)
        val engine = M3GateEngine(choices)
        val rect = PxRect(0, 0, 200, 96)

        val controller = FakePlayerController("player-1")

        // 1. Attach #1 and present an UNAUTHORIZED (unregistered) HandleLease -> rejected!
        val replay1 = SurfaceReplay(engine, registry, mount)
        replay1.attach(m3Environment())
        val target1 = Target(1, 1, 1)
        val bogusLease = HandleLease(
            leaseId = 999L,
            attachment = 1L,
            kindHash = PLAYER_KIND_HASH,
            generation = 1L,
        )
        replay1.deliver(
            ToRenderer.Snapshot(
                target = target1,
                revision = 1L,
                environment = 1L,
                nodes = listOf(
                    NodeRecord(1L, kind = 1, parent = null, props = emptyMap(), binding = Binding.None, rect = rect, content = null),
                    NodeRecord(
                        id = 2L,
                        kind = 2,
                        parent = 1L,
                        props = mapOf(
                            1 to PropValue.Handle(bogusLease),
                            2 to PropValue.Str("Main"),
                        ),
                        binding = Binding(generation = 1, events = 0),
                        rect = rect,
                        content = null,
                        measureRev = 1L,
                    ),
                ),
            ),
        )
        assertNull(playerBinding.boundController(2L), "unregistered lease must not bind controller")
        assertEquals(1, playerBinding.rejectedLeaseCount)
        assertEquals(0, controller.attachedViewCount)

        // 2. Wrong-attachment, wrong-node, and wrong-kind leases must all be rejected.
        val wrongAttachmentLease = HandleLease(20L, attachment = 2L, kindHash = PLAYER_KIND_HASH, generation = 1L)
        leaseRegistry.authorize(wrongAttachmentLease, nodeId = 2L, controller = controller)
        replay1.deliver(
            ToRenderer.Batch(
                target = target1,
                base = 1L,
                revision = 2L,
                environment = 1L,
                ops = listOf(
                    Op.Set(2L, mapOf(1 to PropValue.Handle(wrongAttachmentLease))),
                    Op.Bind(2L, Binding(generation = 2, events = 0)),
                ),
            ),
        )
        assertNull(playerBinding.boundController(2L), "wrong-attachment lease must be rejected")
        assertEquals(2, playerBinding.rejectedLeaseCount)
        leaseRegistry.releaseLease(wrongAttachmentLease.leaseId)

        val wrongNodeLease = HandleLease(21L, attachment = 1L, kindHash = PLAYER_KIND_HASH, generation = 1L)
        leaseRegistry.authorize(wrongNodeLease, nodeId = 77L, controller = controller)
        replay1.deliver(
            ToRenderer.Batch(
                target = target1,
                base = 2L,
                revision = 3L,
                environment = 1L,
                ops = listOf(
                    Op.Set(2L, mapOf(1 to PropValue.Handle(wrongNodeLease))),
                    Op.Bind(2L, Binding(generation = 3, events = 0)),
                ),
            ),
        )
        assertNull(playerBinding.boundController(2L), "wrong-node lease must be rejected")
        assertEquals(3, playerBinding.rejectedLeaseCount)
        leaseRegistry.releaseLease(wrongNodeLease.leaseId)

        val wrongKindLease = HandleLease(
            leaseId = 22L,
            attachment = 1L,
            kindHash = handleKindHash("@example/other", "session"),
            generation = 1L,
        )
        leaseRegistry.authorize(wrongKindLease, nodeId = 2L, controller = controller)
        replay1.deliver(
            ToRenderer.Batch(
                target = target1,
                base = 3L,
                revision = 4L,
                environment = 1L,
                ops = listOf(
                    Op.Set(2L, mapOf(1 to PropValue.Handle(wrongKindLease))),
                    Op.Bind(2L, Binding(generation = 4, events = 0)),
                ),
            ),
        )
        assertNull(playerBinding.boundController(2L), "wrong-kind lease must be rejected")
        assertEquals(4, playerBinding.rejectedLeaseCount)
        leaseRegistry.releaseLease(wrongKindLease.leaseId)

        // 3. Valid provider-authorized lease on attachment 1 binds the controller cleanly.
        val lease1 = HandleLease(leaseId = 100L, attachment = 1L, kindHash = PLAYER_KIND_HASH, generation = 1L)
        leaseRegistry.authorize(lease1, nodeId = 2L, controller = controller)
        replay1.deliver(
            ToRenderer.Batch(
                target = target1,
                base = 4L,
                revision = 5L,
                environment = 1L,
                ops = listOf(
                    Op.Set(2L, mapOf(1 to PropValue.Handle(lease1))),
                    Op.Bind(2L, Binding(generation = 5, events = 0)),
                ),
            ),
        )
        assertSame(controller, playerBinding.boundController(2L))
        assertEquals(lease1, playerBinding.boundLease(2L))
        assertEquals(1, controller.attachedViewCount)
        assertFalse(controller.destroyed)

        controller.play()
        controller.seek(4200L)
        assertTrue(controller.playing)
        assertEquals(4200L, controller.positionMs)
        assertEquals(2, controller.commandCount)

        // 4. Rotation: detach attachment 1 -> view lease released, controller stays alive and intact!
        replay1.detach()
        leaseRegistry.revokeAttachment(1L)
        assertNull(playerBinding.boundController(2L))
        assertEquals(0, playerBinding.boundViewCount)
        assertEquals(0, controller.attachedViewCount)
        assertEquals(0, leaseRegistry.activeLeaseCount)
        assertFalse(controller.destroyed, "view disconnect on rotation must never destroy controller")
        assertTrue(controller.playing)
        assertEquals(4200L, controller.positionMs)
        assertEquals(2, controller.commandCount)

        // 5. Reattach on attachment 2 with fresh provider-authorized lease -> rebinds without replaying commands!
        val lease2 = HandleLease(leaseId = 101L, attachment = 2L, kindHash = PLAYER_KIND_HASH, generation = 1L)
        leaseRegistry.authorize(lease2, nodeId = 2L, controller = controller)
        val replay2 = SurfaceReplay(engine, registry, mount)
        replay2.attach(m3Environment(width = 800, height = 400))
        val target2 = Target(1, 1, 2)
        replay2.deliver(
            ToRenderer.Snapshot(
                target = target2,
                revision = 6L,
                environment = 1L,
                nodes = listOf(
                    NodeRecord(1L, kind = 1, parent = null, props = emptyMap(), binding = Binding.None, rect = rect, content = null),
                    NodeRecord(
                        id = 2L,
                        kind = 2,
                        parent = 1L,
                        props = mapOf(
                            1 to PropValue.Handle(lease2),
                            2 to PropValue.Str("Main"),
                        ),
                        binding = Binding(generation = 6, events = 0),
                        rect = rect,
                        content = null,
                        measureRev = 2L,
                    ),
                ),
            ),
        )
        assertSame(controller, playerBinding.boundController(2L))
        assertEquals(lease2, playerBinding.boundLease(2L))
        assertEquals(1, controller.attachedViewCount)
        assertEquals(2, controller.attachCount)
        assertEquals(1, controller.detachCount)
        assertTrue(controller.playing)
        assertEquals(4200L, controller.positionMs)
        assertEquals(2, controller.commandCount, "rotation snapshot must never replay commands")

        // 6. Owner cleanup / grant revocation: Op.Reset clears controller prop and handle revocation retires leases.
        leaseRegistry.revokeHandle(PLAYER_KIND_HASH, generation = 1L)
        replay2.deliver(
            ToRenderer.Batch(
                target = target2,
                base = 6L,
                revision = 7L,
                environment = 1L,
                ops = listOf(
                    Op.Reset(2L, 1),
                    Op.Bind(2L, Binding(generation = 7, events = 0)),
                ),
            ),
        )
        controller.destroy()
        assertNull(playerBinding.boundController(2L))
        assertEquals(0, playerBinding.boundViewCount)
        assertEquals(0, leaseRegistry.activeLeaseCount)
        assertEquals(PlayerViewProps(controller = null, label = "Main"), replay2.node(2L)?.props)
        assertTrue(controller.destroyed)

        // Re-presenting stale lease2 after handle revocation is rejected cleanly.
        val rejectedBefore = playerBinding.rejectedLeaseCount
        replay2.deliver(
            ToRenderer.Batch(
                target = target2,
                base = 7L,
                revision = 8L,
                environment = 1L,
                ops = listOf(
                    Op.Set(2L, mapOf(1 to PropValue.Handle(lease2))),
                    Op.Bind(2L, Binding(generation = 8, events = 0)),
                ),
            ),
        )
        assertNull(playerBinding.boundController(2L))
        assertEquals(rejectedBefore + 1, playerBinding.rejectedLeaseCount)
        assertEquals(emptyList(), replay2.problems)
        replay2.detach()
    }

    @Test
    fun headlessPermissionDenialAndMidFlightRevocationCancelsOnce() {
        val host = NativeIntegrationHost.create(
            platform = "android",
            plugins = listOf(ChipNativePlugin()),
            acceptedRequirements = ChipNativePlugin.REQUIREMENTS,
            dispatcher = EventDispatcher { it() },
        )

        // 1. Default deny-all checker rejects headless job at start with PermissionDenied.
        val revokedOnDenied = AtomicInteger(0)
        val deniedStart = host.startPermissionJob("android.permission.CAMERA") {
            revokedOnDenied.incrementAndGet()
        }
        assertTrue(deniedStart.isFailure)
        val deniedEx = assertIs<NativeIntegrationException>(deniedStart.exceptionOrNull())
        assertEquals(NativeIntegrationError.PermissionDenied, deniedEx.error)
        assertEquals(0, host.activePermissionJobCount)
        assertEquals(0, revokedOnDenied.get())

        // 2. Grant RECORD_AUDIO while keeping CAMERA denied.
        val granted = HashSet(listOf("android.permission.RECORD_AUDIO"))
        host.setPermissionChecker(PermissionChecker { permission -> permission in granted })

        val stillDenied = host.startPermissionJob("android.permission.CAMERA") {}
        assertTrue(stillDenied.isFailure)
        assertEquals(
            NativeIntegrationError.PermissionDenied,
            assertIs<NativeIntegrationException>(stillDenied.exceptionOrNull()).error,
        )

        val midFlightCancels = AtomicInteger(0)
        val started = host.startPermissionJob("android.permission.RECORD_AUDIO") {
            midFlightCancels.incrementAndGet()
        }
        assertTrue(started.isSuccess)
        assertEquals(1, host.activePermissionJobCount)

        // 3. Mid-flight OS permission revocation cancels active headless job exactly once!
        granted.remove("android.permission.RECORD_AUDIO")
        assertEquals(1, host.onPermissionRevoked("android.permission.RECORD_AUDIO"))
        assertEquals(1, midFlightCancels.get())
        assertEquals(0, host.activePermissionJobCount)

        // Repeated revocation is a no-op and never double-cancels.
        assertEquals(0, host.onPermissionRevoked("android.permission.RECORD_AUDIO"))
        assertEquals(1, midFlightCancels.get())

        // 4. Finished job is not cancelled by subsequent revocation.
        granted.add("android.permission.RECORD_AUDIO")
        val completedCancels = AtomicInteger(0)
        val completedJob = host.startPermissionJob("android.permission.RECORD_AUDIO") {
            completedCancels.incrementAndGet()
        }.getOrThrow()
        assertEquals(1, host.activePermissionJobCount)
        assertTrue(host.finishPermissionJob(completedJob))
        assertEquals(0, host.activePermissionJobCount)
        assertEquals(0, host.onPermissionRevoked("android.permission.RECORD_AUDIO"))
        assertEquals(0, completedCancels.get())
    }
}

private fun m3Environment(width: Int = 400, height: Int = 800): Environment = Environment(
    width = width,
    height = height,
    insets = Edges(0, 0, 0, 0),
    density = 1f,
    fontScale = 1f,
    locale = "en",
    rtl = false,
    contrast = Contrast.Standard,
    reducedMotion = false,
    reducedTransparency = false,
    differentiateWithoutColor = false,
    fontRevision = 0,
    themeRevision = 0,
    metrics = Metrics(1, emptyMap()),
)

private class M3GateEngine(override val components: List<ComponentChoice>) : PerigeeEngine {
    val sent = ArrayList<ToEngine>()
    private var nextAttachment = 1L

    override fun attach(mount: MountId, listener: MessageListener): Attachment {
        val target = Target(mount.surface, mount.generation, nextAttachment++)
        var live = true
        fun send(message: ToEngine) {
            if (!live) throw PerigeeException(ErrorCode.Retired, "detached")
            sent += message
        }
        send(ToEngine.Control(target, ControlKind.Attach, 0))
        return object : Attachment {
            override val target = target
            override fun environment(revision: Long, environment: Environment) =
                send(ToEngine.Surroundings(target, revision, environment))
            override fun event(
                node: Long,
                bindingGeneration: Int,
                observed: Long,
                sequence: Long,
                payload: EventPayload,
            ) = send(ToEngine.Event(target, node, bindingGeneration, observed, payload.event, sequence, payload.fields))
            override fun islandReport(
                node: Long,
                environment: Long,
                measureRev: Long,
                sequence: Long,
                widthPx: Int,
                heightPx: Int,
            ) = send(ToEngine.IslandReport(target, node, environment, measureRev, sequence, widthPx, heightPx))
            override fun ack(revision: Long) = send(ToEngine.Ack(target, revision))
            override fun resync(seen: Long) = send(ToEngine.Control(target, ControlKind.Resync, seen))
            override fun confirmHealthy(seen: Long) = send(ToEngine.Control(target, ControlKind.ConfirmHealthy, seen))
            override fun detach() {
                send(ToEngine.Control(target, ControlKind.Detach, 0))
                live = false
            }
        }
    }

    override fun loadBundle(targeting: Map<String, String>) = ""
    override fun mount(surface: Int, environment: Environment, input: Any?, headless: Boolean) = MountId(surface, 1)
    override fun prepareDesign(mount: MountId, design: String?, overrides: Map<String, String>) = Unit
    override fun updateInput(mount: MountId, value: Any?) = Unit
    override fun dispose(mount: MountId) = Unit
    override fun addListener(listener: MountListener) = Unit
    override fun removeListener(listener: MountListener) = Unit
    override fun close() = Unit
}
