package dev.perigee.view

import android.animation.ValueAnimator
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.ColorFilter
import android.graphics.Paint
import android.graphics.PixelFormat
import android.graphics.Rect
import android.graphics.drawable.Drawable
import android.os.Build
import android.view.Choreographer
import android.view.View
import android.view.ViewGroup
import android.view.animation.AnimationUtils
import dev.perigee.api.PresenceEffect
import dev.perigee.api.PulseEffect
import dev.perigee.api.SharedProps
import dev.perigee.api.SpringOverride
import dev.perigee.api.SwapDirection
import dev.perigee.api.TransitionPreset
import dev.perigee.api.TransitionRepeat
import kotlin.math.PI
import kotlin.math.abs
import kotlin.math.cos
import kotlin.math.exp
import kotlin.math.max
import kotlin.math.min
import kotlin.math.sin
import kotlin.math.sqrt

// Motion for retained Views. The springs are plain math; one Choreographer callback steps them all.

/**
 * The springs behind the motion tokens, after every `Theme({ motion })` around a node.
 * Reduced motion is the system's animator scale: at zero, every spring here snaps.
 */
internal data class ViewMotionScheme(
    val fastSpatial: Material3SpringSpec = Material3MotionScheme.ExpressiveFastSpatial,
    val defaultSpatial: Material3SpringSpec = Material3MotionScheme.ExpressiveDefaultSpatial,
    val slowSpatial: Material3SpringSpec = Material3MotionScheme.ExpressiveSlowSpatial,
    val fastEffects: Material3SpringSpec = Material3MotionScheme.ExpressiveFastEffects,
    val defaultEffects: Material3SpringSpec = Material3MotionScheme.ExpressiveDefaultEffects,
    val slowEffects: Material3SpringSpec = Material3MotionScheme.ExpressiveSlowEffects,
) {
    /** The spring for [preset], or null for a change that shouldn't animate. */
    fun spec(preset: TransitionPreset): Material3SpringSpec? = when (preset) {
        TransitionPreset.None -> null
        TransitionPreset.FastSpatial -> fastSpatial
        TransitionPreset.DefaultSpatial -> defaultSpatial
        TransitionPreset.SlowSpatial -> slowSpatial
        TransitionPreset.FastEffects -> fastEffects
        TransitionPreset.DefaultEffects -> defaultEffects
        TransitionPreset.SlowEffects -> slowEffects
    }

    fun with(springs: Map<TransitionPreset, SpringOverride>): ViewMotionScheme {
        if (springs.isEmpty()) return this
        fun pick(preset: TransitionPreset, base: Material3SpringSpec): Material3SpringSpec {
            val change = springs[preset] ?: return base
            return Material3SpringSpec(
                dampingRatio = change.damping?.toFloat() ?: base.dampingRatio,
                stiffness = change.stiffness?.toFloat() ?: base.stiffness,
            )
        }
        return ViewMotionScheme(
            fastSpatial = pick(TransitionPreset.FastSpatial, fastSpatial),
            defaultSpatial = pick(TransitionPreset.DefaultSpatial, defaultSpatial),
            slowSpatial = pick(TransitionPreset.SlowSpatial, slowSpatial),
            fastEffects = pick(TransitionPreset.FastEffects, fastEffects),
            defaultEffects = pick(TransitionPreset.DefaultEffects, defaultEffects),
            slowEffects = pick(TransitionPreset.SlowEffects, slowEffects),
        )
    }

    companion object {
        val Default = ViewMotionScheme()
    }
}

/**
 * One value on a damped spring, stepped with the exact solution, so long frames stay stable.
 * Changing [target] on the way keeps the value and its velocity.
 */
internal class ViewSpring(var value: Float, private val threshold: Float) {
    var target: Float = value
    var velocity: Float = 0f

    val settled: Boolean get() = value == target && velocity == 0f

    fun snapTo(to: Float) {
        value = to
        target = to
        velocity = 0f
    }

