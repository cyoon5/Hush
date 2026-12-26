package app.hush.phone

import android.app.Application
import android.content.Context
import app.hush.phone.PlaylistChange.Action
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import java.io.IOException
import java.util.UUID
import java.util.concurrent.atomic.AtomicBoolean

sealed interface SyncState {
    data object Idle : SyncState
    data class Running(val done: Int, val total: Int) : SyncState
    data class Finished(val message: String) : SyncState
    data class NeedsConfirmation(val songs: Set<String>) : SyncState
}

/** Holds what the screens and the player share. It lasts as long as the app is running. */
class HushApp : Application() {
    lateinit var files: LibraryFiles
        private set

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val settings by lazy { getSharedPreferences("hush", Context.MODE_PRIVATE) }
    private val syncing = AtomicBoolean()
    /** Only one thing talks to the PC and saves the library at a time. */
    private val connection = Mutex()
    private lateinit var likes: PendingLikes
    private lateinit var playlists: PendingPlaylists

    private val _library = MutableStateFlow(Library())
    val library: StateFlow<Library> = _library
    private val _sync = MutableStateFlow<SyncState>(SyncState.Idle)
    val sync: StateFlow<SyncState> = _sync
    private val _pc = MutableStateFlow<Pc?>(null)
    val pc: StateFlow<Pc?> = _pc

    override fun onCreate() {
        super.onCreate()
        files = LibraryFiles(filesDir)
        // A damaged list isn't fatal, because the next sync replaces it.
        likes = PendingLikes(settings.getString("likes", null)) {
            settings.edit().putString("likes", it).apply()
        }
        playlists = PendingPlaylists(settings.getString("playlists", null)) {
            settings.edit().putString("playlists", it).apply()
        }
        _library.value = withChanges(runCatching { files.load() }.getOrDefault(Library()))
        val address = settings.getString("address", null)
        val code = settings.getString("code", null)
        // Missing if this phone was paired before connections were encrypted.
        val fingerprint = settings.getString("fingerprint", null)
        if (address != null && code != null && fingerprint != null) _pc.value = Pc(address, code, fingerprint)
    }

    fun setPc(pc: Pc) {
        settings.edit()
            .putString("address", pc.address)
            .putString("code", pc.code)
            .putString("fingerprint", pc.fingerprint)
            .apply()
        _pc.value = pc
        // If a sync with the old details is still running, it starts this one when it ends.
        sync()
    }

    /** Changes a like at once, and tells the PC now or whenever it can next be reached. */
    fun setLiked(id: String, liked: Boolean) {
        likes.set(id, liked)
        changed()
    }

    /** Returns the new playlist's ID. */
    fun createPlaylist(name: String): String {
        val id = newId()
        changePlaylists(PlaylistChange(id, Action.create, name.trim()))
        return id
    }

    fun renamePlaylist(id: String, name: String) =
        changePlaylists(PlaylistChange(id, Action.rename, name.trim()))

    /** The songs stay in the library. */
    fun deletePlaylist(id: String) = changePlaylists(PlaylistChange(id, Action.delete))

    fun addToPlaylist(id: String, trackIds: List<String>) = changePlaylists(
        *trackIds.map { PlaylistChange(id, Action.add, entry = Entry(newId(), it)) }.toTypedArray(),
    )

    fun removeFromPlaylist(id: String, song: Song) {
        val entry = Entry(song.entryId ?: return, song.track.id)
        changePlaylists(PlaylistChange(id, Action.remove, entry = entry))
    }

    private fun newId() = UUID.randomUUID().toString()

    private fun changePlaylists(vararg changes: PlaylistChange) {
        playlists.add(changes.toList())
        changed()
    }

    /** The PC's library, with everything that was changed on this phone. */
    private fun withChanges(library: Library) = playlists.applyTo(likes.applyTo(library))

    private fun changed() {
        _library.update(::withChanges)
        val pc = _pc.value ?: return
        scope.launch {
            connection.withLock {
                try {
                    Sync(pc, files, likes, playlists).sendChanges()
                    files.save(_library.value)
                } catch (_: IOException) {
                    // It stays in the list of changes to send, so the next sync tries again.
                }
            }
        }
    }

    /**
     * Does nothing if a sync is already running. [askAgain] asks about songs the user kept after
     * they were deleted on the PC, and [removeGone] removes them.
     */
    fun sync(askAgain: Boolean = false, removeGone: Boolean = false) {
        val pc = _pc.value
        if (pc == null) {
            _sync.value = SyncState.Finished("Tap PC to connect to Hush on your PC.")
            return
        }
        if (!syncing.compareAndSet(false, true)) return
        _sync.value = SyncState.Running(0, 0)
        val removals = Removals(settings.getStringSet("kept", null).orEmpty().toSet(), askAgain, removeGone)
        scope.launch {
            val end = try {
                val result = connection.withLock {
                    Sync(pc, files, likes, playlists).run(
                        current = _library.value,
                        removals,
                        onProgress = { done, total -> _sync.value = SyncState.Running(done, total) },
                        onLongSync = { SyncService.start(this@HushApp) },
                        // Reads the changes inside the update, so a tap at the same moment isn't lost.
                        onLibrary = { latest -> _library.update { withChanges(latest) } },
                    )
                }
                if (removeGone) settings.edit().remove("kept").apply()
                if (result.toConfirm.isEmpty()) {
                    SyncState.Finished(describe(result))
                } else {
                    SyncState.NeedsConfirmation(result.toConfirm)
                }
            } catch (e: SyncException) {
                SyncState.Finished(e.message ?: "Couldn't sync.")
            } catch (_: IOException) {
                SyncState.Finished("Couldn't reach your PC. Your songs still play.")
            } catch (_: org.json.JSONException) {
                SyncState.Finished("Your PC sent an unexpected reply.")
            }
            syncing.set(false)
            // The user may have scanned a new code in the meantime.
            if (_pc.value == pc) _sync.value = end else sync()
        }
    }

    /** Keeps songs that are gone from the PC, and doesn't ask about them again until Sync is tapped. */
    fun keepSongs(ids: Set<String>) {
        settings.edit().putStringSet("kept", settings.getStringSet("kept", null).orEmpty() + ids).apply()
        _sync.value = SyncState.Finished("Kept ${songs(ids.size)}")
    }

    private fun songs(count: Int) = if (count == 1) "1 song" else "$count songs"

    private fun describe(result: SyncResult): String {
        val parts = buildList {
            if (result.added > 0) add("${songs(result.added)} added")
            if (result.removed > 0) add("${songs(result.removed)} removed")
            if (result.updated > 0) add("${songs(result.updated)} updated")
            if (result.failed > 0) add("${songs(result.failed)} couldn't be copied")
        }
        if (result.pcTooOld) return "Update Hush on your PC to sync your playlists"
        return if (parts.isEmpty()) "Up to date" else parts.joinToString(", ")
    }
}
