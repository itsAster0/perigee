package dev.perigee.tracker

import dev.perigee.api.Environment
import dev.perigee.api.MemoryPressure
import dev.perigee.api.MountId
import dev.perigee.api.PerigeeEngine
import dev.perigee.compose.AndroidNativeBridge
import kotlin.math.min
import kotlin.math.roundToInt

/** Default user grants for the Course & Attendance Tracker host. */
val DEFAULT_TRACKER_GRANTS: List<String> = listOf("tracker.read", "tracker.write")

/** Parses an optional comma-separated grants extra (`null` -> default grants, blank -> empty). */
fun parseGrantList(raw: String?): List<String> {
    if (raw == null) return DEFAULT_TRACKER_GRANTS
    if (raw.isBlank()) return emptyList()
    return raw.split(',').map(String::trim).filter(String::isNotEmpty).distinct()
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
 * Wraps [PerigeeEngine] so each mount immediately applies the host's active user grants for
 * [surface] and pushes the current mount input so scripts react without race conditions.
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
        val created = delegate.mount(surface, environment, input, headless)
        if (surface == this.surface) {
            delegate.setSurfaceGrants(surface, grantsProvider())
            delegate.updateInput(created, inputProvider())
        }
        return created
    }
}

/**
 * Host-side coordinator for grants, account session retirement, memory pressure forwarding,
 * and `do` intent commands. Uses only public `dev.perigee.api` and `dev.perigee.compose` APIs.
 */
class TrackerHostController(
    private val engine: PerigeeEngine,
    private val bridge: AndroidNativeBridge,
    val surface: Int = 1,
    initialAccount: String = "student-a",
    initialGrants: List<String> = DEFAULT_TRACKER_GRANTS,
) {
    var currentAccount: String = initialAccount.ifBlank { "student-a" }
        private set

    var currentGrants: List<String> = initialGrants.distinct()
        private set

    var currentSession: Long = 1L
        private set

    var grantRevision: Int = 0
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

    fun onTrimMemory(level: Int) {
        bridge.onTrimMemory(level)
    }

    /**
     * Handles `do` commands from `am start --es do <command>`:
     * - `account:<id>`
     * - `revoke:<grant>`
     * - `grants:<comma-list>`
     * - `memory:moderate|critical`
     * - `a11y_audit`
     */
    fun handleCommand(
        command: String,
        onRemount: (Map<String, Any>) -> Unit = {},
        onUpdateInput: (Map<String, Any>) -> Unit = {},
        onA11yAudit: () -> String = { "TRACKER_AUDIT: skipped" },
    ): String {
        val name = command.substringBefore(':')
        val arg = if (':' in command) command.substringAfter(':') else ""
        return when (name) {
            "account" -> {
                val next = arg.trim()
                if (next.isEmpty()) return "ignored:empty_account"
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
