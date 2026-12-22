package dev.perigee.api

/** Answers on the engine thread, and never waits for the main thread. */
public fun interface TextPort {
    /** Throws [TextUnavailableException] if the request's generation is gone. */
    public fun measure(request: TextRequest): TextMetrics

    /** Measures several requests in one call. */
    public fun measureBatch(requests: List<TextRequest>): List<TextMetrics> = requests.map(::measure)
}

public class TextUnavailableException(message: String) : Exception(message)

public enum class TypeRole { Body, Title, Label, Display, Headline }

public enum class Flow { Content, Ltr, Rtl }

/** Everything that decides how text looks, apart from its paint. Measuring and drawing share it. */
public data class TextRecipe(
    val role: TypeRole,
    /** The native control that the text is part of, such as `button.filled`. */
    val control: String? = null,
    val size: Double? = null,
    val weight: Int? = null,
    val tracking: Double? = null,
    val leading: Double? = null,
    val direction: Flow = Flow.Content,
    val tabularNums: Boolean = false,
    val emphasized: Boolean = false,
)

public sealed interface TextWidth {
    /** Lines break at exactly this many pixels. */
    public data class Definite(val px: Int) : TextWidth
    /** The narrowest width that breaks no word. */
    public data object Min : TextWidth
    public data object Max : TextWidth
}

public data class TextRequest(
    /** Without colours. */
    val spans: List<TextSpan>,
    val recipe: TextRecipe,
    val ellipsis: Boolean,
    val maxLines: Int?,
    val density: Double,
    val fontScale: Double,
    val fontRevision: Int,
    val generation: Int,
    val locale: String,
    val rtl: Boolean,
    val width: TextWidth,
    val selection: Long = 0L,
)

public class TextMetrics(
    public val width: Int,
    public val height: Int,
    /** One per line, from the top. */
    public val baselines: FloatArray,
    /** In UTF-16 units of the whole text. */
    public val lineEnds: IntArray,
    public val lines: Int,
    public val overflow: Boolean,
)
