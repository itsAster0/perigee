package dev.perigee.cards.checks

import android.os.SystemClock
import android.util.Log
import android.view.MotionEvent
import androidx.compose.material3.lightColorScheme
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.node.RootForTest
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsNode
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getAllSemanticsNodes
import androidx.compose.ui.semantics.getOrNull
import dev.perigee.api.MountEventKind
import dev.perigee.api.ToRenderer
import dev.perigee.cards.Feed
import dev.perigee.cards.loadCards
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/** The sample's own screen with its 200 cards. */
private suspend fun Checks.cards(): Pair<Checks.Screen, Feed> {
    val feed = Feed(loadCards(activity!!))
    val s = start(pack = "cards", input = feed.input())
    s.settled()
    return s to feed
}

private fun Checks.Screen.edit(feed: Feed, workload: String = "edit"): String {
    val (_, body) = feed.update(workload)
    host.updateInput(feed.input())
    return body as String
}

/** Sends updates from another thread, as if main didn't matter. */
private fun Checks.Screen.stream(feed: Feed, count: Int, everyMs: Long, shown: (String) -> Unit) =
    CoroutineScope(Dispatchers.Default).launch {
        val mount = host.mount!!
        repeat(count) {
            val (_, body) = feed.update("edit")
            spy.updateInput(mount, feed.input())
            shown(body as String)
            delay(everyMs)
        }
    }

private fun Checks.stops(): List<SemanticsNode> =
    (composeView() as RootForTest).semanticsOwner.getAllSemanticsNodes(mergingEnabled = true)

private fun SemanticsNode.says() = config.getOrNull(SemanticsProperties.Text).orEmpty().joinToString(" ") { it.text }

private fun Checks.scrolled(): Float =
    stops().firstNotNullOf { it.config.getOrNull(SemanticsProperties.VerticalScrollAxisRange) }.value()

private suspend fun Checks.drag(from: Float, to: Float) {
    val down = SystemClock.uptimeMillis()
    touch(MotionEvent.ACTION_DOWN, 500f, from, down)
    for (i in 1..8) {
        delay(16)
        touch(MotionEvent.ACTION_MOVE, 500f, from + (to - from) * i / 8, down)
    }
    touch(MotionEvent.ACTION_UP, 500f, to, down)
}

private suspend fun Checks.focus(name: String) {
    composeView()!!.requestFocusFromTouch()
    delay(50)
    accessible(name)!!.config[SemanticsActions.RequestFocus].action!!()
    until("focus on $name") { accessible(name)?.config?.getOrNull(SemanticsProperties.Focused) == true }
}

/** How long leaving the screen keeps main. */
private fun Checks.leave(s: Checks.Screen) {
    val start = SystemClock.uptimeMillis()
    s.end()
    val took = SystemClock.uptimeMillis() - start
    expect("main waited $took ms", took < 50)
}

internal suspend fun Checks.gates() {
    stalls()
    repairs()
    themes()
    accessibility()
}

private suspend fun Checks.stalls() {
    check("main_stall") {
        val (s, feed) = cards()
        val before = s.spy.deliveries.size
        var last = ""
        val stream = s.stream(feed, 40, 50) { last = it }
        Thread.sleep(2000)
        val during = s.spy.deliveries.size - before
        Log.i(TAG, "while main was blocked: $during messages, ${s.spy.deliveries.drop(before).sumOf { it.bytes.size }} bytes")
        expect("bounded", during in 1..2)
        stream.join()
        val start = SystemClock.uptimeMillis()
        until("the newest state") { s.shows(last) }
        Log.i(TAG, "newest state after ${SystemClock.uptimeMillis() - start} ms, ${s.spy.deliveries.size - before} messages in all")
        s.settled()
        expect("no problem", s.host.problem == null)
        same("resyncs", 0, s.spy.resyncs.get())
    }
    check("engine_stall") {
        val (s, feed) = cards()
        s.text.delayMs = 4
        val measured = s.text.requests.get()
        val start = SystemClock.uptimeMillis()
        val last = s.edit(feed, "bulk")
        delay(50)
        val top = scrolled()
        drag(1800f, 900f)
        val moved = scrolled() - top
        expect("still busy", !s.shows(last))
        expect("scrolled while the engine was busy", moved > 300)
        s.tapNow("Add")
        until("the newest state", 10_000) { s.shows(last) }
        Log.i(TAG, "scrolled $moved px during a turn of ${SystemClock.uptimeMillis() - start} ms, ${s.text.requests.get() - measured} measurements")
        until("the press") { s.shows("Count: 1") }
        expect("stayed there", scrolled() >= top + moved)
    }
    check("busy_loop_is_contained") {
        val s = ready()
        val start = SystemClock.uptimeMillis()
        s.tell("spin")
        until("a problem") { s.host.problem != null }
        Log.i(TAG, "a busy loop gave control back after ${SystemClock.uptimeMillis() - start} ms")
        same("code", "deadline", s.host.problem!!.code)
        expect("the mount is gone", s.host.mount == null)
        val deliveries = s.spy.deliveries.size
        s.tell("after")
        delay(300)
        same("output after it", deliveries, s.spy.deliveries.size)
        leave(s)
    }
}