    /** Moves [dt] seconds ahead. Returns whether it is still moving. */
    fun step(spec: Material3SpringSpec, dt: Float): Boolean {
        if (settled) return false
        if (dt <= 0f) return true
        val zeta = spec.dampingRatio.toDouble().coerceAtLeast(0.05)
        val omega = sqrt(spec.stiffness.toDouble().coerceAtLeast(1.0))
        val t = dt.toDouble()
        val x0 = (value - target).toDouble()
        val v0 = velocity.toDouble()
        val x: Double
        val v: Double
        if (zeta < 1.0 - 1e-4) {
            val wd = omega * sqrt(1.0 - zeta * zeta)
            val a = x0
            val b = (v0 + zeta * omega * x0) / wd
            val decay = exp(-zeta * omega * t)
            val c = cos(wd * t)
            val s = sin(wd * t)
            x = decay * (a * c + b * s)
            v = decay * (wd * (b * c - a * s) - zeta * omega * (a * c + b * s))
        } else if (zeta > 1.0 + 1e-4) {
            val root = sqrt(zeta * zeta - 1.0)
            val r1 = -omega * (zeta - root)
            val r2 = -omega * (zeta + root)
            val b = (v0 - r1 * x0) / (r2 - r1)
            val a = x0 - b
            val e1 = a * exp(r1 * t)
            val e2 = b * exp(r2 * t)
            x = e1 + e2
            v = r1 * e1 + r2 * e2
        } else {
            val b = v0 + omega * x0
            val decay = exp(-omega * t)
            x = decay * (x0 + b * t)
            v = decay * (b - omega * (x0 + b * t))
        }
        if (abs(x) < threshold && abs(v) < threshold * VELOCITY_THRESHOLD) {
            snapTo(target)
            return false
        }
        value = (target + x).toFloat()
        velocity = v.toFloat()
        return true
    }

    private companion object {
        /** Thresholds per second at which a spring counts as standing still. */
        const val VELOCITY_THRESHOLD = 60f
    }
}

/** Steps everything that moves, once per frame, on the main thread. */
internal object ViewFrameClock : Choreographer.FrameCallback {
    fun interface Listener {
        /** Moves [dt] seconds ahead. Returns whether to call again. */
        fun onFrame(dt: Float): Boolean
    }

    private val listeners = ArrayList<Listener>()
    private var lastNanos = 0L
    private var posted = false

    fun start(listener: Listener) {
        if (listeners.none { it === listener }) listeners += listener
        if (!posted) {
            posted = true
            // The change that starts a spring is drawn in this frame, so time starts with it.
            lastNanos = AnimationUtils.currentAnimationTimeMillis() * 1_000_000L
            Choreographer.getInstance().postFrameCallback(this)
        }
    }

    fun stop(listener: Listener) {
        listeners.removeAll { it === listener }
    }

    override fun doFrame(frameTimeNanos: Long) {
        posted = false
        val dt = ((frameTimeNanos - lastNanos) / 1e9f).coerceIn(0f, MAX_FRAME_SEC) / durationScale()
        lastNanos = frameTimeNanos
        for (listener in listeners.toList()) {
            if (!listener.onFrame(dt)) stop(listener)
        }
        if (listeners.isNotEmpty() && !posted) {
            posted = true
            Choreographer.getInstance().postFrameCallback(this)
        }
    }

    private fun durationScale(): Float =
        if (Build.VERSION.SDK_INT >= 33) ValueAnimator.getDurationScale().coerceAtLeast(0.01f) else 1f

    /** A stalled main thread must not make a spring jump. */
    private const val MAX_FRAME_SEC = 0.064f
}

/** A single spring for a control's own drawing, such as an indicator or a fraction. */
internal class ViewSpringAnimation(
    initial: Float,
    threshold: Float,
    private val onUpdate: (Float) -> Unit,
) : ViewFrameClock.Listener {
    private val spring = ViewSpring(initial, threshold)
    private var spec = Material3MotionScheme.ExpressiveDefaultSpatial

    val value: Float get() = spring.value
    val target: Float get() = spring.target
    val velocity: Float get() = spring.velocity
    val isRunning: Boolean get() = !spring.settled

    fun animateTo(target: Float, spec: Material3SpringSpec) {
        if (!canRunViewAnimators()) {
            snapTo(target)
            return
        }
        this.spec = spec
        spring.target = target
        if (!spring.settled) ViewFrameClock.start(this)
    }

    fun snapTo(to: Float) {
        val changed = spring.value != to
        spring.snapTo(to)
        ViewFrameClock.stop(this)
        if (changed) onUpdate(to)
    }

    /** Goes to the end at once, for a View that leaves the window. */
    fun finish() = snapTo(spring.target)

    /** Starts the next change from [from] without drawing it. */
    fun snapQuietly(from: Float) = spring.snapTo(from)

    /** Stays where it is, because a finger took over. */
    fun cancel() {
        spring.snapTo(spring.value)
        ViewFrameClock.stop(this)
    }

    override fun onFrame(dt: Float): Boolean {
        val moving = spring.step(spec, dt)
        onUpdate(spring.value)
        return moving
    }
}

/** Where a branch is on its way in (1 is there) or out (0 is gone). Pure, so tests can read it. */
internal data class PresenceFrame(
    val alpha: Float,
    val translationX: Float,
    val translationY: Float,
    val scale: Float,
    /** The share of the height that shows. */
    val reveal: Float,
)

/** The direction a branch comes from: 1 from the end or below, -1 from the start or above. */
internal fun presenceSide(direction: SwapDirection, leaving: Boolean): Int = when (direction) {
    SwapDirection.None -> 1
    SwapDirection.Forward -> if (leaving) -1 else 1
    SwapDirection.Backward -> if (leaving) 1 else -1
}

