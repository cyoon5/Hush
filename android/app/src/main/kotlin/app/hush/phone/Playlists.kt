package app.hush.phone

import org.json.JSONArray
import org.json.JSONObject

/** One change to a playlist. The phone chooses new IDs, so sending a change twice does no harm. */
data class PlaylistChange(
    val playlistId: String,
    val action: Action,
    val name: String? = null,
    val entry: Entry? = null,
) {
    /** The names are part of the address that the change is sent to. */
    enum class Action { create, rename, delete, add, remove }

    fun toJson(): JSONObject = JSONObject()
        .put("playlistId", playlistId)
        .put("action", action.name)
        .putOpt("name", name)
        .putOpt("entryId", entry?.id)
        .putOpt("trackId", entry?.trackId)

    /** Changes nothing if [playlists] already has this change. */
    fun applyTo(playlists: List<Playlist>): List<Playlist> = when (action) {
        Action.create ->
            if (playlists.any { it.id == playlistId }) playlists
            else playlists + Playlist(playlistId, name.orEmpty(), emptyList())
        Action.rename -> playlists.edit { it.copy(name = name.orEmpty()) }
        Action.delete -> playlists.filter { it.id != playlistId }
        Action.add -> playlists.edit { playlist ->
            if (entry == null || playlist.entries.any { it.id == entry.id }) playlist
            else playlist.copy(entries = playlist.entries + entry)
        }
        Action.remove -> playlists.edit { playlist ->
            playlist.copy(entries = playlist.entries.filter { it.id != entry?.id })
        }
    }

    private fun List<Playlist>.edit(change: (Playlist) -> Playlist) =
        map { if (it.id == playlistId) change(it) else it }

    companion object {
        fun fromJson(json: JSONObject) = PlaylistChange(
            json.getString("playlistId"),
            Action.valueOf(json.getString("action")),
            json.optString("name").ifEmpty { null },
            json.optString("entryId").ifEmpty { null }?.let { Entry(it, json.getString("trackId")) },
        )
    }
}

/** Playlist changes that the PC doesn't know about yet, oldest first. Works like [PendingLikes]. */
class PendingPlaylists(saved: String?, private val save: (String) -> Unit) {
    private val changes = mutableListOf<PlaylistChange>()

    init {
        runCatching {
            val json = JSONArray(saved ?: "[]")
            List(json.length()) { PlaylistChange.fromJson(json.getJSONObject(it)) }
        }.onSuccess(changes::addAll)
    }

    @Synchronized
    fun all(): List<PlaylistChange> = changes.toList()

    @Synchronized
    fun add(new: List<PlaylistChange>) {
        changes += new
        store()
    }

    /** Forgets a change once the PC has it. */
    @Synchronized
    fun sent(change: PlaylistChange) {
        if (changes.remove(change)) store()
    }

    /** The PC's library, with playlists as they are on this phone. */
    fun applyTo(library: Library): Library {
        val pending = all()
        if (pending.isEmpty()) return library
        return library.copy(playlists = pending.fold(library.playlists) { lists, change -> change.applyTo(lists) })
    }

    private fun store() = save(JSONArray(changes.map { it.toJson() }).toString())
}