/** A press without waiting for an answer. */
private suspend fun Checks.Screen.tapNow(label: String) = with(Checks) {
    val rect = spy.nodes.rect(spy.nodes.find(label))
    val down = SystemClock.uptimeMillis()
    val (x, y) = rect.x + rect.width / 2f to rect.y + rect.height / 2f
    touch(MotionEvent.ACTION_DOWN, x, y, down)
    delay(30)
    touch(MotionEvent.ACTION_UP, x, y, down)
}

private fun Spy.loseOneBatch() {
    var lost = false
    tamper = { message, bytes -> if (!lost && message is ToRenderer.Batch) null.also { lost = true } else bytes }
}

private suspend fun Checks.repairs() {
    check("slow_acks") {
        val (s, feed) = cards()
        s.spy.ackDelayMs = 300
        val before = s.spy.deliveries.size
        var last = ""
        repeat(30) { last = s.edit(feed); delay(50) }
        until("the newest state") { s.shows(last) }
        val sent = s.spy.deliveries.size - before
        Log.i(TAG, "30 updates with slow answers took $sent messages")
        expect("merged", sent < 20)
        same("resyncs", 0, s.spy.resyncs.get())
    }
    check("lost_batch_is_repaired") {
        val (s, feed) = cards()
        s.spy.loseOneBatch()
        s.edit(feed)
        delay(100)
        val start = SystemClock.uptimeMillis()
        val last = s.edit(feed)
        until("the newest state") { s.shows(last) }
        Log.i(TAG, "repaired ${SystemClock.uptimeMillis() - start} ms after the gap")
        same("resyncs", 1, s.spy.resyncs.get())
        expect("no problem", s.host.problem == null)
    }
    check("rotation_during_repair") {
        val (s, feed) = cards()
        s.tap("Add")
        s.spy.loseOneBatch()
        s.edit(feed)
        delay(100)
        s.edit(feed)
        until("a request") { s.spy.resyncs.get() == 1 }
        s.spy.holding = true
        delay(100)
        rotate()
        s.spy.holding = false
        s.spy.held.forEach { it() }
        val last = s.edit(feed)
        until("the newest state") { s.shows(last) && s.shows("Count: 1") }
        expect("no problem", s.host.problem == null)
    }
    check("corrupt_repair_can_be_left") {
        val (s, feed) = cards()
        var lost = false
        s.spy.tamper = { message, bytes ->
            when {
                message is ToRenderer.Snapshot -> bytes.copyOf(bytes.size / 2)
                !lost -> null.also { lost = true }
                else -> bytes
            }
        }
        s.edit(feed)
        delay(100)
        s.edit(feed)
        until("a problem") { s.host.problem != null }
        Log.i(TAG, "a corrupt snapshot ends as ${s.host.problem}")
        leave(s)
    }
    check("repairs_that_never_arrive_end") {
        val (s, feed) = cards()
        var lost = false
        s.spy.tamper = { message, bytes ->
            if (message is ToRenderer.Snapshot || !lost) null.also { lost = true } else bytes
        }
        s.edit(feed)
        delay(100)
        val start = SystemClock.uptimeMillis()
        s.edit(feed)
        until("a problem", 60_000) { s.host.problem != null }
        Log.i(TAG, "a dead connection ends after ${SystemClock.uptimeMillis() - start} ms as ${s.host.problem}, " +
            "events ${s.spy.heard.map { it.kind }}")
        leave(s)
    }
}