internal fun presenceFrame(
    effect: PresenceEffect,
    progress: Float,
    side: Int,
    width: Int,
    height: Int,
    density: Float,
    rtl: Boolean,
): PresenceFrame {
    val alpha = progress.coerceIn(0f, 1f)
    val away = 1f - progress
    val reach = 96f * density
    return when (effect) {
        PresenceEffect.None -> PresenceFrame(1f, 0f, 0f, 1f, 1f)
        PresenceEffect.Fade -> PresenceFrame(alpha, 0f, 0f, 1f, 1f)
        PresenceEffect.Scale -> PresenceFrame(alpha, 0f, 0f, 1f - 0.2f * away, 1f)
        PresenceEffect.SlideX ->
            PresenceFrame(alpha, away * min(width.toFloat(), reach) * side * (if (rtl) -1 else 1), 0f, 1f, 1f)
        PresenceEffect.SlideY -> PresenceFrame(alpha, 0f, away * min(height.toFloat(), reach) * side, 1f, 1f)
        PresenceEffect.Expand -> PresenceFrame(alpha, 0f, 0f, 1f, progress.coerceAtLeast(0f))
    }
}

/** The spring for a branch: its own, or one that suits the effect. */
internal fun ViewMotionScheme.presenceSpec(effect: PresenceEffect, preset: TransitionPreset): Material3SpringSpec =
    spec(preset) ?: if (effect == PresenceEffect.Fade) defaultEffects else defaultSpatial

/** Seconds one leg of a loop takes: about as long as the token's spring looks busy, times three. */
internal fun loopLegSeconds(spec: Material3SpringSpec): Float =
    (28f / sqrt(spec.stiffness.coerceAtLeast(1f))).coerceIn(0.2f, 6f)

/** How much of the style a loop shows after [seconds]: 0 is the plain look, 1 the style. */
internal fun loopPhase(repeat: TransitionRepeat, seconds: Float, leg: Float): Float = when (repeat) {
    TransitionRepeat.None -> 1f
    TransitionRepeat.Restart -> (seconds / leg) % 1f
    TransitionRepeat.Reverse -> (0.5 - 0.5 * cos(PI * seconds / leg)).toFloat()
}

/**
 * Everything that moves one View: its style's transition or loop, its press feedback, its way in,
 * layout changes and pulses. Each part keeps its own springs, and [render] combines them.
 */
