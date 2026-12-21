package dev.perigee.view

import dev.perigee.api.TextRecipe
import dev.perigee.api.TypeRole
import dev.perigee.builtins.generated.AppBarSize
import dev.perigee.builtins.generated.ButtonSize
import dev.perigee.builtins.generated.ButtonVariant
import dev.perigee.builtins.generated.FabMenuVariant
import dev.perigee.builtins.generated.SliderSize
import dev.perigee.builtins.generated.SplitButtonSize
import dev.perigee.builtins.generated.SplitButtonVariant
import kotlin.test.Test
import kotlin.test.assertContentEquals
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue

class ExpressiveCompositesTest {
    @Test
    fun app_bars_frame_the_title_by_size_and_subtitle() {
        val small = VIEW_APP_BAR_METRICS.getValue("app_bar.small")
        assertEquals(64f, small.minHeight)
        assertEquals(18f, small.inset.top)
        assertEquals(64f, small.inset.top + 28f + small.inset.bottom)

        val medium = VIEW_APP_BAR_METRICS.getValue("app_bar.medium")
        assertEquals(112f, medium.inset.top + 36f + medium.inset.bottom)
        assertEquals(24f, medium.inset.bottom)
        val mediumSub = VIEW_APP_BAR_METRICS.getValue("app_bar.medium.subtitle")
        assertEquals(136f, mediumSub.inset.top + 36f + mediumSub.inset.bottom)
        assertEquals(24f + 20f, mediumSub.inset.bottom)

        val large = VIEW_APP_BAR_METRICS.getValue("app_bar.large")
        assertEquals(120f, large.inset.top + 44f + large.inset.bottom)
        val largeSub = VIEW_APP_BAR_METRICS.getValue("app_bar.large.subtitle")
        assertEquals(152f, largeSub.inset.top + 44f + largeSub.inset.bottom)

        // The title is measured and drawn in the size's own type.
        val styled = resolveTextStyle(TextRecipe(TypeRole.Title, control = "app_bar.large"), ViewTextStyles.Default, VIEW_APP_BAR_METRICS)
        assertEquals(36f, styled.fontSizeSp)
        assertEquals(44f, styled.lineHeightSp)
        assertEquals(appBarMetricKey(AppBarSize.Medium, true), "app_bar.medium.subtitle")
    }

    @Test
    fun connected_buttons_round_only_their_outer_corners() {
        val d = 2f
        val h = 80f
        val first = connectedButtonRadii(ConnectedPosition.First, h, d, pressed = 0f, checked = false, rtl = false)
        assertContentEquals(floatArrayOf(40f, 40f, 16f, 16f, 16f, 16f, 40f, 40f), first)
        val middlePressed = connectedButtonRadii(ConnectedPosition.Middle, h, d, pressed = 1f, checked = false, rtl = false)
        assertContentEquals(FloatArray(8) { 8f }, middlePressed)
        val lastChecked = connectedButtonRadii(ConnectedPosition.Last, h, d, pressed = 0f, checked = true, rtl = false)
        assertContentEquals(FloatArray(8) { 40f }, lastChecked)
        // Right to left, the first button's round side is on the right.
        val firstRtl = connectedButtonRadii(ConnectedPosition.First, h, d, pressed = 0f, checked = false, rtl = true)
        assertContentEquals(floatArrayOf(16f, 16f, 40f, 40f, 40f, 40f, 16f, 16f), firstRtl)
        assertContentEquals(FloatArray(8) { 40f }, connectedButtonRadii(ConnectedPosition.Only, h, d, 0f, false, false))
    }

    @Test
    fun menu_entries_split_into_groups_at_dashes() {
        assertEquals(listOf(listOf(0, 1), listOf(3)), menuGroups(listOf("Cut", "Copy", "-", "Paste")))
        assertEquals(listOf(listOf(1)), menuGroups(listOf("-", "Only", "-", "-")))
        assertTrue(menuGroups(emptyList()).isEmpty())
    }

    @Test
    fun sized_controls_publish_their_frames() {
        val button = Material3ButtonBinding.metrics
        assertEquals(24f + 20f + 8f, button.getValue("button.filled.icon").inset.start)
        assertEquals(48f + 32f + 12f, button.getValue("button.tonal.large.icon").inset.start)
        assertEquals(24f + 18f + 6f, ViewButtonBinding.metrics.getValue("button.filled.icon").inset.start)
        assertEquals(
            Material3ButtonSizeSpec.of(ButtonSize.Large).heightDp,
            button.getValue(material3ButtonMetricKey(ButtonVariant.Filled, ButtonSize.Large)).minHeight,
        )

        val split = Material3SplitButtonBinding.metrics
        assertFalse("split_button.filled.small" in split, "the default size keeps the shared frame")
        val large = split.getValue("split_button.filled.large")
        assertEquals(96f, large.minHeight)
        assertEquals(48f, large.inset.start)
        assertEquals(48f + 2f + 96f, large.inset.end)
        assertEquals(136f, Material3SplitButtonSizeSpec.of(SplitButtonSize.Xlarge).trailingWidthDp)
        assertEquals(48f, Material3SplitButtonSizeSpec.of(SplitButtonSize.Xsmall).trailingWidthDp)
        assertEquals(material3SplitButtonMetricKey(SplitButtonVariant.Tonal, SplitButtonSize.Medium), "split_button.tonal.medium")

        val slider = Material3SliderBinding.metrics
        assertEquals(48f, slider.getValue("slider").minHeight)
        assertEquals(108f, slider.getValue("slider.xlarge").minHeight)
        assertFalse("slider.xsmall" in slider)
        assertEquals(40f, Material3SliderSizeSpec.of(SliderSize.Medium).trackDp)

        assertEquals(80f, VIEW_FAB_METRICS.getValue("fab.medium").minHeight)
        assertEquals(56f, VIEW_FAB_METRICS.getValue("fab.baseline").minHeight)
    }

    @Test
    fun fab_menu_colors_follow_the_variant() {
        val tokens = Material3ColorTokens.resolve(ViewTheme.root { ViewPalette.Material3Light })
        val primary = resolveFabMenuColors(FabMenuVariant.Primary, tokens)
        assertEquals(tokens.primaryContainer, primary.item)
        assertEquals(tokens.primaryContainer, primary.closed)
        assertEquals(tokens.primary, primary.open)
        assertEquals(tokens.onPrimary, primary.onOpen)
        val tertiary = resolveFabMenuColors(FabMenuVariant.Tertiary, tokens)
        assertEquals(tokens.tertiaryContainer, tertiary.item)
        assertEquals(tokens.tertiary, tertiary.open)
    }
}
