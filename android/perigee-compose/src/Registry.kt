package dev.perigee.compose

import androidx.compose.runtime.Composable
import androidx.compose.runtime.Stable
import androidx.compose.ui.Modifier
import dev.perigee.api.ComponentChoice
import dev.perigee.api.ComponentCodec
import dev.perigee.api.ControlMetrics
import dev.perigee.api.ControlSpec

/** The native half of a plugin. */
interface PerigeePlugin {
    val id: String
    fun register(registrar: PlatformRegistrar)
}

interface PlatformRegistrar {
    fun component(binding: ComponentBinding<*>)
}

/** One way to draw one component. Built-ins and outside plugins use the same interface. */
@Stable
interface ComponentBinding<P : Any> {
    val codec: ComponentCodec<P>

    /** Names this control, not the component. An app chooses controls by it. */
    val id: String

    /** The set of matching controls that it belongs to. */
    val design: String
    val behaviors: List<String>
    val variants: List<String> get() = emptyList()

    /** The sizes that the engine lays out with. They must equal what [Render] draws. */
    val metrics: Map<String, ControlMetrics> get() = emptyMap()

    /** Emits exactly one layout node, and gives it [modifier] first. Its size is already decided. */
    @Composable
    fun Render(node: NodeScope<P>, modifier: Modifier)

    /** The node is on screen for the first time. */
    fun connect(node: NodeScope<P>) {}

    /** The node now has other handlers or shows other data. Forget what belonged to the old ones. */
    fun reset(node: NodeScope<P>) {}

    /** The node is gone. Called once for each [connect], even for one that threw. */
    fun disconnect(node: NodeScope<P>) {}
}

/** Everything that this app can draw, and what it chose from it. */
class PlatformRegistry(
    plugins: List<PerigeePlugin>,
    /** Draws whatever [overrides] doesn't mention. */
    val design: String? = null,
    /** Component name to control ID. */
    val overrides: Map<String, String> = emptyMap(),
) {
    private val bindings = LinkedHashMap<String, ComponentBinding<*>>()

    init {
        val owners = HashMap<String, String>()
        for (plugin in plugins) {
            plugin.register(object : PlatformRegistrar {
                override fun component(binding: ComponentBinding<*>) {
                    val other = owners.put(binding.id, plugin.id)
                    require(other == null) { "${plugin.id} and $other both register ${binding.id}" }
                    bindings[binding.id] = binding
                }
            })
        }
    }

    /** For the engine, which checks them and chooses. */
    val controls: List<ControlSpec> = bindings.values.map {
        ControlSpec(it.id, it.design, it.codec.name, it.codec.fingerprint, it.behaviors, it.variants)
    }

    /** The engine's choices as bindings, in the order of the numbers that messages use. */
    fun select(components: List<ComponentChoice>): List<ComponentBinding<*>> = components.map { choice ->
        val control = requireNotNull(choice.control) { "nothing draws ${choice.name}" }
        requireNotNull(bindings[control]) { "$control draws ${choice.name} in the engine, but is missing here" }
    }

    /**
     * Resolves and validates a complete set of compatible bindings from the retained catalog for a
     * live design switch before touching any live surface.
     */
    fun resolve(
        components: List<ComponentChoice>,
        design: String? = null,
        overrides: Map<String, String> = emptyMap(),
    ): List<ComponentBinding<*>> {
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
    ): ComponentBinding<*> {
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
        baseline: ComponentBinding<*>,
        candidate: ComponentBinding<*>,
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