internal class ViewMotion private constructor(private val view: View) :
    ViewFrameClock.Listener, View.OnAttachStateChangeListener {
    private val alpha = ViewSpring(1f, 0.004f)
    private val translationX = ViewSpring(0f, 0.5f)
    private val translationY = ViewSpring(0f, 0.5f)
    private val scaleX = ViewSpring(1f, 0.002f)
    private val scaleY = ViewSpring(1f, 0.002f)
    private val rotation = ViewSpring(0f, 0.1f)
    private var styleSpec = Material3MotionScheme.ExpressiveDefaultSpatial
    private var styled = false

    private var pressScale = 1f
    private var pressAlpha = 1f

    private var repeat = TransitionRepeat.None
    private var loopLeg = 1f
    private var loopTime = 0f

    private val presence = ViewSpring(1f, 0.002f)
    private var presenceEffect = PresenceEffect.None
    private var presenceSpec = Material3MotionScheme.ExpressiveDefaultSpatial
    private var side = 1
    private var density = 1f
    private var rtl = false
    private var clipped = false
    private val clip = Rect()

    // How far the View still is from where layout put it, and by how much its size differs.
    private val offsetX = ViewSpring(0f, 0.5f)
    private val offsetY = ViewSpring(0f, 0.5f)
    private val extraWidth = ViewSpring(0f, 0.5f)
    private val extraHeight = ViewSpring(0f, 0.5f)
    private var layoutSpec = Material3MotionScheme.ExpressiveDefaultSpatial
    /** The token for this View's own layout changes, or null when it jumps. */
    private var ownLayoutSpec: Material3SpringSpec? = null

    private var pulseKey: String? = null
    private var pulseEffect = PulseEffect.Pop
    private val pulse = ViewSpring(0f, 0.002f)
    private var pulseSpec = Material3MotionScheme.ExpressiveFastSpatial

    private val canAnimate: Boolean get() = view.isAttachedToWindow && canRunViewAnimators()

    private fun setStyle(shared: SharedProps, theme: ViewTheme, density: Float, press: Float, pressOpacity: Float) {
        val motion = shared.motion
        val scheme = theme.motion
        this.density = density
        pressScale = press
        pressAlpha = pressOpacity
        alpha.target = shared.opacity.toFloat().coerceIn(0f, 1f)
        translationX.target = shared.translateX.toFloat() * density
        translationY.target = shared.translateY.toFloat() * density
        scaleX.target = shared.scaleX.toFloat()
        scaleY.target = shared.scaleY.toFloat()
        rotation.target = shared.rotation.toFloat()

        val nextRepeat = if (canRunViewAnimators()) motion.repeat else TransitionRepeat.None
        if (nextRepeat != repeat) loopTime = 0f
        repeat = nextRepeat
        loopLeg = loopLegSeconds(scheme.spec(shared.transition) ?: scheme.slowEffects)

        val spec = scheme.spec(shared.transition)
        if (spec == null || !styled || !canAnimate || repeat != TransitionRepeat.None) {
            for (spring in styleSprings) spring.snapTo(spring.target)
        } else {
            styleSpec = spec
        }

        ownLayoutSpec = scheme.spec(motion.layout)

        if (styled && motion.pulseKey != null && motion.pulseKey != pulseKey && canAnimate) {
            pulseEffect = motion.pulse
            when (motion.pulse) {
                PulseEffect.Pop -> {
                    pulseSpec = scheme.fastSpatial
                    // A kick, not a jump: the spring peaks near an eighth of the size.
                    pulse.velocity = 0.22f * sqrt(pulseSpec.stiffness)
                }
                PulseEffect.Flash -> {
                    pulseSpec = scheme.slowEffects
                    pulse.value = 1f
                    pulse.velocity = 0f
                }
            }
        }
        pulseKey = motion.pulseKey
        styled = true
        render()
        startIfMoving()
    }

    private val styleSprings get() = arrayOf(alpha, translationX, translationY, scaleX, scaleY, rotation)

    private fun setPress(scale: Float, opacity: Float) {
        pressScale = scale
        pressAlpha = opacity
        render()
    }

    /** Starts the way in, before the first frame that shows the View. */
    private fun enter(shared: SharedProps, theme: ViewTheme, rtl: Boolean) {
        val effect = shared.motion.enter
        if (effect == PresenceEffect.None || !canRunViewAnimators()) return
        presenceEffect = effect
        presenceSpec = theme.motion.presenceSpec(effect, shared.motion.presenceSpec)
        side = presenceSide(shared.motion.swapDirection, leaving = false)
        this.rtl = rtl
        presence.snapTo(0f)
        presence.target = 1f
        render()
        ViewFrameClock.start(this)
    }

    /**
     * Layout moved the View by [dx], [dy] and changed its size by [dw], [dh]. It starts from where
     * it was, and a second change on the way keeps the speed it has.
     */
    private fun layoutChanged(dx: Int, dy: Int, dw: Int, dh: Int, spec: Material3SpringSpec) {
        layoutSpec = spec
        offsetX.value -= dx
        offsetY.value -= dy
        if (view is PerigeeCanvasGroup) {
            extraWidth.value -= dw
            extraHeight.value -= dh
        }
        render()
        startIfMoving()
    }

    private fun startIfMoving() {
        val loops = repeat != TransitionRepeat.None
        if (loops || !resting()) ViewFrameClock.start(this)
    }

    private fun resting(): Boolean =
        styleSprings.all { it.settled } && presence.settled && pulse.settled &&
            offsetX.settled && offsetY.settled && extraWidth.settled && extraHeight.settled

    override fun onFrame(dt: Float): Boolean {
        if (!view.isAttachedToWindow) {
            finish()
            return false
        }
        var moving = false
        for (spring in styleSprings) moving = spring.step(styleSpec, dt) || moving
        moving = presence.step(presenceSpec, dt) || moving
        moving = pulse.step(pulseSpec, dt) || moving
        moving = offsetX.step(layoutSpec, dt) || moving
        moving = offsetY.step(layoutSpec, dt) || moving
        moving = extraWidth.step(layoutSpec, dt) || moving
        moving = extraHeight.step(layoutSpec, dt) || moving
        if (repeat != TransitionRepeat.None) {
            // Two legs bring either kind of loop back to its start.
            loopTime = (loopTime + dt) % (2f * loopLeg)
            moving = true
        }
        render()
        return moving
    }

    /** Ends every one-shot at once. A loop goes on when the View is back in a window. */
    private fun finish() {
        for (spring in styleSprings) spring.snapTo(spring.target)
        for (spring in arrayOf(presence, pulse, offsetX, offsetY, extraWidth, extraHeight)) {
            spring.snapTo(spring.target)
        }
        render()
    }

    private fun render() {
        val phase = if (repeat == TransitionRepeat.None) 1f else loopPhase(repeat, loopTime, loopLeg)
        val p = if (presence.settled) {
            ARRIVED
        } else {
            presenceFrame(presenceEffect, presence.value, side, view.width, view.height, density, rtl)
        }
        val pop = if (pulseEffect == PulseEffect.Pop) 1f + pulse.value else 1f
        val flash = if (pulseEffect == PulseEffect.Flash) 1f - 0.6f * pulse.value.coerceIn(0f, 1f) else 1f

        val nextAlpha = (between(1f, alpha.value, phase) * pressAlpha * p.alpha * flash).coerceIn(0f, 1f)
        val nextTx = translationX.value * phase + p.translationX + offsetX.value
        val nextTy = translationY.value * phase + p.translationY + offsetY.value
        val nextSx = between(1f, scaleX.value, phase) * pressScale * p.scale * pop
        val nextSy = between(1f, scaleY.value, phase) * pressScale * p.scale * pop
        val nextRotation = rotation.value * phase
        if (view.alpha != nextAlpha) view.alpha = nextAlpha
        if (view.translationX != nextTx) view.translationX = nextTx
        if (view.translationY != nextTy) view.translationY = nextTy
        if (view.scaleX != nextSx) view.scaleX = nextSx
        if (view.scaleY != nextSy) view.scaleY = nextSy
        if (view.rotation != nextRotation) view.rotation = nextRotation

        if (p.reveal < 1f) {
            clipped = true
            clip.set(0, 0, view.width, (view.height * p.reveal).toInt())
            view.clipBounds = clip
        } else if (clipped) {
            clipped = false
            view.clipBounds = null
        }
        (view as? PerigeeCanvasGroup)?.setVisualExtra(extraWidth.value, extraHeight.value)
    }

    private fun reset() {
        ViewFrameClock.stop(this)
        view.removeOnAttachStateChangeListener(this)
        repeat = TransitionRepeat.None
        if (clipped) view.clipBounds = null
        (view as? PerigeeCanvasGroup)?.setVisualExtra(0f, 0f)
        view.alpha = 1f
        view.translationX = 0f
        view.translationY = 0f
        view.scaleX = 1f
        view.scaleY = 1f
        view.rotation = 0f
    }

    override fun onViewAttachedToWindow(v: View) = startIfMoving()

    override fun onViewDetachedFromWindow(v: View) {
        ViewFrameClock.stop(this)
        finish()
    }

    companion object {
        private val ARRIVED = PresenceFrame(1f, 0f, 0f, 1f, 1f)

        /** View tags need the shape of a resource ID. This one belongs to no resource. */
        private const val TAG = 0x7F5E4D01

        private fun between(from: Float, to: Float, phase: Float): Float = from + (to - from) * phase

        private fun of(view: View): ViewMotion? = view.getTag(TAG) as? ViewMotion

        private fun obtain(view: View): ViewMotion = of(view) ?: ViewMotion(view).also {
            view.setTag(TAG, it)
            view.addOnAttachStateChangeListener(it)
        }

        /** Whether [shared] asks for more than plain View properties. */
        fun moves(shared: SharedProps): Boolean =
            shared.transition != TransitionPreset.None || movesByMotionProps(shared)

        /** Whether a control that only knows opacity needs help to show [shared]. */
        private fun transforms(shared: SharedProps): Boolean =
            shared.translateX != 0.0 || shared.translateY != 0.0 || shared.scaleX != 1.0 ||
                shared.scaleY != 1.0 || shared.rotation != 0.0

        /** Applies the style's opacity and transform, through springs when it has any. */
        fun applyStyle(
            view: View,
            shared: SharedProps,
            theme: ViewTheme,
            density: Float,
            press: Float = 1f,
            pressOpacity: Float = 1f,
        ) {
            if (of(view) != null || moves(shared)) {
                obtain(view).setStyle(shared, theme, density, press, pressOpacity)
                return
            }
            val alpha = (shared.opacity.toFloat().coerceIn(0f, 1f) * pressOpacity).coerceIn(0f, 1f)
            val tx = shared.translateX.toFloat() * density
            val ty = shared.translateY.toFloat() * density
            val sx = shared.scaleX.toFloat() * press
            val sy = shared.scaleY.toFloat() * press
            val rotation = shared.rotation.toFloat()
            if (view.alpha != alpha) view.alpha = alpha
            if (view.translationX != tx) view.translationX = tx
            if (view.translationY != ty) view.translationY = ty
            if (view.scaleX != sx) view.scaleX = sx
            if (view.scaleY != sy) view.scaleY = sy
            if (view.rotation != rotation) view.rotation = rotation
        }

        /** The same for a control's own View, which draws its opacity itself unless it moves. */
        fun applyLeafStyle(view: View, shared: SharedProps, theme: ViewTheme, density: Float) {
            if (of(view) != null || moves(shared) || transforms(shared)) {
                // Its own binding wrote the final opacity just now. The springs start from theirs.
                obtain(view).setStyle(shared, theme, density, 1f, 1f)
            }
        }

        fun press(view: View, shared: SharedProps, scale: Float, opacity: Float) {
            val motion = of(view)
            if (motion != null) {
                motion.setPress(scale, opacity)
                return
            }
            view.scaleX = shared.scaleX.toFloat() * scale
            view.scaleY = shared.scaleY.toFloat() * scale
            view.alpha = (shared.opacity.toFloat().coerceIn(0f, 1f) * opacity).coerceIn(0f, 1f)
        }

        fun enter(view: View, shared: SharedProps, theme: ViewTheme, density: Float, rtl: Boolean) {
            val motion = obtain(view)
            if (!motion.styled) motion.setStyle(shared, theme, density, 1f, 1f)
            motion.enter(shared, theme, rtl)
        }

        /** Tells the View how layout moved it. [glide] is for siblings of a branch that expands. */
        fun layoutChanged(view: View, dx: Int, dy: Int, dw: Int, dh: Int, glide: Material3SpringSpec?) {
            if (dx == 0 && dy == 0 && dw == 0 && dh == 0) return
            val motion = of(view)
            val spec = motion?.ownLayoutSpec ?: glide ?: return
            if (!view.isAttachedToWindow || !canRunViewAnimators()) return
            // A sibling that only glides out of the way takes its new size at once.
            val resizes = motion?.ownLayoutSpec != null
            obtain(view).layoutChanged(dx, dy, if (resizes) dw else 0, if (resizes) dh else 0, spec)
        }

        /** Forgets all motion, before the View is reused for another node. */
        fun clear(view: View) {
            val motion = of(view) ?: return
            motion.reset()
            view.setTag(TAG, null)
        }
    }
}

