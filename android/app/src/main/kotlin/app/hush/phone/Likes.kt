package app.hush.phone

import org.json.JSONObject

/**
 * Likes changed on the phone that the PC doesn't know about yet. [saved] is where they were last
 * kept, and [save] keeps them, so they survive closing the app away from home.
 */
class PendingLikes(saved: String?, private val save: (String) -> Unit) {
    private val changes = LinkedHashMap<String, Boolean>()

    init {
        val json = runCatching { JSONObject(saved ?: "{}") }.getOrDefault(JSONObject())
        json.keys().forEach { changes[it] = json.optBoolean(it) }
    }

    @Synchronized
    fun all(): Map<String, Boolean> = changes.toMap()

    @Synchronized
    fun set(id: String, liked: Boolean) {
        changes[id] = liked
        store()
    }

    /** Forgets a change once the PC has it, unless it was changed again in the meantime. */
    @Synchronized
    fun sent(id: String, liked: Boolean) {
        if (changes[id] == liked) {
            changes.remove(id)
            store()
        }
    }

    /** The PC's library, with likes as they are on this phone. */
    fun applyTo(library: Library): Library {
        val pending = all()
        if (pending.isEmpty()) return library
        return library.copy(tracks = library.tracks.map { it.copy(liked = pending[it.id] ?: it.liked) })
    }

    private fun store() = save(JSONObject(changes as Map<*, *>).toString())
}
