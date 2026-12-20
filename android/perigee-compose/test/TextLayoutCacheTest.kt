package dev.perigee.compose

import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsConfiguration
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Density
import dev.perigee.api.TextRecipe
import dev.perigee.api.TextRequest
import dev.perigee.api.TextSpan
import dev.perigee.api.TextUnavailableException
import dev.perigee.api.TextWidth
import dev.perigee.api.TypeRole
import dev.perigee.builtins.TextLayoutHolder
import dev.perigee.builtins.applyTextSemantics
import dev.perigee.builtins.canUseCachedText
import dev.perigee.builtins.generated.TextAlign
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFailsWith
import kotlin.test.assertFalse
import kotlin.test.assertNull
import kotlin.test.assertSame
import kotlin.test.assertTrue

class TextLayoutCacheTest {
    private val body = TextRecipe(TypeRole.Body)
    private val title = TextRecipe(TypeRole.Title)
    private val hello = listOf(TextSpan("Hello world"))

    private fun entry(
        tag: String,
        width: Int,
        height: Int = 24,
        lineCount: Int = 1,
        overflow: Boolean = false,
        ltrOrEmpty: Boolean = true,
    ) = TextLayoutCache.Entry(tag, width, height, lineCount, overflow, ltrOrEmpty)

    @Test
    fun definite_cache_hits_exact_width_and_misses_on_mismatch() {
        val cache = TextLayoutCache<String>(maxEntries = 8)
        cache.putDefinite(
            TextLayoutKey(1, hello, body, ellipsis = false, maxLines = null, rtl = false, widthPx = 300),
            entry("def-300", width = 300, height = 40, lineCount = 2),
        )

        assertEquals(
            "def-300",
            cache.lookup(1, hello, body, false, null, false, Constraints.fixed(300, 40)),
        )
        assertEquals(
            "def-300",
            cache.lookup(1, hello, body, false, null, false, Constraints.fixed(300, 80)),
            "taller container height still fits without vertical clip",
        )
        assertNull(cache.lookup(1, hello, body, false, null, false, Constraints.fixed(299, 40)))
        assertNull(cache.lookup(1, hello, body, false, null, false, Constraints(minWidth = 0, maxWidth = 300)))
        assertNull(
            cache.lookup(1, hello, body, false, null, false, Constraints.fixed(300, 20)),
            "clipped height must miss so draw measures with vertical bound",
        )
        assertNull(cache.lookup(2, hello, body, false, null, false, Constraints.fixed(300, 40)))
        assertNull(cache.lookup(1, hello, title, false, null, false, Constraints.fixed(300, 40)))
        assertNull(cache.lookup(1, hello, body, true, null, false, Constraints.fixed(300, 40)))
        assertNull(cache.lookup(1, hello, body, false, 2, false, Constraints.fixed(300, 40)))
        assertNull(cache.lookup(1, hello, body, false, null, true, Constraints.fixed(300, 40)))
    }

    @Test
    fun natural_single_line_cache_hits_wider_ltr_and_definite_takes_precedence() {
        val cache = TextLayoutCache<String>(maxEntries = 8)
        cache.putNatural(
            NaturalTextKey(1, hello, body, ellipsis = false, maxLines = null, rtl = false),
            entry("nat-120", width = 120, height = 24, lineCount = 1, overflow = false, ltrOrEmpty = true),
        )

        assertEquals(
            "nat-120",
            cache.lookup(1, hello, body, false, null, false, Constraints.fixed(300, 24)),
        )
        assertEquals(
            "nat-120",
            cache.lookup(1, hello, body, false, null, false, Constraints(minWidth = 0, maxWidth = 300)),
        )
        assertNull(
            cache.lookup(1, hello, body, false, null, false, Constraints.fixed(100, 24)),
            "narrower width than natural width must miss",
        )
        assertNull(
            cache.lookup(1, hello, body, false, null, false, Constraints.fixed(300, 16)),
            "shorter height than natural height must miss",
        )

        // When an exact definite layout exists at 300px, it wins over the natural layout.
        cache.putDefinite(
            TextLayoutKey(1, hello, body, ellipsis = false, maxLines = null, rtl = false, widthPx = 300),
            entry("def-300", width = 300, height = 24, lineCount = 1),
        )
        assertEquals(
            "def-300",
            cache.lookup(1, hello, body, false, null, false, Constraints.fixed(300, 24)),
        )
    }