/** Loops, layout motion, pulses and presence need a View, even when `transition` is not set. */
internal fun movesByMotionProps(shared: SharedProps): Boolean {
    val motion = shared.motion
    return motion.repeat != TransitionRepeat.None ||
        motion.layout != TransitionPreset.None ||
        motion.pulseKey != null ||
        motion.enter != PresenceEffect.None ||
        motion.exit != PresenceEffect.None
}

/**
 * The last picture of a branch that is gone, on its way out over its old container. The View and
 * the script's branch are already released, so nothing here can receive an event.
 */
internal class ViewExitSnapshot private constructor(
    private val container: ViewGroup,
    private val picture: Bitmap,
    private val left: Float,
    private val top: Float,
    private val startAlpha: Float,
    private val effect: PresenceEffect,
    private val spec: Material3SpringSpec,
    private val side: Int,
    private val density: Float,
    private val rtl: Boolean,
) : Drawable(), ViewFrameClock.Listener {
    private val presence = ViewSpring(1f, 0.004f).also { it.target = 0f }
    private val paint = Paint(Paint.FILTER_BITMAP_FLAG)

    override fun draw(canvas: Canvas) {
        val w = picture.width
        val h = picture.height
        val frame = presenceFrame(effect, presence.value, side, w, h, density, rtl)
        val save = canvas.save()
        canvas.translate(left + frame.translationX, top + frame.translationY)
        canvas.scale(frame.scale, frame.scale, w / 2f, h / 2f)
        if (frame.reveal < 1f) canvas.clipRect(0f, 0f, w.toFloat(), h * frame.reveal)
        paint.alpha = (255f * frame.alpha * startAlpha).toInt().coerceIn(0, 255)
        canvas.drawBitmap(picture, 0f, 0f, paint)
        canvas.restoreToCount(save)
    }

    override fun onFrame(dt: Float): Boolean {
        val moving = presence.step(spec, dt)
        // Once invisible, the tail of the spring has nothing left to show.
        if (!moving || presence.value <= 0f || !container.isAttachedToWindow) {
            container.overlay.remove(this)
            picture.recycle()
            return false
        }
        container.invalidate()
        return true
    }

    override fun setAlpha(alpha: Int) = Unit

    override fun setColorFilter(colorFilter: ColorFilter?) = Unit

    @Deprecated("Deprecated in Java")
    override fun getOpacity(): Int = PixelFormat.TRANSLUCENT

    companion object {
        /** A picture larger than this costs more memory than its way out is worth. */
        private const val MAX_PIXELS = 4096L * 4096L

        /** Takes a picture of [view] while it still has its content, and lets it leave. */
        fun start(view: View, shared: SharedProps, theme: ViewTheme, density: Float, rtl: Boolean, direction: SwapDirection) {
            val container = view.parent as? ViewGroup ?: return
            val w = view.width
            val h = view.height
            if (w <= 0 || h <= 0 || w.toLong() * h > MAX_PIXELS) return
            if (!view.isAttachedToWindow || view.visibility != View.VISIBLE || !canRunViewAnimators()) return
            // Content that can't draw in software, such as a video, leaves without motion.
            val picture = runCatching {
                Bitmap.createBitmap(w, h, Bitmap.Config.ARGB_8888).also { view.draw(Canvas(it)) }
            }.getOrNull() ?: return
            val effect = shared.motion.exit
            val snapshot = ViewExitSnapshot(
                container = container,
                picture = picture,
                left = view.left + view.translationX,
                top = view.top + view.translationY,
                startAlpha = view.alpha,
                effect = effect,
                spec = theme.motion.presenceSpec(effect, shared.motion.presenceSpec),
                side = presenceSide(direction, leaving = true),
                density = density,
                rtl = rtl,
            )
            snapshot.setBounds(0, 0, max(container.width, 1), max(container.height, 1))
            container.overlay.add(snapshot)
            ViewFrameClock.start(snapshot)
        }
    }
}

