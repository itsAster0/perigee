package dev.perigee.api

public enum class RoleOverride { Auto, None, Button, Heading, Image, Link, Tab, Tablist, Radio }

public enum class Checked { None, Off, On, Mixed }

public enum class Live { Off, Polite, Assertive }

public enum class ShapeKind {
    Rect,
    Pill,
    Cookie9,
    Cookie7,
    Sunny,
    Clover4,
    SoftBurst,
    Cookie12,
    Cookie4,
    Cookie6,
    Clover8,
    Oval,
    Diamond,
    Pentagon,
    Gem,
    Flower,
    Burst,
    Heart,
}

public enum class BorderStyle { Solid, Dashed }

public enum class TransitionPreset {
    None,
    FastSpatial,
    DefaultSpatial,
    SlowSpatial,
    FastEffects,
    DefaultEffects,
    SlowEffects,
}

/** How a looping `transition` runs. */
public enum class TransitionRepeat { None, Reverse, Restart }

/** The one-shot effect that plays when `pulse_key` changes. */
public enum class PulseEffect { Pop, Flash }

/** How a branch arrives or leaves. */
public enum class PresenceEffect { None, Fade, Scale, SlideX, SlideY, Expand }

/** Which way a keyed swap moves. [None] for branches that leave the way they came. */
public enum class SwapDirection { None, Forward, Backward }

/** A theme's own spring for one motion token. A null half keeps the outer theme's value. */
public data class SpringOverride(val damping: Double? = null, val stiffness: Double? = null)

