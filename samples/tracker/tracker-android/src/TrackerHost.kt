package dev.perigee.tracker

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import dev.perigee.api.Environment
import dev.perigee.api.MemoryPressure
import dev.perigee.api.MountEvent
import dev.perigee.api.MountEventKind
import dev.perigee.api.MountId
import dev.perigee.api.PerigeeEngine
import dev.perigee.api.PerigeeException
import dev.perigee.builtins.generated.ButtonProps
import dev.perigee.builtins.generated.ScreenProps
import dev.perigee.builtins.generated.TabsProps
import dev.perigee.builtins.generated.TextProps
import dev.perigee.compose.AndroidNativeBridge
import dev.perigee.compose.SurfaceHost
import dev.perigee.compose.SurfaceProblem
import kotlin.math.min
import kotlin.math.roundToInt

/** Default account ID for the Course & Attendance Tracker host. */
const val DEFAULT_TRACKER_ACCOUNT: String = "student-a"

/** Default user grants for the Course & Attendance Tracker host. */
val DEFAULT_TRACKER_GRANTS: List<String> = listOf("tracker.read", "tracker.write")

/** Maximum set of grants the Tracker sample host will restore from saved state. */
val ALLOWED_TRACKER_GRANTS: Set<String> = DEFAULT_TRACKER_GRANTS.toSet()

private val TRACKER_USABLE_ROUTES: Set<String> = setOf("overview", "detail", "account")
private val NON_RETRYABLE_PROBLEM_CODES: Set<String> = setOf("incompatible", "malformed", "invalid")

/** Parses an optional comma-separated grants extra (`null` -> default grants, blank -> empty). */
fun parseGrantList(raw: String?): List<String> {
    if (raw == null) return DEFAULT_TRACKER_GRANTS
    if (raw.isBlank()) return emptyList()
    return raw.split(',').map(String::trim).filter(String::isNotEmpty).distinct()
}

private fun sanitizeAccount(raw: String?): String? {
    val trimmed = raw?.trim() ?: return null
    if (trimmed.isEmpty() || trimmed.length > TrackerSavedState.MAX_ACCOUNT_LENGTH) return null
    if (trimmed.any { ch -> ch.code < 0x20 || ch.code == 0x7F }) return null
    return trimmed
}

/**
 * Validated, plain-data durable host state saved across process death.
 * Never stores VM memory, live handles, pending tasks, or gesture state.
 */
data class TrackerSavedState(
    val version: Int = CURRENT_VERSION,
    val account: String = DEFAULT_TRACKER_ACCOUNT,
    val grants: List<String> = DEFAULT_TRACKER_GRANTS,
    val grantRevision: Int = 0,
) {
    companion object {
        const val CURRENT_VERSION: Int = 1
        const val MAX_ACCOUNT_LENGTH: Int = 64

        /** Validates saved host fields, returning `null` for an unsupported schema version. */
        fun restore(
            version: Int,
            account: String?,
            grants: List<String>?,
            grantRevision: Int,
        ): TrackerSavedState? {
            if (version != CURRENT_VERSION) return null
            val safeAccount = sanitizeAccount(account) ?: DEFAULT_TRACKER_ACCOUNT
            val safeGrants = if (grants == null) {
                DEFAULT_TRACKER_GRANTS
            } else {
                grants.map(String::trim)
                    .filter { it in ALLOWED_TRACKER_GRANTS }
                    .distinct()
            }
            return TrackerSavedState(
                version = CURRENT_VERSION,
                account = safeAccount,
                grants = safeGrants,
                grantRevision = grantRevision.coerceAtLeast(0),
            )
        }
    }
}

/** Resolved startup configuration for a [TrackerSession]. */
data class TrackerLaunchConfig(
    val account: String,
    val grants: List<String>,
    val grantRevision: Int = 0,
    val automationEnabled: Boolean = false,
)