/** Something that draws a selection and can follow a pager's drag. */
internal interface ViewPagerFollower {
    /** The `pager_id` it follows, or empty. */
    val followedPager: String

    /** The pager is at [position], such as 1.25 a quarter of the way from the second page. */
    fun onPagerPosition(position: Float)
}

internal class PagerLink<S : Any>(private val id: String, val surface: S, val position: Float) {
    fun matches(follower: ViewPagerFollower, scope: S): Boolean =
        id.isNotEmpty() && follower.followedPager == id && surface === scope

    fun deliver(follower: ViewPagerFollower, scope: S) {
        if (matches(follower, scope)) follower.onPagerPosition(position)
    }
}

/** Connects pagers and the controls that follow them, on the same surface, while both are attached. */
internal object ViewPagerLinks {
    private val followers = ArrayList<ViewPagerFollower>()
    private val pagers = HashMap<PerigeePagerView, PagerLink<View>>()

    private fun surfaceOf(view: View): View {
        var at = view
        while (at !is PerigeeViewSurface) at = at.parent as? View ?: return at
        return at
    }

    fun publish(pager: PerigeePagerView, id: String, position: Float) {
        if (id.isEmpty() || !pager.isAttachedToWindow) {
            pagers.remove(pager)
            return
        }
        val link = PagerLink(id, pagers[pager]?.surface ?: surfaceOf(pager), position)
        pagers[pager] = link
        for (follower in followers) link.deliver(follower, surfaceOf(follower as View))
    }

