package app.hush.phone

import java.io.File
import java.io.IOException
import java.net.URL
import javax.net.ssl.HttpsURLConnection

/** A problem to show as it is. It stops the sync. */
open class SyncException(message: String) : IOException(message)

class StorageProblem : SyncException("Your phone couldn't save a song. Check that it has free space.")

data class SyncResult(
    val added: Int = 0,
    /** Songs whose audio was replaced on the PC. */
    val updated: Int = 0,
    val removed: Int = 0,
    val failed: Int = 0,
    /** Songs that are gone from the PC, but stay on the phone until the user decides. */
    val toConfirm: Set<String> = emptySet(),
    /** Whether Hush on the PC can't change playlists yet. */
    val pcTooOld: Boolean = false,
)

/** What to do with songs that are no longer on the PC. */
data class Removals(
    /** Songs the user already chose to keep. */
    val keep: Set<String> = emptySet(),
    /** Asks about the songs in [keep] again. */
    val askAgain: Boolean = false,
    /** The user agreed to remove everything that's gone. */
    val allowAll: Boolean = false,
)

/** Copies whatever is new from the PC. Slow, so it must not run on the main thread. */
class Sync(
    private val pc: Pc,
    private val files: LibraryFiles,
    private val likes: PendingLikes,
    private val playlists: PendingPlaylists,
) {
    private val certificate = PinnedCertificate(pc.fingerprint)
    private val sockets = certificate.socketFactory()

    /**
     * [onProgress] gets how many songs have been checked and how many there are. [onLibrary] gets
     * the library as it grows, so new songs can be played before the rest arrive. [onLongSync] runs
     * once if there's a lot to download.
     */
    fun run(
        current: Library,
        removals: Removals = Removals(),
        onProgress: (done: Int, total: Int) -> Unit = { _, _ -> },
        onLongSync: () -> Unit = {},
        onLibrary: (Library) -> Unit = {},
    ): SyncResult {
        // Sent first, so that the PC's list already includes them.
        val pcTooOld = !sendChanges()
        val latest = Library.fromJson(open("/v1/library") { it.inputStream.use { body -> body.readBytes() } }.decodeToString())

        val latestIds = latest.tracks.map { it.id }.toSet()
        val gone = current.tracks.filter { it.id !in latestIds }
        val (kept, newlyGone) = gone.partition { it.id in removals.keep }
        // A few deleted songs are normal. Losing most of them may be a mistake on the PC.
        val many = newlyGone.size > 5 && newlyGone.size * 2 > current.tracks.size
        val ask = !removals.allowAll && (many || (removals.askAgain && kept.isNotEmpty()))
        val staying = when {
            removals.allowAll -> emptyList()
            ask -> gone
            else -> kept
        }

        val before = current.tracks.associateBy { it.id }
        val outdated = latest.tracks
            .filter { new -> before[new.id]?.let { audioChanged(it, new) } == true }
            .map { it.id }
            .toMutableSet()

        // Runs before anything is saved, because a full phone can't save until this frees space.
        files.removeAllExcept(latest.tracks + staying)

        fun publish() {
            val ready = latest.tracks.filter { files.audio(it.id).isFile }.map { track ->
                val old = before[track.id]
                // Keeps the old loudness with the old audio. This also means that the next sync
                // will still notice the change if this one is interrupted.
                if (track.id in outdated && old != null) {
                    track.copy(loudness = old.loudness, peak = old.peak)
                } else {
                    track
                }
            }
            val library = latest.copy(tracks = ready + staying)
            files.save(library)
            // The app adds changes that are still waiting to be sent.
            onLibrary(library)
        }
        // Titles, playlists and likes update first, because they're already here.
        publish()

        fun needsAudio(track: Track) = track.id in outdated || !files.audio(track.id).isFile
        if (latest.tracks.count(::needsAudio) >= LONG_SYNC) onLongSync()

        var added = 0
        var updated = 0
        var failed = 0
        var failedInARow = 0
        var unpublished = 0
        var published = System.nanoTime()
        try {
            latest.tracks.forEachIndexed { index, track ->
                onProgress(index, latest.tracks.size)
                try {
                    val replacing = track.id in outdated
                    val cover = files.cover(track.id)
                    if (replacing || !cover.isFile) download("/v1/tracks/${track.id}/cover", cover)
                    if (needsAudio(track)) {
                        if (download("/v1/tracks/${track.id}/audio", files.audio(track.id))) {
                            outdated.remove(track.id)
                            if (replacing) updated++ else added++
                            unpublished++
                        } else {
                            failed++
                        }
                    }
                    failedInARow = 0
                } catch (e: SyncException) {
                    throw e
                } catch (e: IOException) {
                    // One bad song shouldn't stop the rest, but several mean the PC is gone.
                    failed++
                    if (++failedInARow == 3) throw e
                }
                // Saving after every song would make a large first sync slow.
                val waited = System.nanoTime() - published
                if (unpublished >= 25 || (unpublished > 0 && waited > 2_000_000_000)) {
                    publish()
                    unpublished = 0
                    published = System.nanoTime()
                }
            }
        } finally {
            if (unpublished > 0) publish()
        }
        return SyncResult(
            added,
            updated,
            removed = gone.size - staying.size,
            failed,
            toConfirm = if (ask) staying.map { it.id }.toSet() else emptySet(),
            pcTooOld,
        )
    }

    /**
     * The PC measures how loud a song is from its sound alone, so this changes if the MP3 is
     * replaced but not if its title is edited.
     */
    private fun audioChanged(old: Track, new: Track): Boolean =
        old.loudness != null && new.loudness != null &&
            (old.loudness != new.loudness || old.peak != new.peak)

    /**
     * Tells the PC about likes and playlists that were changed on the phone. Returns false if Hush
     * on the PC is too old for playlists. Those changes wait, and songs can still sync.
     */
    fun sendChanges(): Boolean {
        for ((id, liked) in likes.all()) {
            try {
                open("/v1/tracks/$id/${if (liked) "like" else "unlike"}", method = "POST") {}
            } catch (_: NotOnPc) {
                // The song was deleted, so there's nothing left to like.
            }
            likes.sent(id, liked)
        }
        for (change in playlists.all()) {
            try {
                open(
                    "/v1/playlists/${change.playlistId}/${change.action.name}",
                    method = "POST",
                    body = change.toJson().toString().toByteArray(),
                ) {}
            } catch (_: NotOnPc) {
                // The playlist or song was deleted on the PC, which wins.
            } catch (_: TooOld) {
                return false
            }
            playlists.sent(change)
        }
        return true
    }

    /**
     * Returns false if the PC doesn't have the file. The file only gets its real name once all of
     * it has arrived.
     */
    private fun download(path: String, destination: File): Boolean {
        val partial = File(destination.path + ".part")
        try {
            open(path) { connection ->
                val copied = connection.inputStream.use { input ->
                    val buffer = ByteArray(64 * 1024)
                    var total = 0L
                    // Tells problems with the phone's storage apart from problems with the network.
                    val output = saving { partial.outputStream() }
                    output.use {
                        while (true) {
                            val count = input.read(buffer)
                            if (count < 0) break
                            saving { output.write(buffer, 0, count) }
                            total += count
                        }
                        saving { output.fd.sync() }
                    }
                    total
                }
                if (copied != connection.contentLengthLong) throw IOException("The download stopped early.")
            }
            saving { replace(partial, destination) }
            return true
        } catch (_: NotOnPc) {
            return false
        } finally {
            partial.delete()
        }
    }

    private class NotOnPc : IOException()

    private class TooOld : SyncException("Update Hush on your PC.")

    private fun <T> open(
        path: String,
        method: String = "GET",
        body: ByteArray = ByteArray(0),
        read: (HttpsURLConnection) -> T,
    ): T {
        val connection = URL("https://${pc.address}$path").openConnection() as HttpsURLConnection
        connection.sslSocketFactory = sockets
        // The fingerprint already proves which PC this is, wherever it is on the network.
        connection.setHostnameVerifier { _, _ -> true }
        connection.connectTimeout = 4_000
        connection.readTimeout = 15_000
        connection.instanceFollowRedirects = false
        connection.setRequestProperty("X-Hush-Code", pc.code)
        try {
            if (method == "POST") {
                connection.doOutput = true
                connection.setFixedLengthStreamingMode(body.size)
                connection.outputStream.use { it.write(body) }
            }
            return when (connection.responseCode) {
                200 -> read(connection)
                401 -> throw SyncException("Your PC has a new code. Tap PC to scan it.")
                // The PC refuses a change with 400 if it could never work, so it isn't tried again.
                400, 404 -> throw NotOnPc()
                405 -> throw TooOld()
                503 -> throw SyncException("Hush on your PC can't find its music folder.")
                else -> throw SyncException("Your PC sent an unexpected reply.")
            }
        } catch (e: IOException) {
            if (certificate.refused) {
                throw SyncException("Another device answered instead of your PC. If you reinstalled Hush, tap PC to scan again.")
            }
            throw e
        } finally {
            connection.disconnect()
        }
    }

    private companion object {
        /** How many new songs are enough to keep syncing after the app is closed. */
        const val LONG_SYNC = 5
    }
}

/** Runs something that writes to the phone's storage. */
fun <T> saving(action: () -> T): T = try {
    action()
} catch (_: IOException) {
    throw StorageProblem()
}