/**
 * Resolves initial Tracker host settings.
 *
 * - Validated [restored] state takes precedence after process death so host state survives.
 * - Release builds (`automationEnabled == false`) ignore all external intent extras.
 * - Debug builds (`automationEnabled == true`) honor launch extras on a fresh start.
 */
fun resolveTrackerLaunchConfig(
    automationEnabled: Boolean,
    intentAccount: String?,
    intentGrants: String?,
    restored: TrackerSavedState? = null,
): TrackerLaunchConfig {
    if (restored != null) {
        return TrackerLaunchConfig(
            account = restored.account,
            grants = restored.grants,
            grantRevision = restored.grantRevision,
            automationEnabled = automationEnabled,
        )
    }
    if (!automationEnabled) {
        return TrackerLaunchConfig(
            account = DEFAULT_TRACKER_ACCOUNT,
            grants = DEFAULT_TRACKER_GRANTS,
            grantRevision = 0,
            automationEnabled = false,
        )
    }
    return TrackerLaunchConfig(
        account = sanitizeAccount(intentAccount) ?: DEFAULT_TRACKER_ACCOUNT,
        grants = parseGrantList(intentGrants),
        grantRevision = 0,
        automationEnabled = true,
    )
}

/**
 * Whether the rendered tree represents a usable Tracker root screen (overview including offline or
 * revoked fallback, course detail, or account) rather than a loading spinner or failed-root fallback.
 */
fun isTrackerUsable(shows: ((Any) -> Boolean) -> Boolean): Boolean {
    val hasTabs = shows { props ->
        props is TabsProps && props.labels.contains("Courses") && props.labels.contains("Account")
    }
    val hasScreen = shows { props ->
        props is ScreenProps && props.routeId?.substringBefore(':') in TRACKER_USABLE_ROUTES
    }
    val hasContent = shows { props ->
        when (props) {
            is TextProps -> props.text.plain == "Course Attendance" ||
                props.text.plain == "Account & Permissions" ||
                props.text.plain.startsWith("[Revoked]")

            is ButtonProps -> props.label == "Refresh" ||
                props.label == "Back" ||
                props.label == "Sync courses now"

            else -> false
        }
    }
    return hasTabs && hasScreen && hasContent
}

/** Snapshot of one semantics node extracted for accessibility auditing. */
data class A11yAuditNode(
    val label: String?,
    val isHeading: Boolean,
    val isClickable: Boolean,
    val widthDp: Float,
    val heightDp: Float,
)

/** Summary of an accessibility pass over a live semantics tree. */
data class A11yAuditReport(
    val headingCount: Int,
    val labeledCount: Int,
    val clickableCount: Int,
    val unlabeledInteractiveCount: Int,
    val undersizedInteractiveCount: Int,
    val minInteractiveDp: Float,
) {
    val passed: Boolean
        get() = headingCount > 0 && unlabeledInteractiveCount == 0 && undersizedInteractiveCount == 0

    fun formatLog(): String {
        val minDp = if (clickableCount == 0) 0 else minInteractiveDp.roundToInt()
        return "TRACKER_AUDIT: headings=$headingCount labeled=$labeledCount clickable=$clickableCount " +
            "unlabeled=$unlabeledInteractiveCount undersized=$undersizedInteractiveCount " +
            "min_dp=$minDp pass=$passed"
    }
}

/** Evaluates accessibility invariants (headings, labels, and >= 48dp touch targets). */
fun evaluateA11yAudit(
    nodes: List<A11yAuditNode>,
    minTouchDp: Float = 48f,
): A11yAuditReport {
    var headings = 0
    var labeled = 0
    var clickable = 0
    var unlabeledInteractive = 0
    var undersizedInteractive = 0
    var minInteractive = Float.POSITIVE_INFINITY

    for (node in nodes) {
        if (node.isHeading) headings += 1
        val hasLabel = !node.label.isNullOrBlank()
        if (hasLabel) labeled += 1
        if (node.isClickable) {
            clickable += 1
            if (!hasLabel) unlabeledInteractive += 1
            val dim = min(node.widthDp, node.heightDp)
            if (dim < minInteractive) minInteractive = dim
            if (dim + 0.5f < minTouchDp) undersizedInteractive += 1
        }
    }

    return A11yAuditReport(
        headingCount = headings,
        labeledCount = labeled,
        clickableCount = clickable,
        unlabeledInteractiveCount = unlabeledInteractive,
        undersizedInteractiveCount = undersizedInteractive,
        minInteractiveDp = if (clickable == 0) 0f else minInteractive,
    )
}