/** The motion half of [SharedProps]: loops, pulses, presence and a theme's own springs. */
public data class MotionProps(
    val repeat: TransitionRepeat = TransitionRepeat.None,
    val layout: TransitionPreset = TransitionPreset.None,
    val pulseKey: String? = null,
    val pulse: PulseEffect = PulseEffect.Pop,
    val enter: PresenceEffect = PresenceEffect.None,
    val exit: PresenceEffect = PresenceEffect.None,
    val presenceSpec: TransitionPreset = TransitionPreset.None,
    val swapDirection: SwapDirection = SwapDirection.None,
    /** What `Theme({ motion })` replaces, by token. */
    val springs: Map<TransitionPreset, SpringOverride> = emptyMap(),
) {
    /** The value after setting [id], or null when [id] isn't a motion prop. */
    internal fun set(id: Int, value: PropValue): MotionProps? = when (id) {
        0x8230 -> copy(repeat = value.choice(TransitionRepeat.entries))
        0x8231 -> copy(layout = value.choice(TransitionPreset.entries))
        0x8232 -> copy(pulseKey = value.string())
        0x8233 -> copy(pulse = value.choice(PulseEffect.entries))
        in SPRINGS -> withSpring(id, value.number())
        0xA020 -> copy(enter = value.choice(PresenceEffect.entries))
        0xA021 -> copy(exit = value.choice(PresenceEffect.entries))
        0xA022 -> copy(presenceSpec = value.choice(TransitionPreset.entries))
        0xA023 -> copy(swapDirection = value.choice(SwapDirection.entries))
        else -> null
    }

    /** The value after resetting [id], or null when [id] isn't a motion prop. */
    internal fun reset(id: Int): MotionProps? = when (id) {
        0x8230 -> copy(repeat = TransitionRepeat.None)
        0x8231 -> copy(layout = TransitionPreset.None)
        0x8232 -> copy(pulseKey = null)
        0x8233 -> copy(pulse = PulseEffect.Pop)
        in SPRINGS -> withSpring(id, null)
        0xA020 -> copy(enter = PresenceEffect.None)
        0xA021 -> copy(exit = PresenceEffect.None)
        0xA022 -> copy(presenceSpec = TransitionPreset.None)
        0xA023 -> copy(swapDirection = SwapDirection.None)
        else -> null
    }

    private fun withSpring(id: Int, value: Double?): MotionProps {
        val at = id - SPRINGS.first
        val token = TransitionPreset.entries[at / 2 + 1]
        val old = springs[token] ?: SpringOverride()
        val next = if (at % 2 == 0) old.copy(damping = value) else old.copy(stiffness = value)
        return copy(springs = if (next == SpringOverride()) springs - token else springs + (token to next))
    }

    public companion object {
        public val None: MotionProps = MotionProps()

        /** Damping and stiffness for each token, in the order of [TransitionPreset]. */
        private val SPRINGS = 0xA010..0xA01B
    }
}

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
    val translateX: Double = 0.0,
    val translateY: Double = 0.0,
    val scaleX: Double = 1.0,
    val scaleY: Double = 1.0,
    val rotation: Double = 0.0,
    val ripple: Boolean = false,
    val rippleColor: ColorValue? = null,
    val transition: TransitionPreset = TransitionPreset.None,
    val backdropBlur: Double = 0.0,
    val pressedScale: Double? = null,
    val pressedRadius: Double? = null,
    val pressedOpacity: Double? = null,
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
    val motion: MotionProps = MotionProps.None,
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
        0x8210 -> copy(translateX = value.number())
        0x8211 -> copy(translateY = value.number())
        0x8212 -> copy(scaleX = value.number())
        0x8213 -> copy(scaleY = value.number())
        0x8214 -> copy(rotation = value.number())
        0x8215 -> copy(ripple = value.bool())
        0x8216 -> copy(rippleColor = value.color())
        0x8217 -> copy(transition = value.choice(TransitionPreset.entries))
        0x8218 -> copy(backdropBlur = value.number())
        0x8219 -> copy(pressedScale = value.number())
        0x821A -> copy(pressedRadius = value.number())
        0x821B -> copy(pressedOpacity = value.number())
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
        else -> motion.set(id, value)?.let { copy(motion = it) }
            ?: if (isLayoutId(id)) this else throw UnknownPropException("every component", id)
    }

    /** Applies all shared props (`id >= FIRST`) in [props] with at most one allocation. */
    public fun applyShared(props: Map<Int, PropValue>): SharedProps {
        var bg = background
        var bw = borderWidth
        var bc = borderColor
        var rad = radius
        var op = opacity
        var cl = clip
        var el = elevation
        var sh = shape
        var rts = radiusTopStart
        var rte = radiusTopEnd
        var rbs = radiusBottomStart
        var rbe = radiusBottomEnd
        var bs = borderStyle
        var bd = borderDash
        var bgap = borderGap
        var tx = translateX
        var ty = translateY
        var sx = scaleX
        var sy = scaleY
        var rot = rotation
        var rip = ripple
        var ripCol = rippleColor
        var tr = transition
        var blur = backdropBlur
        var pScale = pressedScale
        var pRad = pressedRadius
        var pOp = pressedOpacity
        var lbl = label
        var vl = value
        var rl = role
        var sel = selected
        var chk = checked
        var hid = hidden
        var grp = group
        var lv = live
        var scp = scopes
        var ds = displayScale
        var mo = motion
        var changed = false
        for ((id, v) in props) {
            if (id < FIRST) continue
            when (id) {
                0x8201 -> { bg = v.color(); changed = true }
                0x8202 -> { bw = v.number(); changed = true }
                0x8203 -> { bc = v.color(); changed = true }
                0x8204 -> { rad = v.number(); changed = true }
                0x8205 -> { op = v.number(); changed = true }
                0x8206 -> { cl = v.bool(); changed = true }
                0x8207 -> { el = v.number(); changed = true }
                0x8208 -> { sh = v.choice(ShapeKind.entries); changed = true }
                0x8209 -> { rts = v.number(); changed = true }
                0x820A -> { rte = v.number(); changed = true }
                0x820B -> { rbs = v.number(); changed = true }
                0x820C -> { rbe = v.number(); changed = true }
                0x820D -> { bs = v.choice(BorderStyle.entries); changed = true }
                0x820E -> { bd = v.number(); changed = true }
                0x820F -> { bgap = v.number(); changed = true }
                0x8210 -> { tx = v.number(); changed = true }
                0x8211 -> { ty = v.number(); changed = true }
                0x8212 -> { sx = v.number(); changed = true }
                0x8213 -> { sy = v.number(); changed = true }
                0x8214 -> { rot = v.number(); changed = true }
                0x8215 -> { rip = v.bool(); changed = true }
                0x8216 -> { ripCol = v.color(); changed = true }
                0x8217 -> { tr = v.choice(TransitionPreset.entries); changed = true }
                0x8218 -> { blur = v.number(); changed = true }
                0x8219 -> { pScale = v.number(); changed = true }
                0x821A -> { pRad = v.number(); changed = true }
                0x821B -> { pOp = v.number(); changed = true }
                0x9001 -> { lbl = v.string(); changed = true }
                0x9002 -> { vl = v.string(); changed = true }
                0x9003 -> { rl = v.choice(RoleOverride.entries); changed = true }
                0x9004 -> { sel = v.bool(); changed = true }
                0x9005 -> { chk = v.choice(Checked.entries); changed = true }
                0x9006 -> { hid = v.bool(); changed = true }
                0x9007 -> { grp = v.bool(); changed = true }
                0x9008 -> { lv = v.choice(Live.entries); changed = true }
                0xA001 -> { scp = v.scopes(); changed = true }
                0xA002 -> { ds = v.number(); changed = true }
                else -> {
                    val next = mo.set(id, v)
                    if (next != null) {
                        mo = next
                        changed = true
                    } else if (!isLayoutId(id)) {
                        throw UnknownPropException("every component", id)
                    }
                }
            }
        }
        return if (!changed) this else SharedProps(
            background = bg,
            borderWidth = bw,
            borderColor = bc,
            radius = rad,
            opacity = op,
            clip = cl,
            elevation = el,
            shape = sh,
            radiusTopStart = rts,
            radiusTopEnd = rte,
            radiusBottomStart = rbs,
            radiusBottomEnd = rbe,
            borderStyle = bs,
            borderDash = bd,
            borderGap = bgap,
            translateX = tx,
            translateY = ty,
            scaleX = sx,
            scaleY = sy,
            rotation = rot,
            ripple = rip,
            rippleColor = ripCol,
            transition = tr,
            backdropBlur = blur,
            pressedScale = pScale,
            pressedRadius = pRad,
            pressedOpacity = pOp,
            label = lbl,
            value = vl,
            role = rl,
            selected = sel,
            checked = chk,
            hidden = hid,
            group = grp,
            live = lv,
            scopes = scp,
            displayScale = ds,
            motion = mo,
        )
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
        0x8210 -> copy(translateX = 0.0)
        0x8211 -> copy(translateY = 0.0)
        0x8212 -> copy(scaleX = 1.0)
        0x8213 -> copy(scaleY = 1.0)
        0x8214 -> copy(rotation = 0.0)
        0x8215 -> copy(ripple = false)
        0x8216 -> copy(rippleColor = null)
        0x8217 -> copy(transition = TransitionPreset.None)
        0x8218 -> copy(backdropBlur = 0.0)
        0x8219 -> copy(pressedScale = null)
        0x821A -> copy(pressedRadius = null)
        0x821B -> copy(pressedOpacity = null)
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
        else -> motion.reset(id)?.let { copy(motion = it) }
            ?: if (isLayoutId(id)) this else throw UnknownPropException("every component", id)
    }

    public companion object {
        /** Smaller IDs belong to the component. */
        public const val FIRST: Int = 0x8000

        private fun isLayoutId(id: Int): Boolean = id in 0x8001..0x800A || id in 0x8101..0x8114
    }
}
