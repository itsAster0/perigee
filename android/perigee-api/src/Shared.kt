package dev.perigee.api

public enum class RoleOverride { Auto, None, Button, Heading, Image, Link, Tab, Tablist }

public enum class Checked { None, Off, On, Mixed }

public enum class Live { Off, Polite, Assertive }

public enum class ShapeKind { Rect, Pill, Cookie9, Cookie7, Sunny, Clover4, SoftBurst }

public enum class BorderStyle { Solid, Dashed }

/** What every component accepts besides its own properties. Layout's part stays in the engine. */
public data class SharedProps(
    val background: ColorValue? = null,
    val borderWidth: Double = 0.0,
    val borderColor: ColorValue? = null,
    val radius: Double = 0.0,
    val opacity: Double = 1.0,
    val clip: Boolean = false,
    val elevation: Double = 0.0,
    val shape: ShapeKind = ShapeKind.Rect,
    val radiusTopStart: Double? = null,
    val radiusTopEnd: Double? = null,
    val radiusBottomStart: Double? = null,
    val radiusBottomEnd: Double? = null,
    val borderStyle: BorderStyle = BorderStyle.Solid,
    val borderDash: Double = 6.0,
    val borderGap: Double = 4.0,
    val label: String? = null,
    val value: String? = null,
    val role: RoleOverride = RoleOverride.Auto,
    val selected: Boolean = false,
    val checked: Checked = Checked.None,
    val hidden: Boolean = false,
    val group: Boolean = false,
    val live: Live = Live.Off,
    val scopes: List<ColorScope> = emptyList(),
    val displayScale: Double = 1.0,
) {
    public fun set(id: Int, value: PropValue): SharedProps = when (id) {
        0x8201 -> copy(background = value.color())
        0x8202 -> copy(borderWidth = value.number())
        0x8203 -> copy(borderColor = value.color())
        0x8204 -> copy(radius = value.number())
        0x8205 -> copy(opacity = value.number())
        0x8206 -> copy(clip = value.bool())
        0x8207 -> copy(elevation = value.number())
        0x8208 -> copy(shape = value.choice(ShapeKind.entries))
        0x8209 -> copy(radiusTopStart = value.number())
        0x820A -> copy(radiusTopEnd = value.number())
        0x820B -> copy(radiusBottomStart = value.number())
        0x820C -> copy(radiusBottomEnd = value.number())
        0x820D -> copy(borderStyle = value.choice(BorderStyle.entries))
        0x820E -> copy(borderDash = value.number())
        0x820F -> copy(borderGap = value.number())
        0x9001 -> copy(label = value.string())
        0x9002 -> copy(value = value.string())
        0x9003 -> copy(role = value.choice(RoleOverride.entries))
        0x9004 -> copy(selected = value.bool())
        0x9005 -> copy(checked = value.choice(Checked.entries))
        0x9006 -> copy(hidden = value.bool())
        0x9007 -> copy(group = value.bool())
        0x9008 -> copy(live = value.choice(Live.entries))
        0xA001 -> copy(scopes = value.scopes())
        0xA002 -> copy(displayScale = value.number())
        in LAYOUT -> this
        else -> throw UnknownPropException("every component", id)
    }

    public fun reset(id: Int): SharedProps = when (id) {
        0x8201 -> copy(background = null)
        0x8202 -> copy(borderWidth = 0.0)
        0x8203 -> copy(borderColor = null)
        0x8204 -> copy(radius = 0.0)
        0x8205 -> copy(opacity = 1.0)
        0x8206 -> copy(clip = false)
        0x8207 -> copy(elevation = 0.0)
        0x8208 -> copy(shape = ShapeKind.Rect)
        0x8209 -> copy(radiusTopStart = null)
        0x820A -> copy(radiusTopEnd = null)
        0x820B -> copy(radiusBottomStart = null)
        0x820C -> copy(radiusBottomEnd = null)
        0x820D -> copy(borderStyle = BorderStyle.Solid)
        0x820E -> copy(borderDash = 6.0)
        0x820F -> copy(borderGap = 4.0)
        0x9001 -> copy(label = null)
        0x9002 -> copy(value = null)
        0x9003 -> copy(role = RoleOverride.Auto)
        0x9004 -> copy(selected = false)
        0x9005 -> copy(checked = Checked.None)
        0x9006 -> copy(hidden = false)
        0x9007 -> copy(group = false)
        0x9008 -> copy(live = Live.Off)
        0xA001 -> copy(scopes = emptyList())
        0xA002 -> copy(displayScale = 1.0)
        in LAYOUT -> this
        else -> throw UnknownPropException("every component", id)
    }

    public companion object {
        /** Smaller IDs belong to the component. */
        public const val FIRST: Int = 0x8000

        private val LAYOUT = (0x8001..0x800A).toSet() + (0x8101..0x8114)
    }
}