    @Test
    fun natural_cache_respects_rtl_and_ignores_multiline_or_overflow() {
        val cache = TextLayoutCache<String>(maxEntries = 8)
        cache.putNatural(
            NaturalTextKey(1, hello, body, ellipsis = false, maxLines = null, rtl = true),
            entry("rtl-120", width = 120, height = 24, lineCount = 1, overflow = false, ltrOrEmpty = false),
        )
        assertEquals(
            "rtl-120",
            cache.lookup(1, hello, body, false, null, true, Constraints.fixed(120, 24)),
            "exact natural width matches even in RTL",
        )
        assertNull(
            cache.lookup(1, hello, body, false, null, true, Constraints.fixed(300, 24)),
            "wider box in RTL needs definite layout for start/right alignment",
        )

        // Auto-RTL content inside LTR layout also misses when stretched wider than natural width.
        val arabic = listOf(TextSpan("مرحبا"))
        cache.putNatural(
            NaturalTextKey(1, arabic, body, ellipsis = false, maxLines = null, rtl = false),
            entry("ar-90", width = 90, height = 24, lineCount = 1, overflow = false, ltrOrEmpty = false),
        )
        assertNull(cache.lookup(1, arabic, body, false, null, false, Constraints.fixed(300, 24)))
        assertEquals("ar-90", cache.lookup(1, arabic, body, false, null, false, Constraints.fixed(90, 24)))

        val multi = listOf(TextSpan("line1\nline2"))
        cache.putNatural(
            NaturalTextKey(1, multi, body, ellipsis = false, maxLines = null, rtl = false),
            entry("multi", width = 100, height = 48, lineCount = 2),
        )
        val clipped = listOf(TextSpan("clipped"))
        cache.putNatural(
            NaturalTextKey(1, clipped, body, ellipsis = true, maxLines = 1, rtl = false),
            entry("overflow", width = 100, height = 24, lineCount = 1, overflow = true),
        )
        assertEquals(2, cache.naturalSize, "multi-line and overflowing results are not stored in natural cache")
    }

    @Test
    fun lru_cache_evicts_least_recently_used_entry() {
        val cache = TextLayoutCache<String>(maxEntries = 2)
        val a = listOf(TextSpan("a"))
        val b = listOf(TextSpan("b"))
        val c = listOf(TextSpan("c"))

        cache.putDefinite(TextLayoutKey(1, a, body, false, null, false, 100), entry("A", 100))
        cache.putDefinite(TextLayoutKey(1, b, body, false, null, false, 100), entry("B", 100))
        // Touch A so B becomes least recently used.
        assertEquals("A", cache.lookup(1, a, body, false, null, false, Constraints.fixed(100, 24)))
        cache.putDefinite(TextLayoutKey(1, c, body, false, null, false, 100), entry("C", 100))

        assertEquals(2, cache.definiteSize)
        assertEquals("A", cache.lookup(1, a, body, false, null, false, Constraints.fixed(100, 24)))
        assertNull(cache.lookup(1, b, body, false, null, false, Constraints.fixed(100, 24)))
        assertEquals("C", cache.lookup(1, c, body, false, null, false, Constraints.fixed(100, 24)))
    }

    @Test
    fun environment_attaches_port_and_batch_handles_empty_and_missing_generation() {
        val port = ComposeTextPort(noFonts)
        val env = port.environment(styles, Density(2f), listOf("sans"), emptyMap())
        assertSame(port, env.port)
        assertEquals(emptyList(), port.measureBatchRequests(emptyList()))

        val missing = TextRequest(
            hello, body, false, null, 2.0, 1.0, 0, env.metrics.generation + 99, "en", false, TextWidth.Max,
        )
        assertFailsWith<TextUnavailableException> { port.measureBatchRequests(listOf(missing)) }
    }

    @Test
    fun text_binding_fast_path_gate_and_semantics_action() {
        val port = ComposeTextPort(noFonts)
        assertTrue(canUseCachedText(hasSpanColors = false, align = TextAlign.Start, port = port))
        assertFalse(canUseCachedText(hasSpanColors = true, align = TextAlign.Start, port = port))
        assertFalse(canUseCachedText(hasSpanColors = false, align = TextAlign.Center, port = port))
        assertFalse(canUseCachedText(hasSpanColors = false, align = TextAlign.End, port = port))
        assertFalse(canUseCachedText(hasSpanColors = false, align = TextAlign.Justify, port = port))
        assertFalse(canUseCachedText(hasSpanColors = false, align = TextAlign.Start, port = null))

        val holder = TextLayoutHolder()
        val label = AnnotatedString("Cards")
        val config = SemanticsConfiguration().apply {
            applyTextSemantics(label) { holder.result }
        }
        assertEquals(listOf(label), config.getOrNull(SemanticsProperties.Text))
        val action = checkNotNull(config.getOrNull(SemanticsActions.GetTextLayoutResult)?.action)
        val out = ArrayList<TextLayoutResult>()
        assertFalse(action.invoke(out), "returns false before layout is populated")
        assertTrue(out.isEmpty())
    }
}