private suspend fun Checks.themes() {
    check("theme_storm") {
        val s = ready()
        s.tap("preview none")
        s.tap("Preview campus")
        repeat(30) { i ->
            dark = !dark
            if (i % 7 == 3) Thread.sleep(80)
            if (i == 10) s.spy.loseOneBatch()
            if (i == 12) s.tell("round $i")
            if (i == 15) rotate()
            if (i == 20) s.tell("round $i")
            delay(16)
        }
        dark = true
        until("the newest state") { s.shows("setups 2, command round 20") }
        s.settled()
        same("parent", Dark.primary.toArgb(), s.background("parent preview"))
        same("preview keeps its own", 0xffa8c7fa.toInt(), s.background("preview preview"))
        expect("no problem", s.host.problem == null)
    }
    check("font_and_palette_together") {
        val s = ready()
        val below = s.spy.nodes.find("setups 2, command none")
        val before = s.spy.nodes.rect(below)
        val sent = s.spy.environments.get()
        fontScale = 1.5f
        dark = true
        until("both") { s.spy.nodes.rect(below).y > before.y }
        s.settled()
        same("environments", 1, s.spy.environments.get() - sent)
        same("colour", Dark.primary.toArgb(), s.background("parent none"))
    }
    check("palette_gate") {
        val (s, _) = cards()
        s.tap("Morning shuttle 1")
        drag(1800f, 1500f)
        delay(500)
        s.settled()
        focus("Clear")
        val offset = scrolled()
        val nodes = s.spy.ops.size
        s.text.requests.set(0)
        val bytes = s.spy.deliveries.sumOf { it.bytes.size }
        suspend fun background() = pixel(4, s.spy.nodes.rect(s.spy.nodes.find("Add")).y + 4)
        val light = background()
        scheme = lightColorScheme(surface = Color(0xffdff5e1))
        s.settled()
        same("a symbolic colour follows", 0xffdff5e1.toInt(), background())
        expect("it was another", light != 0xffdff5e1.toInt())
        dark = true
        scheme = null
        s.settled()
        same("dark", Dark.surface.toArgb(), background())
        same("operations", nodes, s.spy.ops.size)
        same("text measurements", 0, s.text.requests.get())
        Log.i(TAG, "two palettes took ${s.spy.deliveries.sumOf { it.bytes.size } - bytes} bytes to the renderer")
        expect("selection", s.shows("Card 1"))
        same("scroll", offset, scrolled())
        same("focus", true, accessible("Clear")!!.config.getOrNull(SemanticsProperties.Focused))
    }
    check("new_line_moves_the_next_card") {
        val (s, feed) = cards()
        s.tap("Morning shuttle 1")
        focus("Clear")
        val input = feed.input()
        @Suppress("UNCHECKED_CAST")
        val longer = (input["cards"] as List<Map<String, Any>>).mapIndexed { i, card ->
            if (i == 0) card + ("body" to "Seats are limited. ".repeat(12)) else card
        }
        val next = s.spy.nodes.find("Library hours 2")
        val before = s.spy.nodes.rect(next)
        s.spy.ops.clear()
        s.host.updateInput(mapOf("cards" to longer))
        until("it moved") { s.spy.nodes.rect(next).y > before.y }
        s.settled()
        same("width", before.width, s.spy.nodes.rect(next).width)
        expect("selection", s.shows("Card 1"))
        same("focus", true, accessible("Clear")!!.config.getOrNull(SemanticsProperties.Focused))
    }
}

private suspend fun Checks.accessibility() {
    check("semantics_order") {
        val (s, feed) = cards()
        val stops = stops().filter { it.says().isNotEmpty() }
        val says = stops.map { it.says() }
        same("the header", listOf("Cards", "Count: 0", "Add", "Clear"), says.take(4))
        expect("a heading", SemanticsProperties.Heading in stops[0].config)
        for (at in 2..3) same("role", Role.Button, stops[at].config.getOrNull(SemanticsProperties.Role))
        val first = feed.input()["cards"] as List<*>
        val expected = first.map { (it as Map<*, *>).let { card -> "${card["title"]} ${card["body"]}" } }
        same("each card once, in order", expected, says.drop(4))
        expect("from top to bottom", stops.drop(4).zipWithNext().all { (a, b) -> a.positionInRoot.y < b.positionInRoot.y })
        focus("Clear")
        val last = s.edit(feed)
        until("an update") { s.shows(last) }
        same("focus", true, accessible("Clear")!!.config.getOrNull(SemanticsProperties.Focused))
    }
}