    fun forget(pager: PerigeePagerView) {
        pagers.remove(pager)
    }

    fun <T> attach(follower: T) where T : View, T : ViewPagerFollower {
        if (followers.none { it === follower }) followers += follower
        position(follower)?.let(follower::onPagerPosition)
    }

    fun detach(follower: ViewPagerFollower) {
        followers.removeAll { it === follower }
    }

    /** Where the followed pager is, or null when there is none: then the control animates by itself. */
    fun <T> position(follower: T): Float? where T : View, T : ViewPagerFollower {
        return pager(follower)?.let { pagers[it]?.position }
    }

    fun <T> pager(follower: T): PerigeePagerView? where T : View, T : ViewPagerFollower {
        if (follower.followedPager.isEmpty() || !follower.isAttachedToWindow) return null
        val surface = surfaceOf(follower)
        return pagers.entries.firstOrNull { it.value.matches(follower, surface) }?.key
    }
}

/** An ancestor that moves along when the user drags or flings a scroll in it. */
internal interface ViewScrollObserver {
    /** Whether a drag also matters when the content can't move, as on a page that fits. */
    val followsDrags: Boolean

    /**
     * The finger or a fling went on by [dy] pixels, where positive scrolls towards the end. It counts
     * even if the content can't move. Scrolls by the pack don't. Returns whether this moved.
     */
    fun onUserScrolled(dy: Int): Boolean

    /** The drag and the fling after it are over. */
    fun onUserScrollEnded()
}

internal inline fun forEachScrollObserver(view: View, action: (ViewScrollObserver) -> Unit) {
    var at = view.parent
    while (at is View) {
        if (at is ViewScrollObserver) action(at)
        at = at.parent
    }
}

/** Whether something below [root] at this place can scroll in [direction] by itself. */
internal fun hasScrollableChildAt(root: ViewGroup, x: Float, y: Float, direction: Int): Boolean {
    for (i in root.childCount - 1 downTo 0) {
        val child = root.getChildAt(i)
        if (child.visibility != View.VISIBLE) continue
        val cx = x - child.left - child.translationX + root.scrollX
        val cy = y - child.top - child.translationY + root.scrollY
        if (cx < 0f || cx >= child.width || cy < 0f || cy >= child.height) continue
        if (child.canScrollVertically(direction)) return true
        if (child is ViewGroup && hasScrollableChildAt(child, cx, cy, direction)) return true
    }
    return false
}

/** What moves in a tab bar: the indicator, and the bar itself. */
internal class ViewTabsMotion<T>(private val host: T) where T : View, T : ViewPagerFollower {
    private val indicator = ViewSpringAnimation(NO_INDEX, 0.002f) { host.invalidate() }
    private val bar = ViewSpringAnimation(1f, 0.002f) { host.invalidate() }
    private val covered = ViewSpringAnimation(0f, 0.002f) { host.invalidate() }
    private var visible = true
    private var scrubbedPager: PerigeePagerView? = null

