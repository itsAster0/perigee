package dev.perigee.view

import android.content.Context
import android.graphics.Canvas
import android.view.View
import android.view.accessibility.AccessibilityNodeInfo
import dev.perigee.api.ComponentChoice
import dev.perigee.api.ComponentCodec
import dev.perigee.api.ControlMetrics
import dev.perigee.api.ControlSpec

/** The native Android View half of a Perigee plugin. Built-ins and custom designs use this exact interface. */
interface PerigeeViewPlugin {
    val id: String
    fun register(registrar: ViewPlatformRegistrar)
}

interface ViewPlatformRegistrar {
    fun component(binding: ViewComponentBinding<*>)
}

/**
 * A leaf node drawn on its container's canvas instead of by a View of its own. Saves one View per
 * node in large trees. Accessibility services still see the node as a virtual child of the
 * container, described by [describe].
 */
interface ViewInlineDrawing {
    /** Draws the node with its top-left corner at the canvas origin. */
    fun draw(canvas: Canvas, widthPx: Int, heightPx: Int)

    /**
     * Fills the virtual accessibility node with what the node's own View would report. The
     * container has already set its bounds, parent and package.
     */
    fun describe(info: AccessibilityNodeInfo)

    /** Drops paint that depends on the palette. The container redraws afterwards. */
    fun refreshPalette() {}
}

/**
 * One retained Android [View] implementation for one component.
 *
 * Built-ins and external plugins implement this exact interface (Rule 8).
 */
interface ViewComponentBinding<P : Any> {
    val codec: ComponentCodec<P>

    /** Names this control, not the component. An app chooses controls by it. */
    val id: String

    /** The design system that this control belongs to (e.g. `android-view`, `retro`). */
    val design: String
    val behaviors: List<String>
    val variants: List<String> get() = emptyList()

    /** The logical sizes the Rust engine lays out with. Must equal what the View draws. */
    val metrics: Map<String, ControlMetrics> get() = emptyMap()

    /** Creates one retained Android [View] instance for a newly created node. */
    fun createView(context: Context): View

    /** Mutates [view] in place when props, shared decorations, children or theme scopes change. */
    fun updateView(view: View, node: ViewNodeScope<P>)

    /**
     * Re-tints [view] after a palette-only change. Implementations must call `invalidate()` and
     * never `requestLayout()`.
     */
    fun updatePalette(view: View, node: ViewNodeScope<P>) {
        view.invalidate()
    }

    /** Optional hook to expose the [PerigeeCanvasGroup] that hosts this node's children. */
    fun childContainer(view: View): PerigeeCanvasGroup? = view as? PerigeeCanvasGroup

    /**
     * True when [inlineDrawing] may return a drawing. The renderer then waits for layout before
     * creating this node's View, because its container may draw it instead.
     */
    val drawsInline: Boolean get() = false

    /**
     * Draws a leaf node on its container's canvas instead of creating a View. The renderer asks
     * only when the container accepts inline children and the node's shared props need no View
     * of their own (no decoration, semantics, clip, opacity or elevation). It asks again after
     * every update, passing the drawing it holds as [previous] so it can be reused. Return null to
     * give the node a View.
     */
    fun inlineDrawing(node: ViewNodeScope<P>, previous: ViewInlineDrawing?): ViewInlineDrawing? = null

    /** How many detached views of this control the renderer may keep for reuse. 0 turns reuse off. */
    val recycleLimit: Int get() = 0

    /**
     * Clears a detached [view], after [destroyView], so another node of this control can reuse
     * it. Return false to discard it instead.
     */
    fun recycleView(view: View): Boolean = false

    /**
     * Applies a change to the node's handlers alone, without a full [updateView]. Return false to
     * fall back to [updateView].
     */
    fun updateEmitter(view: View, node: ViewNodeScope<P>): Boolean = false

    /** Releases any native view resources when [view] is permanently removed from the surface. */
    fun destroyView(view: View, node: ViewNodeScope<P>) {}

    /** The node is live on screen for the first time on this attachment. */
    fun connect(node: ViewNodeScope<P>) {}

    /** The node's handler binding generation changed; drop state tied to previous handlers. */
    fun reset(node: ViewNodeScope<P>) {}

    /** The node is gone. Called once per [connect], even if [connect] threw. */
    fun disconnect(node: ViewNodeScope<P>) {}
}

/**
 * Catalog of all registered [ViewComponentBinding]s and the active design selection.
 * Validates duplicate IDs, resolves engine choices, and validates live `selectDesign` swaps before
 * disturbing any live surface.
 */