/**
 * Wraps [PerigeeEngine] so each mount atomically applies the host's active user grants for
 * [surface] along with the current mount input.
 */
class GrantApplyingEngine(
    private val delegate: PerigeeEngine,
    private val surface: Int,
    private val grantsProvider: () -> List<String>,
    private val inputProvider: () -> Map<String, Any>,
) : PerigeeEngine by delegate {
    override fun mount(
        surface: Int,
        environment: Environment,
        input: Any?,
        headless: Boolean,
    ): MountId {
        if (surface != this.surface) return delegate.mount(surface, environment, input, headless)
        return delegate.mountWithGrants(surface, environment, inputProvider(), headless, grantsProvider())
    }
}

/**
 * Host-side coordinator for grants, account session retirement, memory pressure forwarding,
 * and debug-only `do` intent commands. Uses only public `dev.perigee.api` and `dev.perigee.compose` APIs.
 */
class TrackerHostController(
    private val engine: PerigeeEngine,
    private val bridge: AndroidNativeBridge,
    val surface: Int = 1,
    initialAccount: String = DEFAULT_TRACKER_ACCOUNT,
    initialGrants: List<String> = DEFAULT_TRACKER_GRANTS,
    val automationEnabled: Boolean = false,
    initialGrantRevision: Int = 0,
) {
    var currentAccount: String = sanitizeAccount(initialAccount) ?: DEFAULT_TRACKER_ACCOUNT
        private set

    var currentGrants: List<String> = initialGrants.distinct()
        private set

    var currentSession: Long = 0L
        private set

    var grantRevision: Int = initialGrantRevision.coerceAtLeast(0)
        private set

    init {
        bridge.attachEngine(engine)
    }

    val grantingEngine: PerigeeEngine = GrantApplyingEngine(
        delegate = engine,
        surface = surface,
        grantsProvider = { currentGrants },
        inputProvider = ::mountInput,
    )

    fun mountInput(): Map<String, Any> = mapOf(
        "account" to currentAccount,
        "grant_rev" to grantRevision,
    )

    fun snapshotSavedState(): TrackerSavedState = TrackerSavedState(
        version = TrackerSavedState.CURRENT_VERSION,
        account = currentAccount,
        grants = currentGrants,
        grantRevision = grantRevision,
    )

    fun onTrimMemory(level: Int) {
        bridge.onTrimMemory(level)
    }

    /**
     * Handles debug-only `do` commands from `am start --es do <command>`:
     * - `account:<id>`
     * - `revoke:<grant>`
     * - `grants:<comma-list>`
     * - `memory:moderate|critical`
     * - `a11y_audit`
     *
     * Release hosts (`automationEnabled == false`) ignore all commands with no side effects.
     */
    fun handleCommand(
        command: String,
        onRemount: (Map<String, Any>) -> Unit = {},
        onUpdateInput: (Map<String, Any>) -> Unit = {},
        onA11yAudit: () -> String = { "TRACKER_AUDIT: skipped" },
    ): String {
        if (!automationEnabled) return "ignored:release"
        val name = command.substringBefore(':')
        val arg = if (':' in command) command.substringAfter(':') else ""
        return when (name) {
            "account" -> {
                val next = sanitizeAccount(arg) ?: return "ignored:empty_account"
                val retired = currentSession
                engine.retireSession(retired)
                currentSession = retired + 1L
                currentAccount = next
                grantRevision += 1
                val nextInput = mountInput()
                onRemount(nextInput)
                "account:$next:session=$currentSession"
            }

            "revoke" -> {
                val grant = arg.trim()
                if (grant.isEmpty()) return "ignored:empty_grant"
                currentGrants = currentGrants.filterNot { it == grant }
                engine.revokeGrant(grant)
                grantRevision += 1
                onUpdateInput(mountInput())
                "revoked:$grant"
            }

            "grants" -> {
                val next = parseGrantList(arg)
                currentGrants = next
                engine.setSurfaceGrants(surface, next)
                grantRevision += 1
                onUpdateInput(mountInput())
                "grants:${next.joinToString(",")}"
            }

            "memory" -> {
                val level = when (arg.trim().lowercase()) {
                    "moderate" -> MemoryPressure.Moderate
                    "critical" -> MemoryPressure.Critical
                    else -> return "ignored:unknown_memory"
                }
                engine.memoryPressure(level)
                "memory:${level.name.lowercase()}"
            }

            "a11y_audit" -> onA11yAudit()

            else -> "ignored:unknown_command"
        }
    }
}

