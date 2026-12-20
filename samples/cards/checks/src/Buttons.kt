package dev.perigee.cards.checks

import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.text.BasicText
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.pointer.pointerInput
import dev.perigee.builtins.generated.ButtonCodec
import dev.perigee.builtins.generated.ButtonProps
import dev.perigee.compose.ComponentBinding
import dev.perigee.compose.Emitter
import dev.perigee.compose.NodeScope
import dev.perigee.compose.PerigeePlugin
import dev.perigee.compose.PlatformRegistrar

/** Draws like another button and remembers what it was given. */
class WatchedButton(private val inner: ComponentBinding<ButtonProps>) : ComponentBinding<ButtonProps> by inner {
    override val id = "@checks/watched-button"
    val journal = ArrayList<String>()
    val emitters = HashMap<String, Emitter>()

    override fun connect(node: NodeScope<ButtonProps>) {
        journal += "connect"
        emitters[node.props.label] = node.emitter
        inner.connect(node)
    }

    override fun reset(node: NodeScope<ButtonProps>) {
        journal += "reset"
        inner.reset(node)
    }

    override fun disconnect(node: NodeScope<ButtonProps>) {
        journal += "disconnect"
        inner.disconnect(node)
    }
}

/** Looks like a button. It has no role, ignores the keyboard, reacts while disabled and presses twice. */
class BrokenButton(inner: ComponentBinding<ButtonProps>) : ComponentBinding<ButtonProps> by inner {
    override val id = "@checks/broken-button"

    @Composable
    override fun Render(node: NodeScope<ButtonProps>, modifier: Modifier) {
        val emitter = node.emitter
        Box(modifier.pointerInput(emitter) {
            detectTapGestures { repeat(2) { emitter.emit(ButtonCodec.onPress()) } }
        }) { BasicText(node.props.label) }
    }
}

class CheckPlugin(private vararg val bindings: ComponentBinding<*>) : PerigeePlugin {
    override val id = "@checks/buttons"
    override fun register(registrar: PlatformRegistrar) = bindings.forEach(registrar::component)
}

/** The built-in binding of a plugin, found the way any app could find it. */
@Suppress("UNCHECKED_CAST")
fun buttonOf(plugin: PerigeePlugin): ComponentBinding<ButtonProps> {
    var found: ComponentBinding<*>? = null
    plugin.register(object : PlatformRegistrar {
        override fun component(binding: ComponentBinding<*>) {
            if (binding.codec == ButtonCodec) found = binding
        }
    })
    return found as ComponentBinding<ButtonProps>
}
