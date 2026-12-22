package dev.perigee.api

/** A value that doesn't fit its property, or a property that doesn't exist. */
public open class SchemaException(message: String) : Exception(message)

public class UnknownPropException(component: String, id: Int) :
    SchemaException("$component has no property #$id")

/** Deterministic FNV-1a 64-bit hash of `<provider>:<resource>`, matching Rust `handle_kind_hash`. */
public fun handleKindHash(provider: String, resource: String): Long {
    var hash = 0xcbf29ce484222325UL
    val prime = 0x100000001b3UL
    for (byte in provider.toByteArray(Charsets.UTF_8)) {
        hash = (hash xor (byte.toInt() and 0xff).toULong()) * prime
    }
    hash = (hash xor ':'.code.toULong()) * prime
    for (byte in resource.toByteArray(Charsets.UTF_8)) {
        hash = (hash xor (byte.toInt() and 0xff).toULong()) * prime
    }
    return hash.toLong()
}

/** Provider-authorized native attachment lease carried on a node prop in Protocol v3. */
public data class HandleLease(
    val leaseId: Long,
    val attachment: Long,
    val kindHash: Long,
    val generation: Long,
)

/** A checked property value, as the engine sends it. */
public sealed interface PropValue {
    public data class Bool(val value: Boolean) : PropValue
    public data class Whole(val value: Int) : PropValue
    public data class Number(val value: Double) : PropValue
    public data class Str(val value: String) : PropValue
    /** Position in the descriptor's list of choices. */
    public data class Choice(val index: Int) : PropValue
    public data class Color(val value: ColorValue) : PropValue
    public data class Length(val value: LengthValue) : PropValue
    public data class Spans(val value: List<TextSpan>) : PropValue
    /** The overrides of nested themes, outermost first. */
    public data class Scopes(val value: List<ColorScope>) : PropValue
    /** Provider-authorized native attachment lease for a controller handle. */
    public data class Handle(val lease: HandleLease) : PropValue

    public fun bool(): Boolean = (this as? Bool)?.value ?: wrong("a boolean")
    public fun int(): Int = (this as? Whole)?.value ?: wrong("a whole number")
    public fun number(): Double = (this as? Number)?.value ?: wrong("a number")
    public fun string(): String = (this as? Str)?.value ?: wrong("a string")
    public fun color(): ColorValue = (this as? Color)?.value ?: wrong("a colour")
    public fun length(): LengthValue = (this as? Length)?.value ?: wrong("a length")
    public fun scopes(): List<ColorScope> = (this as? Scopes)?.value ?: wrong("theme scopes")
    public fun handle(): HandleLease = (this as? Handle)?.lease ?: wrong("a handle")
    public fun text(): RichText = when (this) {
        is Str -> RichText(value)
        is Spans -> RichText(value)
        else -> wrong("text")
    }
    public fun <T> choice(entries: List<T>): T =
        entries.getOrNull((this as? Choice)?.index ?: wrong("a choice")) ?: wrong("one of $entries")

    private fun wrong(expected: String): Nothing = throw SchemaException("expected $expected, got $this")
}

public enum class ColorRole {
    Surface,
    Accent,
    Critical,
    Secondary,
    Tertiary,
    SurfaceLowest,
    SurfaceLow,
    SurfaceContainer,
    SurfaceHigh,
    SurfaceHighest,
    Outline,
    AccentContainer,
    SecondaryContainer,
    TertiaryContainer,
    SurfaceVariant,
    OutlineVariant,
}

/** A background, or what is readable on it. */
public enum class ColorPart { Fill, Ink }

public sealed interface ColorValue {
    /** Stays a name until something draws it. */
    public data class Role(val role: ColorRole, val part: ColorPart) : ColorValue
    /** ARGB for each appearance. */
    public data class Literal(
        val light: Int,
        val dark: Int,
        val lightContrast: Int,
        val darkContrast: Int,
    ) : ColorValue
}

public data class ColorPair(val fill: ColorValue, val ink: ColorValue) {
    public operator fun get(part: ColorPart): ColorValue = if (part == ColorPart.Fill) fill else ink
}

/** What one theme replaces. Roles inside it refer to the scope around it. */
public typealias ColorScope = Map<ColorRole, ColorPair>

public enum class Space { Xs, Sm, Md, Lg, Xl }

public sealed interface LengthValue {
    public data object Auto : LengthValue
    /** Logical units. */
    public data class Fixed(val value: Double) : LengthValue
    public data class Percent(val value: Double) : LengthValue
    public data class Named(val space: Space) : LengthValue
}

public data class TextSpan(
    val text: String,
    val size: Double? = null,
    val weight: Int? = null,
    val italic: Boolean = false,
    val color: ColorValue? = null,
)

public data class RichText(val spans: List<TextSpan>) {
    public constructor(text: String) : this(listOf(TextSpan(text)))

    val plain: String get() = when (spans.size) {
        0 -> ""
        1 -> spans[0].text
        else -> spans.joinToString("") { it.text }
    }
}

/** An event with its fields, before the renderer adds where it came from. */
public class EventPayload private constructor(public val event: Int, public val fields: Map<Int, PropValue>) {
    public companion object {
        /** Fields that are `null` are left out. */
        public fun of(event: Int, vararg fields: Pair<Int, Any?>): EventPayload {
            val present = fields.mapNotNull { (id, value) -> value?.let { id to wrap(it) } }
            return EventPayload(event, present.toMap())
        }

        private fun wrap(value: Any): PropValue = when (value) {
            is Boolean -> PropValue.Bool(value)
            is Int -> PropValue.Whole(value)
            is Double -> PropValue.Number(value)
            is String -> PropValue.Str(value)
            is Enum<*> -> PropValue.Choice(value.ordinal)
            is ColorValue -> PropValue.Color(value)
            is LengthValue -> PropValue.Length(value)
            is RichText -> PropValue.Spans(value.spans)
            else -> throw SchemaException("an event can't carry ${value::class}")
        }
    }
}

/** Turns the numbers of one descriptor into typed properties. `perigee generate` writes these. */
public interface ComponentCodec<P : Any> {
    public val name: String
    public val version: String
    /** Differs whenever the descriptor differs in anything that matters here. */
    public val fingerprint: Long
    public val initial: P
    public fun set(props: P, id: Int, value: PropValue): P
    public fun reset(props: P, id: Int): P
}
