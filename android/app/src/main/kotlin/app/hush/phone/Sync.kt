package app.hush.phone

import java.io.File
import java.io.IOException
import java.net.HttpURLConnection
import java.net.URL

/** A problem to show as it is. */
open class SyncException(message: String) : IOException(message)

/** The PC no longer has many of the phone's songs, so the user should confirm first. */
class ManyRemovals(val count: Int) : SyncException("Your PC no longer has $count of these songs.")

/** The PC to sync with, as shown in Hush's settings on the PC. */
data class Pc(val address: String, val code: String)

data class SyncResult(val added: Int, val removed: Int, val failed: Int)

/** Copies whatever is new from the PC. Slow, so it must not run on the main thread. */
class Sync(private val pc: Pc, private val files: LibraryFiles) {

    /**
     * [onProgress] gets how many songs have been checked and how many there are. [onLibrary] gets
     * the library each time it grows, so new songs can be played before the rest arrive.
     */
    fun run(
        current: Library,
        allowManyRemovals: Boolean = false,
        onProgress: (done: Int, total: Int) -> Unit = { _, _ -> },
        onLibrary: (Library) -> Unit = {},
    ): SyncResult {
        val latest = Library.fromJson(open("/v1/library") { it.readBytes().decodeToString() })
        val latestIds = latest.tracks.map { it.id }.toSet()
        val removed = current.tracks.count { it.id !in latestIds }
        // A few deleted songs are normal. Losing most of them may be a mistake on the PC.
        if (!allowManyRemovals && removed > 5 && removed * 2 > current.tracks.size) {
            throw ManyRemovals(removed)
        }

        fun publish(): Library {
            val ready = latest.copy(tracks = latest.tracks.filter { files.audio(it.id).isFile })
            files.save(ready)
            onLibrary(ready)
            return ready
        }
        // Titles, playlists and likes update first, because they're already here.
        publish()

        var added = 0
        var failed = 0
        latest.tracks.forEachIndexed { index, track ->
            onProgress(index, latest.tracks.size)
            val audio = files.audio(track.id)
            val cover = files.cover(track.id)
            if (!cover.isFile) download("/v1/tracks/${track.id}/cover", cover)
            if (!audio.isFile) {
                if (download("/v1/tracks/${track.id}/audio", audio)) {
                    added++
                    publish()
                } else {
                    failed++
                }
            }
        }
        files.removeAllExcept(publish())
        return SyncResult(added, removed, failed)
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
                    partial.outputStream().use { output ->
                        val bytes = input.copyTo(output)
                        output.fd.sync()
                        bytes
                    }
                }
                if (copied != connection.contentLengthLong) throw IOException("The download stopped early.")
            }
            replace(partial, destination)
            return true
        } catch (_: NotOnPc) {
            return false
        } finally {
            partial.delete()
        }
    }

    private class NotOnPc : IOException()

    private fun <T> open(path: String, read: (HttpURLConnection) -> T): T {
        val url = try {
            URL("http://${pc.address.trim()}$path")
        } catch (_: IOException) {
            throw SyncException("That address doesn't look right.")
        }
        val connection = url.openConnection() as HttpURLConnection
        connection.connectTimeout = 4_000
        connection.readTimeout = 15_000
        connection.instanceFollowRedirects = false
        connection.setRequestProperty("X-Hush-Code", pc.code.trim())
        try {
            return when (connection.responseCode) {
                200 -> read(connection)
                401 -> throw SyncException("That code is wrong. Check Settings in Hush on your PC.")
                404 -> throw NotOnPc()
                503 -> throw SyncException("Hush on your PC can't find its music folder.")
                else -> throw SyncException("Your PC sent an unexpected reply.")
            }
        } finally {
            connection.disconnect()
        }
    }

    private fun HttpURLConnection.readBytes() = inputStream.use { it.readBytes() }
}