/** Narrow surface seam wrapping [SurfaceHost] so [TrackerSession] can be tested on the JVM. */
interface TrackerSurfaceHandle {
    val mount: MountId?
    val presented: Long
    val problem: SurfaceProblem?
    fun shows(check: (props: Any) -> Boolean): Boolean
    fun updateInput(value: Any?)
    fun confirmHealthy()
    fun dispose()
}

/** Production adapter connecting [TrackerSurfaceHandle] to a Compose [SurfaceHost]. */
class ComposeTrackerSurface(val host: SurfaceHost) : TrackerSurfaceHandle {
    override val mount: MountId? get() = host.mount
    override val presented: Long get() = host.presented
    override val problem: SurfaceProblem? get() = host.problem
    override fun shows(check: (props: Any) -> Boolean): Boolean = host.shows(check)
    override fun updateInput(value: Any?) = host.updateInput(value)
    override fun confirmHealthy() = host.confirmHealthy()
    override fun dispose() = host.dispose()
}

/** Main-thread posting and delayed timer seam for deterministic presentation timeout tests. */
interface TrackerScheduler {
    fun post(work: () -> Unit)
    fun schedule(delayMs: Long, work: () -> Unit): AutoCloseable
}

/**
 * Retained Tracker host session that outlives Activity rotation, owns the engine and its
 * in-memory repository, enforces presentation confirmation, gates release automation inputs,
 * snapshots durable state for process-death restoration, and drives independent native recovery.
 */
