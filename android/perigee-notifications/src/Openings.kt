package dev.perigee.notifications

/** What the user opened the app with: the body or a route button of a notification. */
data class Opening(
    /** The ID it was posted with, or the message ID of a push. */
    val id: String,
    val push: Boolean,
    val action: String?,
    val route: String?,
    val params: Map<String, String>,
    val atMs: Long,
)

/** Keeps the latest tap until a listener takes it. The listener must only queue. */
internal class Openings {
    private var waiting: Opening? = null
    private var listener: ((Opening) -> Boolean)? = null

    @Synchronized fun add(opening: Opening) {
        waiting = if (listener?.invoke(opening) == true) null else opening
    }

    @Synchronized fun watch(listener: (Opening) -> Boolean) {
        this.listener = listener
        waiting?.let(::add)
    }
}

internal val openings = Openings()
