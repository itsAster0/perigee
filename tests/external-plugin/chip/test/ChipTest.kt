package dev.example.chips

import dev.example.chips.generated.ChipCodec
import dev.perigee.api.ComponentChoice
import dev.perigee.api.PropValue
import dev.perigee.builtins.BuiltinsPlatformPlugin
import dev.perigee.builtins.generated.ButtonCodec
import dev.perigee.compose.PlatformRegistry
import kotlin.test.*

class ChipTest {
    @Test fun decoders() {
        val chip = ChipCodec.set(ChipCodec.initial, 1, PropValue.Str("Next"))
        assertEquals("Next", chip.label)
        assertEquals(ChipCodec.initial, ChipCodec.reset(chip, 1))
        assertEquals("Go", ButtonCodec.set(ButtonCodec.initial, 1, PropValue.Str("Go")).label)
        assertFails { ChipCodec.set(chip, 1, PropValue.Bool(true)) }
        assertFails { ButtonCodec.set(ButtonCodec.initial, 1, PropValue.Bool(true)) }
    }

    @Test fun registration() {
        val chip = ChipPlugin()
        val builtins = BuiltinsPlatformPlugin()
        val choice = listOf(ComponentChoice(ChipCodec.name, "@example/material-chip"))
        assertFails { PlatformRegistry(listOf(chip, chip)) }
        assertFails { PlatformRegistry(listOf(builtins)).select(choice) }
        val plugins = listOf(chip, builtins)
        assertEquals(PlatformRegistry(plugins).select(choice), PlatformRegistry(plugins.reversed()).select(choice))
    }
}