class TrackerSession(
    val config: TrackerLaunchConfig,
    private val bridge: AndroidNativeBridge,
    private val dispatcher: AutoCloseable,
    private val scheduler: TrackerScheduler,
    private val runAsync: (() -> Unit) -> Unit,
    private val createEngine: () -> PerigeeEngine,
    private val createSurface: (
        engine: PerigeeEngine,
        surface: Int,
        input: Map<String, Any>,
        onEvent: (MountEvent) -> Unit,
    ) -> TrackerSurfaceHandle,
    private val surfaceId: Int = 1,
    private val patienceMs: Long = DEFAULT_PATIENCE_MS,
) : AutoCloseable {
    private var currentAccount: String = config.account
    private var currentGrants: List<String> = config.grants
    private var currentGrantRevision: Int = config.grantRevision
    private var run: Int = 0
    private var starting: Boolean = false
    private var retriedCode: String? = null
    private var confirmedForCurrentAttachment: Boolean = false
    private var overdueHandle: AutoCloseable? = null
    private var recoveryListener: ((SurfaceProblem?) -> Unit)? = null

    var activeEngine: PerigeeEngine? = null
        private set

    var activeController: TrackerHostController? = null
        private set

    var surface by mutableStateOf<TrackerSurfaceHandle?>(null)
        private set

    var problem by mutableStateOf<SurfaceProblem?>(null)
        private set

    var status by mutableStateOf("Loading courses...")
        private set

    var healthyConfirmedCount: Int = 0
        private set

    var isClosed: Boolean = false
        private set

    val canRetry: Boolean
        get() {
            val code = problem?.code ?: return false
            return code !in NON_RETRYABLE_PROBLEM_CODES && code != retriedCode
        }

    fun startIfNeeded() {
        if (isClosed || problem != null || starting || activeEngine != null) return
        launch()
    }

    fun attachRecoveryListener(listener: ((SurfaceProblem?) -> Unit)?) {
        recoveryListener = listener
    }

    fun onActivityCreated(activity: Any) {
        if (isClosed) return
        bridge.onStartup()
        bridge.onActivityCreated(activity)
        // Each new Activity attachment must present a usable frame before confirming health again.
        confirmedForCurrentAttachment = false
    }

    fun onActivityStarted(activity: Any) {
        if (isClosed) return
        bridge.onActivityStarted(activity)
    }

    fun onActivityStopped(activity: Any) {
        if (isClosed) return
        bridge.onActivityStopped(activity)
    }

    fun onActivityDestroyed(activity: Any) {
        // Detaches only this Activity's opaque token; never closes the retained engine or surface.
        bridge.onActivityDestroyed(activity)
    }

    fun onTrimMemory(level: Int) {
        if (isClosed) return
        activeController?.onTrimMemory(level) ?: bridge.onTrimMemory(level)
    }

    /**
     * Confirms presentation health to the engine once [candidate] has drawn a usable Tracker root
     * screen on the current attachment without an active surface problem.
     */
    fun confirmPresentationIfUsable(candidate: TrackerSurfaceHandle): Boolean {
        if (isClosed || problem != null || candidate !== surface) return false
        if (confirmedForCurrentAttachment) return false
        if (candidate.problem != null || candidate.presented <= 0L) return false
        if (!isTrackerUsable(candidate::shows)) return false

        confirmedForCurrentAttachment = true
        cancelOverdue()
        retriedCode = null
        healthyConfirmedCount += 1
        candidate.confirmHealthy()
        return true
    }

    /** Enters independent native recovery, disposing the affected surface immediately. */
    fun fail(surfaceProblem: SurfaceProblem) {
        if (isClosed || problem != null) return
        cancelOverdue()
        run += 1
        starting = false
        confirmedForCurrentAttachment = false
        val failedSurface = surface
        surface = null
        if (failedSurface != null) runCatching { failedSurface.dispose() }
        problem = surfaceProblem
        recoveryListener?.invoke(surfaceProblem)
    }

    /** Allows one user-requested fresh mount for a transient failure, preserving durable state. */
    fun retry() {
        if (isClosed || !canRetry) return
        retriedCode = problem?.code
        problem = null
        status = "Loading courses..."
        releaseRuntime()
        recoveryListener?.invoke(null)
        launch()
    }

    fun handleCommand(
        command: String,
        onA11yAudit: () -> String = { "TRACKER_AUDIT: skipped" },
    ): String {
        if (!config.automationEnabled) return "ignored:release"
        if (isClosed || problem != null) return "ignored:unavailable"
        val controller = activeController ?: return "ignored:not_ready"
        val outcome = controller.handleCommand(
            command = command,
            onRemount = { nextInput ->
                syncStateFrom(controller)
                val oldSurface = surface
                surface = null
                confirmedForCurrentAttachment = false
                if (oldSurface != null) runCatching { oldSurface.dispose() }
                retriedCode = null
                armOverdue()
                surface = createWiredSurface(controller, nextInput)
            },
            onUpdateInput = { nextInput ->
                syncStateFrom(controller)
                surface?.updateInput(nextInput)
            },
            onA11yAudit = onA11yAudit,
        )
        syncStateFrom(controller)
        return outcome
    }

    fun snapshotSavedState(): TrackerSavedState =
        activeController?.snapshotSavedState() ?: TrackerSavedState(
            version = TrackerSavedState.CURRENT_VERSION,
            account = currentAccount,
            grants = currentGrants,
            grantRevision = currentGrantRevision,
        )

    override fun close() {
        if (isClosed) return
        isClosed = true
        recoveryListener = null
        releaseRuntime()
        runCatching { bridge.onTeardown() }
        runCatching { dispatcher.close() }
    }

    private fun launch() {
        val mine = ++run
        starting = true
        confirmedForCurrentAttachment = false
        armOverdue()
        runAsync {
            val result = runCatching {
                val started = createEngine()
                runCatching { started.loadBundle() }.onFailure { started.close() }.getOrThrow()
                started
            }
            scheduler.post {
                val started = result.getOrElse { error ->
                    if (mine == run) starting = false
                    if (!isClosed && mine == run && problem == null) {
                        fail(SurfaceProblem(codeOf(error), "$error"))
                    }
                    return@post
                }
                if (isClosed || mine != run || problem != null) {
                    runCatching { started.close() }
                    return@post
                }
                starting = false
                activeEngine = started
                val controller = TrackerHostController(
                    engine = started,
                    bridge = bridge,
                    surface = surfaceId,
                    initialAccount = currentAccount,
                    initialGrants = currentGrants,
                    automationEnabled = config.automationEnabled,
                    initialGrantRevision = currentGrantRevision,
                )
                activeController = controller
                surface = createWiredSurface(controller, controller.mountInput())
            }
        }
    }

    private fun createWiredSurface(
        controller: TrackerHostController,
        input: Map<String, Any>,
    ): TrackerSurfaceHandle {
        var created: TrackerSurfaceHandle? = null
        created = createSurface(controller.grantingEngine, controller.surface, input) { event ->
            val target = created ?: return@createSurface
            onMountEvent(target, event)
        }
        return created
    }

    private fun onMountEvent(candidate: TrackerSurfaceHandle, event: MountEvent) {
        if (isClosed || candidate !== surface) return
        when (event.kind) {
            MountEventKind.Healthy -> {
                if (candidate.mount == null || event.mount == candidate.mount) {
                    cancelOverdue()
                    retriedCode = null
                }
            }

            MountEventKind.Failed, MountEventKind.BlockedFallback -> {
                val candidateProblem = candidate.problem
                if (candidateProblem != null) {
                    fail(candidateProblem)
                } else if (candidate.mount == null || event.mount == candidate.mount) {
                    fail(SurfaceProblem(event.code.ifBlank { "failed" }, event.message))
                }
            }

            else -> Unit
        }
    }

    private fun armOverdue() {
        cancelOverdue()
        val expectedRun = run
        overdueHandle = scheduler.schedule(patienceMs) {
            if (isClosed || expectedRun != run || problem != null) return@schedule
            val active = surface
            if (!confirmedForCurrentAttachment && (active == null || active.presented == 0L || !isTrackerUsable(active::shows))) {
                fail(SurfaceProblem("timeout", "nothing to show in $patienceMs ms"))
            }
        }
    }

    private fun cancelOverdue() {
        overdueHandle?.close()
        overdueHandle = null
    }

    private fun syncStateFrom(controller: TrackerHostController) {
        currentAccount = controller.currentAccount
        currentGrants = controller.currentGrants
        currentGrantRevision = controller.grantRevision
    }

    private fun releaseRuntime() {
        cancelOverdue()
        run += 1
        starting = false
        confirmedForCurrentAttachment = false
        val oldSurface = surface
        surface = null
        if (oldSurface != null) runCatching { oldSurface.dispose() }
        activeController = null
        val oldEngine = activeEngine
        activeEngine = null
        if (oldEngine != null) runCatching { oldEngine.close() }
    }

    private fun codeOf(error: Throwable): String =
        (error as? PerigeeException)?.code?.name?.lowercase() ?: "start"

    companion object {
        const val DEFAULT_PATIENCE_MS: Long = 10_000L
    }
}
