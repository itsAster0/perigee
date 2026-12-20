package dev.example.chips

import dev.example.chips.generated.ChipCodec
import dev.example.chips.generated.IslandBoxCodec
import dev.example.chips.generated.IslandBoxProps
import dev.perigee.api.ColorPart
import dev.perigee.api.ColorRole
import dev.perigee.api.ColorValue
import dev.perigee.api.ComponentChoice
import dev.perigee.api.EventDispatchResult
import dev.perigee.api.EventDispatcher
import dev.perigee.api.HostLifecycleEvent
import dev.perigee.api.NativeEvent
import dev.perigee.api.NativeIntegrationError
import dev.perigee.api.NativeIntegrationException
import dev.perigee.api.NativeIntegrationHost
import dev.perigee.api.PropValue
import dev.perigee.api.PxSize
import dev.perigee.api.Value
import dev.perigee.builtins.BuiltinsPlatformPlugin
import dev.perigee.builtins.generated.ButtonCodec
import dev.perigee.compose.PlatformRegistry
import kotlin.test.*

class ChipTest {
    private class ManualDispatcher : EventDispatcher {
        private val tasks = ArrayDeque<() -> Unit>()
        override fun dispatch(block: () -> Unit) {
            tasks.addLast(block)
        }

        fun runAll() {
            while (tasks.isNotEmpty()) {
                tasks.removeFirst().invoke()
            }
        }
    }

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
        val choice = listOf(
            ComponentChoice(ChipCodec.name, "@example/material-chip"),
            ComponentChoice(IslandBoxCodec.name, IslandBoxBinding.id),
        )
        assertFails { PlatformRegistry(listOf(chip, chip)) }
        assertFails { PlatformRegistry(listOf(builtins)).select(choice) }
        val plugins = listOf(chip, builtins)
        assertEquals(PlatformRegistry(plugins).select(choice), PlatformRegistry(plugins.reversed()).select(choice))
    }

    @Test fun islandBoxCodecAndPaintInvariantIntrinsicMeasure() {
        val accentA = ColorValue.Role(ColorRole.Accent, ColorPart.Fill)
        val accentB = ColorValue.Role(ColorRole.Critical, ColorPart.Fill)
        var props = IslandBoxCodec.set(IslandBoxCodec.initial, 1, PropValue.Str("Async Island Content"))
        props = IslandBoxCodec.set(props, 2, PropValue.Color(accentA))
        props = IslandBoxCodec.set(props, 3, PropValue.Whole(2))
        assertEquals(IslandBoxProps(text = "Async Island Content", accent = accentA, versionTag = 2), props)

        val sizeA = IslandBoxBinding.measureIntrinsic(props)
        val repainted = IslandBoxCodec.set(props, 2, PropValue.Color(accentB))
        val sizeB = IslandBoxBinding.measureIntrinsic(repainted)
        assertEquals(sizeA, sizeB, "paint-only accent change must preserve intrinsic island measurement")
        assertTrue(sizeA.width >= 120 && sizeA.height == 60)

        val resetProps = IslandBoxCodec.reset(IslandBoxCodec.reset(IslandBoxCodec.reset(repainted, 1), 2), 3)
        assertEquals(IslandBoxCodec.initial, resetProps)
        assertEquals(PxSize(120, 48), IslandBoxBinding.measureIntrinsic(resetProps))
    }

    @Test fun nativePluginPlatformFilteringAndRequirementRefusal() {
        val plugin = ChipNativePlugin()

        // Refused on Android if requirements are not explicitly accepted.
        val missingAll = assertFailsWith<NativeIntegrationException> {
            NativeIntegrationHost.create(
                platform = "android",
                plugins = listOf(plugin),
                acceptedRequirements = emptySet(),
                dispatcher = ManualDispatcher(),
            )
        }
        assertEquals(NativeIntegrationError.UnacceptedRequirement, missingAll.error)
        assertTrue(ChipNativePlugin.PLUGIN_ID in missingAll.message.orEmpty())

        val missingLifecycle = assertFailsWith<NativeIntegrationException> {
            NativeIntegrationHost.create(
                platform = "android",
                plugins = listOf(plugin),
                acceptedRequirements = setOf(ChipNativePlugin.RECEIVER_REQUIREMENT),
                dispatcher = ManualDispatcher(),
            )
        }
        assertEquals(NativeIntegrationError.UnacceptedRequirement, missingLifecycle.error)
        assertTrue("activity" in missingLifecycle.message.orEmpty())

        // Accepted on Android.
        val androidHost = NativeIntegrationHost.create(
            platform = "android",
            plugins = listOf(plugin),
            acceptedRequirements = ChipNativePlugin.REQUIREMENTS,
            dispatcher = ManualDispatcher(),
        )
        assertTrue(androidHost.hasPlugin(ChipNativePlugin.PLUGIN_ID))
        assertEquals(ChipNativePlugin.REQUIREMENTS, androidHost.requirements)
        assertEquals(setOf(ChipNativePlugin.EVENT_CHANNEL), androidHost.registeredChannels)

        // Skipped cleanly on non-Android platforms without needing Android requirements.
        for (otherPlatform in listOf("desktop", "ios")) {
            val otherHost = NativeIntegrationHost.create(
                platform = otherPlatform,
                plugins = listOf(plugin),
                acceptedRequirements = emptySet(),
                dispatcher = ManualDispatcher(),
            )
            assertFalse(otherHost.hasPlugin(ChipNativePlugin.PLUGIN_ID))
            assertEquals(emptySet(), otherHost.activePlugins)
            assertEquals(emptySet(), otherHost.registeredChannels)
        }
    }

    @Test fun nativePluginSingleDeliveryPerEventAndListenerDisconnect() {
        val plugin = ChipNativePlugin()
        val dispatcher = ManualDispatcher()
        val host = NativeIntegrationHost.create(
            platform = "android",
            plugins = listOf(plugin),
            acceptedRequirements = ChipNativePlugin.REQUIREMENTS,
            dispatcher = dispatcher,
        )

        val seenLabels = mutableListOf<String>()
        var disconnects = 0
        val subscription = plugin.addListener(
            consumer = { event ->
                ChipNativePlugin.labelFrom(event)?.let { seenLabels += it }
                true
            },
            onDisconnect = { disconnects++ },
        )

        val first = NativeEvent(ChipNativePlugin.EVENT_CHANNEL, Value.record("label" to Value.Str("Alpha")))
        val second = NativeEvent(ChipNativePlugin.EVENT_CHANNEL, Value.Str("Beta"))
        assertEquals(EventDispatchResult.Dispatched, host.dispatchEvent(first))
        assertEquals(EventDispatchResult.Dispatched, host.dispatchEvent(second))
        assertTrue(plugin.deliveredEvents.isEmpty(), "delivery must happen on dispatcher, not caller thread")

        dispatcher.runAll()
        assertEquals(listOf(first, second), plugin.deliveredEvents)
        assertEquals(listOf("Alpha", "Beta"), seenLabels)
        assertEquals(2L, host.eventStats().delivered)

        // Closing twice only disconnects once; subsequent events do not reach the closed listener.
        subscription.close()
        subscription.close()
        assertEquals(1, disconnects)
        assertEquals(0, plugin.activeListenerCount)

        val third = NativeEvent(ChipNativePlugin.EVENT_CHANNEL, Value.record("label" to Value.Str("Gamma")))
        assertEquals(EventDispatchResult.Dispatched, host.dispatchEvent(third))
        dispatcher.runAll()
        assertEquals(listOf(first, second, third), plugin.deliveredEvents)
        assertEquals(listOf("Alpha", "Beta"), seenLabels)
    }

    @Test fun nativePluginActivityRecreationCleanup() {
        val plugin = ChipNativePlugin()
        val host = NativeIntegrationHost.create(
            platform = "android",
            plugins = listOf(plugin),
            acceptedRequirements = ChipNativePlugin.REQUIREMENTS,
            dispatcher = ManualDispatcher(),
        )

        host.onStartup()
        host.onForeground()
        host.attachActivity("activity-1")
        assertEquals(1, plugin.attachCount)
        assertEquals(0, plugin.detachCount)
        assertEquals(1, plugin.activeActivityCount)

        // Recreate: destroy activity-1, attach activity-2.
        host.detachActivity("activity-1")
        host.attachActivity("activity-2")
        assertEquals(2, plugin.attachCount)
        assertEquals(1, plugin.detachCount)
        assertEquals(1, plugin.activeActivityCount)
        assertEquals(setOf<Any>("activity-2"), plugin.activeTokens)

        // Teardown detaches activity-2 and notifies app listeners.
        host.onBackground()
        host.onTeardown()
        assertEquals(2, plugin.attachCount)
        assertEquals(2, plugin.detachCount)
        assertEquals(0, plugin.activeActivityCount)
        assertEquals(
            listOf(
                HostLifecycleEvent.Startup,
                HostLifecycleEvent.Foreground,
                HostLifecycleEvent.Background,
                HostLifecycleEvent.Teardown,
            ),
            plugin.lifecycleHistory,
        )
    }
}
