package dev.example.chiphost

import android.util.Log
import android.view.View
import android.view.ViewGroup
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Modifier
import androidx.compose.ui.node.RootForTest
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.getAllSemanticsNodes
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.text.TextLayoutResult
import dev.example.chips.generated.ChipCodec
import dev.example.chips.generated.ChipProps
import dev.perigee.api.TextPort
import dev.perigee.compose.*
import java.util.concurrent.ConcurrentHashMap

/** Only the fixture observes bindings. The plugin has no access to the engine or its queues. */
class ChipChecks(private val decor: View) {
    private val baselines = ConcurrentHashMap<String, Float>()
    private var active: NodeScope<ChipProps>? = null
    private var last: Emitter? = null
    private var connects = 0
    private var resets = 0
    private var disconnects = 0
    private var stale = 0

    fun observe(text: TextPort) = TextPort { request ->
        text.measure(request).also { metrics ->
            if (request.recipe.control == "chip" && metrics.lines == 1) {
                baselines[request.spans.joinToString("") { it.text }] = metrics.baselines.single()
            }
        }
    }

    fun wrap(plugin: PerigeePlugin) = object : PerigeePlugin {
        override val id = plugin.id
        override fun register(registrar: PlatformRegistrar) {
            plugin.register(object : PlatformRegistrar {
                @Suppress("UNCHECKED_CAST")
                override fun component(binding: ComponentBinding<*>) {
                    if (binding.codec === ChipCodec) {
                        registrar.component(observed(binding as ComponentBinding<ChipProps>))
                    } else {
                        registrar.component(binding)
                    }
                }
            })
        }
    }

    private fun rememberEmitter(node: NodeScope<ChipProps>) {
        val old = last
        last = node.emitter
        if (old != null) {
            check(old !== last && old.handles(ChipCodec.ON_PRESS))
            decor.post {
                old.emit(ChipCodec.onPress())
                stale++
            }
        }
    }

    private fun observed(binding: ComponentBinding<ChipProps>) = object : ComponentBinding<ChipProps> by binding {
        override fun connect(node: NodeScope<ChipProps>) {
            check(active == null)
            active = node
            connects++
            binding.connect(node)
            rememberEmitter(node)
        }

        override fun reset(node: NodeScope<ChipProps>) {
            check(active === node)
            resets++
            binding.reset(node)
            rememberEmitter(node)
        }

        override fun disconnect(node: NodeScope<ChipProps>) {
            check(active === node)
            active = null
            binding.disconnect(node)
            disconnects++
            Log.i("ChipChecks", "connected=$connects reset=$resets disconnected=$disconnects stale=$stale")
        }

        @Composable
        override fun Render(node: NodeScope<ChipProps>, modifier: Modifier) {
            binding.Render(node, modifier)
            val label = node.props.label
            LaunchedEffect(label) {
                withFrameNanos { }
                val owner = checkNotNull(root(decor)).semanticsOwner
                val results = mutableListOf<TextLayoutResult>()
                for (entry in owner.getAllSemanticsNodes(mergingEnabled = false)) {
                    entry.config.getOrNull(SemanticsActions.GetTextLayoutResult)?.action?.invoke(results)
                }
                val drawn = results.single { it.layoutInput.text.text == label }
                check(drawn.firstBaseline == baselines[label])
                Log.i("ChipChecks", "baseline matched $label")
            }
        }
    }

    private fun root(view: View): RootForTest? {
        if (view is RootForTest) return view
        if (view !is ViewGroup) return null
        return (0 until view.childCount).firstNotNullOfOrNull { root(view.getChildAt(it)) }
    }
}
