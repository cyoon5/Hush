package app.hush.phone

import android.app.Application
import android.content.Context
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.launch
import java.io.IOException
import java.util.concurrent.atomic.AtomicBoolean

sealed interface SyncState {
    data object Idle : SyncState
    data class Running(val done: Int, val total: Int) : SyncState
    data class Finished(val message: String) : SyncState
    data class NeedsConfirmation(val removals: Int) : SyncState
}

/** Holds what the screens and the player share. It lasts as long as the app is running. */
class HushApp : Application() {
    lateinit var files: LibraryFiles
        private set

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val settings by lazy { getSharedPreferences("hush", Context.MODE_PRIVATE) }
    private val syncing = AtomicBoolean()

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
        _library.value = runCatching { files.load() }.getOrDefault(Library())
        val address = settings.getString("address", null)
        val code = settings.getString("code", null)
        if (address != null && code != null) _pc.value = Pc(address, code)
    }

    fun setPc(pc: Pc) {
        settings.edit().putString("address", pc.address).putString("code", pc.code).apply()
        _pc.value = pc
        sync()
    }

    /** Does nothing if there's no PC yet or a sync is already running. */
    fun sync(allowManyRemovals: Boolean = false) {
        val pc = _pc.value ?: return
        if (!syncing.compareAndSet(false, true)) return
        _sync.value = SyncState.Running(0, 0)
        scope.launch {
            try {
                val result = Sync(pc, files).run(
                    current = _library.value,
                    allowManyRemovals = allowManyRemovals,
                    onProgress = { done, total -> _sync.value = SyncState.Running(done, total) },
                    onLibrary = { _library.value = it },
                )
                _sync.value = SyncState.Finished(describe(result))
            } catch (e: ManyRemovals) {
                _sync.value = SyncState.NeedsConfirmation(e.count)
            } catch (e: SyncException) {
                _sync.value = SyncState.Finished(e.message ?: "Couldn't sync.")
            } catch (_: IOException) {
                _sync.value = SyncState.Finished("Couldn't reach your PC. Your songs still play.")
            } catch (_: org.json.JSONException) {
                _sync.value = SyncState.Finished("Your PC sent an unexpected reply.")
            } finally {
                syncing.set(false)
            }
        }
    }

    fun dismissSync() {
        _sync.value = SyncState.Idle
    }

    private fun describe(result: SyncResult): String {
        fun songs(count: Int) = if (count == 1) "1 song" else "$count songs"
        val parts = buildList {
            if (result.added > 0) add("${songs(result.added)} added")
            if (result.removed > 0) add("${songs(result.removed)} removed")
            if (result.failed > 0) add("${songs(result.failed)} missing on your PC")
        }
        return if (parts.isEmpty()) "Up to date" else parts.joinToString(", ")
    }
}
