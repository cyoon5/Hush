package app.hush.phone

import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.nio.file.Files
import java.nio.file.StandardCopyOption.ATOMIC_MOVE
import java.nio.file.StandardCopyOption.REPLACE_EXISTING

data class Track(
    val id: String,
    val title: String,
    val artist: String,
    val durationMs: Long,
    val liked: Boolean,
    /** How loud the song and its loudest moment are. Missing until the PC has measured them. */
    val loudness: Double? = null,
    val peak: Double? = null,
)

/** A song's place in a playlist. [id] tells apart two copies of the same song. */
data class Entry(val id: String, val trackId: String)

data class Playlist(val id: String, val name: String, val entries: List<Entry>)

/** A song in a list on the screen. [entryId] is only there in playlists. */
data class Song(val track: Track, val entryId: String? = null)

/** The PC's songs and playlists. Songs only appear here once their MP3 is on the phone. */
data class Library(
    val tracks: List<Track> = emptyList(),
    val playlists: List<Playlist> = emptyList(),
) {
    private val byId = tracks.associateBy { it.id }

    /** A playlist's songs in order, without any that haven't been downloaded yet. */
    fun songsIn(playlist: Playlist): List<Song> = playlist.entries.mapNotNull { entry ->
        byId[entry.trackId]?.let { Song(it, entry.id.ifEmpty { null }) }
    }

    fun toJson(): String = JSONObject()
        .put("version", VERSION)
        .put("tracks", JSONArray(tracks.map {
            JSONObject()
                .put("id", it.id)
                .put("title", it.title)
                .put("artist", it.artist)
                .put("durationMs", it.durationMs)
                .put("liked", it.liked)
                // Leaves out missing values.
                .putOpt("loudness", it.loudness)
                .putOpt("peak", it.peak)
        }))
        .put("playlists", JSONArray(playlists.map {
            JSONObject()
                .put("id", it.id)
                .put("name", it.name)
                .put("trackIds", JSONArray(it.entries.map(Entry::trackId)))
                .put("entryIds", JSONArray(it.entries.map(Entry::id)))
        }))
        .toString()

    companion object {
        const val VERSION = 1

        /** Reads the list sent by the PC, which is also how it's saved on the phone. */
        fun fromJson(text: String): Library {
            val json = JSONObject(text)
            if (json.getInt("version") > VERSION) {
                throw SyncException("Hush on your PC is newer. Update the phone app.")
            }
            return Library(
                tracks = json.getJSONArray("tracks").objects().map {
                    Track(
                        id = safeId(it.getString("id")),
                        title = it.getString("title"),
                        artist = it.getString("artist"),
                        durationMs = it.getLong("durationMs"),
                        liked = it.getBoolean("liked"),
                        loudness = it.number("loudness"),
                        peak = it.number("peak"),
                    )
                },
                playlists = json.getJSONArray("playlists").objects().map {
                    val ids = it.getJSONArray("trackIds")
                    // Missing if Hush on the PC is older.
                    val entryIds = it.optJSONArray("entryIds")
                    Playlist(
                        id = it.getString("id"),
                        name = it.getString("name"),
                        entries = List(ids.length()) { index ->
                            Entry(entryIds?.getString(index).orEmpty(), ids.getString(index))
                        },
                    )
                },
            )
        }

        private fun JSONArray.objects() = List(length()) { getJSONObject(it) }

        private fun JSONObject.number(name: String) = if (isNull(name)) null else getDouble(name)

        /** IDs become filenames, so they must not be able to point to another folder. */
        private fun safeId(id: String): String {
            val safe = id.isNotEmpty() && id.length <= 64 &&
                id.all { it in 'a'..'z' || it in 'A'..'Z' || it in '0'..'9' || it == '-' }
            if (!safe) throw SyncException("Your PC sent a song that Hush doesn't understand.")
            return id
        }
    }
}

/** Moves a finished file into place in one step, replacing any older one. */
fun replace(from: File, to: File) {
    Files.move(from.toPath(), to.toPath(), ATOMIC_MOVE, REPLACE_EXISTING)
}

/** Files in the app's private storage, which Android deletes if the app is uninstalled. */
class LibraryFiles(private val root: File) {
    private val list = File(root, "library.json")
    private val songs = File(root, "songs")

    init {
        songs.mkdirs()
    }

    fun audio(id: String) = File(songs, "$id.mp3")
    fun cover(id: String) = File(songs, "$id.jpg")

    fun load(): Library {
        if (!list.isFile) return Library()
        val saved = Library.fromJson(list.readText())
        return saved.copy(tracks = saved.tracks.filter { audio(it.id).isFile })
    }

    /** Replaces the old list in one step, so closing the app can't leave half a list. */
    fun save(library: Library) {
        val new = File(root, "library.json.new")
        saving {
            new.outputStream().use {
                it.write(library.toJson().toByteArray())
                it.fd.sync()
            }
            replace(new, list)
        }
    }

    /** Deletes every other song, and unfinished downloads. */
    fun removeAllExcept(tracks: List<Track>) {
        val keep = tracks.flatMap { listOf(audio(it.id).name, cover(it.id).name) }.toSet()
        songs.listFiles()?.filter { it.name !in keep }?.forEach { it.delete() }
    }
}