    val index: Float get() = indicator.value
    val hasIndex: Boolean get() = indicator.value > -0.5f

    /** 1 when the bar is there, 0 when it is gone. */
    val shown: Float get() = (bar.value.coerceIn(0f, 1f) * (1f - covered.value.coerceIn(0f, 1f)))

    val following: Boolean get() = ViewPagerLinks.pager(host) != null

    /** How much the indicator stretches in the direction it moves, in 0..1. */
    val stretch: Float
        get() {
            if (following) return sin(PI * (indicator.value % 1f)).toFloat().coerceAtLeast(0f)
            return (abs(indicator.velocity) / 12f).coerceIn(0f, 1f)
        }

    fun setVisible(next: Boolean, motion: ViewMotionScheme) {
        if (next != visible) {
            visible = next
            if (next) showAgain(motion)
        }
        moveTo(bar, if (next) 1f else 0f, motion.fastSpatial)
    }

    /** Points the indicator at [selected]. A linked pager decides instead, as long as there is one. */
    fun select(selected: Int, motion: ViewMotionScheme) {
        val linked = ViewPagerLinks.position(host)
        when {
            linked != null -> indicator.snapTo(linked)
            selected < 0 || !hasIndex -> indicator.snapTo(if (selected < 0) NO_INDEX else selected.toFloat())
            else -> moveTo(indicator, selected.toFloat(), motion.fastSpatial)
        }
    }

    fun drag(position: Float) {
        indicator.snapTo(position)
        val pager = ViewPagerLinks.pager(host)
        if (pager !== scrubbedPager) {
            scrubbedPager?.finishScrub(null)
            scrubbedPager = pager
        }
        pager?.scrubToFractionalPage(position)
    }

    fun release(chosen: Int?, motion: ViewMotionScheme) {
        val pager = scrubbedPager
        scrubbedPager = null
        pager?.finishScrub(chosen.takeIf { pager === ViewPagerLinks.pager(host) })
        if (chosen != null) select(chosen, motion)
    }

    fun pagerMoved(position: Float) = indicator.snapTo(position)

    /** Returns whether the bar moved. */
    fun scrolled(dy: Int, barHeight: Float): Boolean {
        if (barHeight <= 0f) return false
        val before = covered.value
        covered.snapTo(barCoverage(before, dy / barHeight))
        return covered.value != before
    }

    fun settled(motion: ViewMotionScheme) {
        moveTo(covered, barRest(covered.value), motion.fastSpatial)
    }

    fun showAgain(motion: ViewMotionScheme) {
        moveTo(covered, 0f, motion.fastSpatial)
    }

    fun finish() {
        for (spring in arrayOf(indicator, bar, covered)) spring.finish()
    }

    private fun moveTo(spring: ViewSpringAnimation, target: Float, spec: Material3SpringSpec) {
        if (host.isAttachedToWindow) spring.animateTo(target, spec) else spring.snapTo(target)
    }

    private companion object {
        const val NO_INDEX = -1f
    }
}

/** Continue from the displayed fraction when a scroll interrupts a spring. */
internal fun barCoverage(current: Float, delta: Float): Float =
    (current.coerceIn(0f, 1f) + delta).coerceIn(0f, 1f)

internal fun barRest(current: Float): Float = if (current < 0.5f) 0f else 1f

/** One character on its way between two texts. */
internal data class RollGlyph(
    /** Where it is in the new text. */
    val index: Int,
    /** What was there before, or null when the text got longer. */
    val from: Char?,
)

/** What changes when a rolling number changes. */
internal class RollPlan(val changed: List<RollGlyph>, /** 1 rolls up for a larger number, -1 down. */ val direction: Int)

/** Lines the texts up at the end, as digits do, or returns null when nothing should roll. */
internal fun rollPlan(from: String, to: String): RollPlan? {
    if (from == to || from.isEmpty() || to.none(Char::isDigit) || from.none(Char::isDigit)) return null
    val shift = from.length - to.length
    val changed = ArrayList<RollGlyph>()
    for (i in to.indices) {
        val old = from.getOrNull(i + shift)
        if (old != to[i]) changed += RollGlyph(i, old)
    }
    if (changed.isEmpty()) return null
    val before = rollNumber(from)
    val after = rollNumber(to)
    return RollPlan(changed, if (before != null && after != null && after < before) -1 else 1)
}

/** The number in [text], read without its unit and group marks. */
internal fun rollNumber(text: String): Double? {
    val out = StringBuilder()
    for (c in text) {
        when {
            c.isDigit() -> out.append(Character.getNumericValue(c))
            c == '.' && '.' !in out -> out.append(c)
            (c == '-' || c == '\u2212') && out.isEmpty() -> out.append('-')
        }
    }
    return out.toString().toDoubleOrNull()
}