class ViewPlatformRegistry(
    plugins: List<PerigeeViewPlugin>,
    /** Draws whatever [overrides] does not name explicitly. */
    val design: String? = null,
    /** Component name to control ID. */
    val overrides: Map<String, String> = emptyMap(),
) {
    private val bindings = LinkedHashMap<String, ViewComponentBinding<*>>()

    init {
        val owners = HashMap<String, String>()
        for (plugin in plugins) {
            plugin.register(object : ViewPlatformRegistrar {
                override fun component(binding: ViewComponentBinding<*>) {
                    val other = owners.put(binding.id, plugin.id)
                    require(other == null) { "${plugin.id} and $other both register ${binding.id}" }
                    bindings[binding.id] = binding
                }
            })
        }
    }

    /** Control specs passed to the Rust engine for validation and selection. */
    val controls: List<ControlSpec> = bindings.values.map {
        ControlSpec(it.id, it.design, it.codec.name, it.codec.fingerprint, it.behaviors, it.variants)
    }

    /** Looks up a registered binding by control ID, or null if absent. */
    operator fun get(controlId: String): ViewComponentBinding<*>? = bindings[controlId]

    /** Resolves the engine's chosen controls in protocol component-ID order (1-based). */
    fun select(components: List<ComponentChoice>): List<ViewComponentBinding<*>> = components.map { choice ->
        val control = requireNotNull(choice.control) { "nothing draws ${choice.name}" }
        requireNotNull(bindings[control]) { "$control draws ${choice.name} in the engine, but is missing here" }
    }

    /**
     * Resolves and validates a complete compatible set of bindings for a live design switch
     * before disturbing the active surface.
     */
    fun resolve(
        components: List<ComponentChoice>,
        design: String? = null,
        overrides: Map<String, String> = emptyMap(),
    ): List<ViewComponentBinding<*>> {
        val knownComponents = components.mapTo(HashSet()) { it.name }
        for ((component, provider) in overrides) {
            require(component in knownComponents) { "$component: no control is called $provider" }
        }
        val baseline = select(components)
        return components.zip(baseline).map { (choice, base) ->
            val candidate = resolveOne(choice.name, design, overrides)
            validateCompatibility(choice.name, base, candidate)
            candidate
        }
    }

    private fun resolveOne(
        component: String,
        design: String?,
        overrides: Map<String, String>,
    ): ViewComponentBinding<*> {
        val overrideId = overrides[component]
        if (overrideId != null) {
            return requireNotNull(bindings[overrideId]) { "$component: no control is called $overrideId" }
        }
        val all = bindings.values.filter { it.codec.name == component }
        val preferred = if (design != null) all.filter { it.design == design } else emptyList()
        val defaultFallback = if (preferred.isEmpty() && design != null && this.design != null && this.design != design) {
            all.filter { it.design == this.design }
        } else {
            emptyList()
        }
        return when {
            preferred.size == 1 -> preferred.single()
            preferred.isEmpty() && defaultFallback.size == 1 -> defaultFallback.single()
            preferred.isEmpty() && all.size == 1 -> all.single()
            all.isEmpty() -> throw IllegalArgumentException("$component: nothing draws it")
            else -> {
                val names = all.map { it.id }.sorted().joinToString(" and ")
                throw IllegalArgumentException("$component: choose between $names")
            }
        }
    }

    private fun validateCompatibility(
        component: String,
        baseline: ViewComponentBinding<*>,
        candidate: ViewComponentBinding<*>,
    ) {
        val gaps = ArrayList<String>()
        if (candidate.codec.name != component) {
            gaps += "draws a different component (${candidate.codec.name})"
        } else {
            if (candidate.codec.fingerprint != baseline.codec.fingerprint) {
                gaps += "was built from a different descriptor"
            }
            for (behavior in baseline.behaviors) {
                if (behavior !in candidate.behaviors) {
                    gaps += "lacks the behavior `$behavior`"
                }
            }
            for (variant in baseline.variants) {
                if (variant !in candidate.variants) {
                    gaps += "lacks the variant `$variant`"
                }
            }
            for (metric in baseline.metrics.keys) {
                if (metric !in candidate.metrics) {
                    gaps += "is missing required metric `$metric`"
                }
            }
        }
        require(gaps.isEmpty()) { "$component: ${candidate.id} ${gaps.joinToString(", ")}" }
    }
}
