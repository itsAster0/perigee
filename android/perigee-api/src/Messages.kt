package dev.perigee.api

/** The connection that a message belongs to. Anything from a retired one is dropped. */
public data class Target(val surface: Int, val mountGeneration: Int, val attachment: Long) {
    val mount: MountId get() = MountId(surface, mountGeneration)
}

public data class MountId(val surface: Int, val generation: Int)

/** Counts from the start edge, in pixels. The renderer mirrors it once. */
public data class PxRect(val x: Int, val y: Int, val width: Int, val height: Int) {
    public companion object {
        public val Zero: PxRect = PxRect(0, 0, 0, 0)
    }
}

public data class PxSize(val width: Int, val height: Int)

/** Which events have a handler, and which handler that is. */
public data class Binding(val generation: Int, val events: Int) {
    public fun has(event: Int): Boolean = event in 1..32 && events and (1 shl (event - 1)) != 0

    public companion object {
        public val None: Binding = Binding(0, 0)
    }
}

public sealed interface Op {
    public val id: Long

    public data class Create(override val id: Long, val kind: Int) : Op
    public data class Set(override val id: Long, val props: Map<Int, PropValue>) : Op
    public data class Reset(override val id: Long, val prop: Int) : Op
    public data class Insert(override val id: Long, val parent: Long, val index: Int) : Op
    /** The index counts after the node has left its old place. */
    public data class Move(override val id: Long, val parent: Long, val index: Int) : Op
    /** Takes the children along. */
    public data class Remove(override val id: Long) : Op
    public data class Bind(override val id: Long, val binding: Binding) : Op
    public data class Place(
        override val id: Long,
        val rect: PxRect,
        val content: PxSize?,
        val measureRev: Long? = null,
    ) : Op
    public data class ShiftChildren(
        val parent: Long,
        val start: Int,
        val count: Int,
        val dx: Int,
        val dy: Int,
    ) : Op {
        override val id: Long get() = parent
    }
    public data class SetText(
        override val id: Long,
        val prop: Int,
        val text: String,
    ) : Op
}

public data class NodeRecord(
    val id: Long,
    val kind: Int,
    val parent: Long?,
    val props: Map<Int, PropValue>,
    val binding: Binding,
    val rect: PxRect,
    val content: PxSize?,
    val measureRev: Long? = null,
)

public sealed interface ToRenderer {
    public val target: Target
    public val revision: Long
    public val environment: Long

    public data class Batch(
        override val target: Target,
        /** The revision this one builds on. */
        val base: Long,
        override val revision: Long,
        override val environment: Long,
        val ops: List<Op>,
    ) : ToRenderer

    public data class Snapshot(
        override val target: Target,
        override val revision: Long,
        override val environment: Long,
        /** Parents before children, siblings in order. */
        val nodes: List<NodeRecord>,
    ) : ToRenderer
}

public enum class ControlKind { Attach, Detach, Resync, ConfirmHealthy }

public sealed interface ToEngine {
    public val target: Target

    public data class Event(
        override val target: Target,
        val node: Long,
        val bindingGeneration: Int,
        /** What was on screen when it happened. */
        val observed: Long,
        val event: Int,
        val sequence: Long,
        val payload: Map<Int, PropValue>,
    ) : ToEngine

    public data class Ack(override val target: Target, val revision: Long) : ToEngine

    public data class Control(
        override val target: Target,
        val kind: ControlKind,
        /** The newest revision that arrived, published or not. */
        val seen: Long,
    ) : ToEngine

    public data class Surroundings(
        override val target: Target,
        val revision: Long,
        val environment: Environment,
    ) : ToEngine

    public data class IslandReport(
        override val target: Target,
        val node: Long,
        val environment: Long,
        val measureRev: Long,
        val sequence: Long,
        val widthPx: Int,
        val heightPx: Int,
    ) : ToEngine
}
