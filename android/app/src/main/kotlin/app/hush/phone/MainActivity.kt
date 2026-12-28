package app.hush.phone

import android.content.ComponentName
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.compose.BackHandler
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.systemBarsPadding
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.darkColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.compose.LifecycleStartEffect
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.media3.common.MediaItem
import androidx.media3.common.Player
import androidx.media3.session.MediaController
import androidx.media3.session.SessionToken
import com.google.mlkit.vision.barcode.common.Barcode
import com.google.mlkit.vision.codescanner.GmsBarcodeScannerOptions
import com.google.mlkit.vision.codescanner.GmsBarcodeScanning
import java.util.concurrent.ExecutionException

private val Colors = darkColorScheme(
    primary = Color(0xFFEDEDED),
    onPrimary = Color.Black,
    background = Color.Black,
    onBackground = Color(0xFFEDEDED),
    surface = Color.Black,
    onSurface = Color(0xFFEDEDED),
    surfaceVariant = Color(0xFF262626),
    onSurfaceVariant = Color(0xFFA1A1A1),
    surfaceContainerHigh = Color(0xFF161616),
    secondaryContainer = Color(0xFF3A3A3A),
    outline = Color(0xFF3A3A3A),
    outlineVariant = Color(0xFF262626),
)

class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val dark = SystemBarStyle.dark(android.graphics.Color.TRANSPARENT)
        enableEdgeToEdge(dark, dark)
        val app = application as HushApp
        setContent {
            MaterialTheme(colorScheme = Colors) {
                Surface(Modifier.fillMaxSize()) {
                    val pc by app.pc.collectAsStateWithLifecycle()
                    var pairing by rememberSaveable { mutableStateOf(false) }
                    val library by app.library.collectAsStateWithLifecycle()
                    // Songs that are already here can be played without a PC.
                    val required = pc == null && library.tracks.isEmpty()
                    if (required || pairing) {
                        BackHandler(enabled = !required) { pairing = false }
                        PairScreen {
                            app.setPc(it)
                            pairing = false
                        }
                    } else {
                        LibraryScreen(app, onPair = { pairing = true })
                    }
                }
            }
        }
    }
}

@Composable
private fun PairScreen(onPair: (Pc) -> Unit) {
    val context = LocalContext.current
    var problem by rememberSaveable { mutableStateOf<String?>(null) }
    fun scan() {
        problem = null
        val options = GmsBarcodeScannerOptions.Builder().setBarcodeFormats(Barcode.FORMAT_QR_CODE).build()
        GmsBarcodeScanning.getClient(context, options).startScan()
            .addOnSuccessListener { found ->
                val pc = found.rawValue?.let(Pc::fromQr)
                if (pc != null) onPair(pc) else problem = "That isn't a Hush code."
            }
            .addOnFailureListener {
                problem = "The scanner isn't ready. Connect to the internet and try again in a minute."
            }
    }
    Column(
        Modifier.fillMaxSize().systemBarsPadding().padding(24.dp),
        verticalArrangement = Arrangement.Center,
    ) {
        Text("Connect to your PC", fontSize = 26.sp, fontWeight = FontWeight.Bold)
        Text(
            "On your PC, open Hush, go to Settings and turn on Phone. Then scan the code it shows. " +
                "Both devices need to be on the same network.",
            Modifier.padding(vertical = 12.dp),
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        Button(::scan, Modifier.fillMaxWidth().padding(top = 12.dp)) { Text("Scan code") }
        problem?.let { Text(it, Modifier.padding(top = 16.dp)) }
    }
}

private enum class Tab(val label: String) { Library("Library"), Liked("Liked"), Playlists("Playlists") }

@Composable
private fun LibraryScreen(app: HushApp, onPair: () -> Unit) {
    val library by app.library.collectAsStateWithLifecycle()
    val sync by app.sync.collectAsStateWithLifecycle()
    val player = rememberPlayer()
    val playing = rememberNowPlaying(player)
    var tab by rememberSaveable { mutableStateOf(Tab.Library) }
    var playlistId by rememberSaveable { mutableStateOf<String?>(null) }
    val playlist = library.playlists.find { it.id == playlistId }
    /** Whether songs are being chosen for the open playlist. */
    var picking by rememberSaveable { mutableStateOf(false) }
    var dialog by remember { mutableStateOf<PlaylistDialog?>(null) }
    var playerOpen by rememberSaveable { mutableStateOf(false) }
    var source by rememberSaveable { mutableStateOf("Now playing") }
    val focus = LocalFocusManager.current
    val liked = library.tracks.any { it.id == playing?.id && it.liked }
    val onLike = { playing?.let { app.setLiked(it.id, !liked) } ?: Unit }

    // Checks for new songs whenever the app is opened.
    LifecycleStartEffect(Unit) {
        app.sync()
        onStopOrDispose { }
    }
    BackHandler(enabled = playlist != null) { if (picking) picking = false else playlistId = null }

    val swipe = rememberSongSwipe()
    val swiping = swipe.on(player, enabled = playing != null && !picking)
    Column(Modifier.fillMaxSize().then(swiping).systemBarsPadding().imePadding()) {
        Row(Modifier.padding(horizontal = 8.dp), verticalAlignment = Alignment.CenterVertically) {
            Tab.entries.forEach {
                TextButton(onClick = { tab = it; playlistId = null; picking = false }) {
                    Text(
                        it.label,
                        color = if (it == tab) Color(0xFFEDEDED) else Color(0xFF6E6E6E),
                        fontWeight = FontWeight.SemiBold,
                    )
                }
            }
            Spacer(Modifier.weight(1f))
            TextButton(onClick = onPair) { Text("PC") }
            TextButton(onClick = { app.sync(askAgain = true) }, enabled = sync !is SyncState.Running) { Text("Sync") }
        }
        SyncStatus(sync, app)
        Box(Modifier.weight(1f)) {
            // This must be a lambda. Compose treats references to a local function as unchanged, so
            // the list would keep using the player from before it connected.
            val play: (String, List<Track>, Int) -> Unit = { from, tracks, index ->
                player?.run {
                    focus.clearFocus()
                    source = from
                    setMediaItems(tracks.map { MediaItem.Builder().setMediaId(it.id).build() }, index, 0)
                    prepare()
                    play()
                }
            }
            val add: (Song) -> Unit = { dialog = PlaylistDialog.AddSong(it.track.id) }
            val like: (Track) -> Unit = { app.setLiked(it.id, !it.liked) }
            when {
                playlist != null && picking -> SongPicker(playlist, library.tracks, app.files) {
                    app.addToPlaylist(playlist.id, it)
                    picking = false
                }
                playlist != null -> TrackList(
                    playlist.name,
                    library.songsIn(playlist),
                    app.files,
                    playing?.id,
                    play,
                    like,
                    add,
                    onRemove = { app.removeFromPlaylist(playlist.id, it) },
                ) {
                    // Lines the first button's text up with the title.
                    Row(Modifier.offset(x = (-12).dp)) {
                        TextButton({ picking = true }) { Text("Add songs") }
                        TextButton({ dialog = PlaylistDialog.Rename(playlist) }) { Text("Rename") }
                        TextButton({ dialog = PlaylistDialog.Delete(playlist) }) { Text("Delete") }
                    }
                }
                tab == Tab.Playlists -> ScrollList(Modifier.fillMaxSize()) {
                    item {
                        Row(
                            Modifier
                                .fillMaxWidth()
                                .clickable { dialog = PlaylistDialog.Create() }
                                .padding(20.dp),
                            horizontalArrangement = Arrangement.spacedBy(12.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Icon(painterResource(R.drawable.ic_add), null, Modifier.size(20.dp))
                            Text("New playlist", fontWeight = FontWeight.SemiBold)
                        }
                    }
                    items(library.playlists, key = { it.id }) {
                        Row(
                            Modifier.fillMaxWidth().clickable { playlistId = it.id }.padding(20.dp),
                            horizontalArrangement = Arrangement.SpaceBetween,
                        ) {
                            Text(it.name, fontWeight = FontWeight.SemiBold)
                            Text("${library.songsIn(it).size}", color = MaterialTheme.colorScheme.onSurfaceVariant)
                        }
                    }
                }
                else -> {
                    val tracks = if (tab == Tab.Liked) library.tracks.filter { it.liked } else library.tracks
                    TrackList(tab.label, tracks.map { Song(it) }, app.files, playing?.id, play, like, add)
                }
            }
        }
        if (player != null && playing != null) {
            MiniPlayer(player, playing, app.files, liked, swipe, onLike, onOpen = { playerOpen = true })
        }
    }
    PlaylistDialogs(dialog, library.playlists, app, onChange = { dialog = it }) { playlistId = it }
    if (player != null && playing != null) {
        PlayerScreen(
            open = playerOpen,
            player,
            playing,
            source,
            app.files,
            liked,
            onLike,
            onClose = { playerOpen = false },
        )
    }
}

@Composable
private fun SyncStatus(sync: SyncState, app: HushApp) {
    val text = when (sync) {
        is SyncState.Running -> if (sync.total > 0) "Syncing ${sync.done + 1} of ${sync.total}" else "Looking for your PC…"
        is SyncState.Finished -> sync.message
        else -> null
    }
    if (text != null) {
        Text(
            text,
            Modifier.padding(horizontal = 20.dp, vertical = 4.dp),
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            fontSize = 13.sp,
        )
    }
    if (sync is SyncState.NeedsConfirmation) {
        AlertDialog(
            onDismissRequest = { app.keepSongs(sync.songs) },
            title = { Text("Remove ${sync.songs.size} songs?") },
            text = { Text("Your PC no longer has these songs. Removing them deletes them from this phone.") },
            confirmButton = { TextButton({ app.sync(removeGone = true) }) { Text("Remove") } },
            dismissButton = { TextButton({ app.keepSongs(sync.songs) }) { Text("Keep") } },
        )
    }
}

@Composable
private fun TrackList(
    title: String,
    songs: List<Song>,
    files: LibraryFiles,
    playingId: String?,
    /** Gets the list's name, its songs and the chosen song's place. */
    onPlay: (String, List<Track>, Int) -> Unit,
    onLike: (Track) -> Unit,
    onAdd: (Song) -> Unit,
    onRemove: ((Song) -> Unit)? = null,
    buttons: @Composable () -> Unit = {},
) {
    var query by rememberSaveable(title) { mutableStateOf("") }
    val shown = remember(songs, query) { songs.search(query) }
    ScrollList(Modifier.fillMaxSize()) {
        item {
            Column(Modifier.padding(horizontal = 20.dp, vertical = 12.dp)) {
                Text(title, fontSize = 28.sp, fontWeight = FontWeight.Bold)
                Text(
                    if (songs.size == 1) "1 song" else "${songs.size} songs",
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                buttons()
                if (songs.isNotEmpty()) SearchBox(query) { query = it }
                if (shown.isEmpty() && songs.isNotEmpty()) {
                    Text("No songs match your search.", Modifier.padding(top = 16.dp))
                }
            }
        }
        // A playlist can hold the same song twice, so its place is what identifies a row.
        itemsIndexed(shown) { index, song ->
            val track = song.track
            Row(
                Modifier
                    .fillMaxWidth()
                    .background(if (track.id == playingId) Color(0xFF161616) else Color.Black)
                    .clickable { onPlay(title, shown.map { it.track }, index) }
                    .padding(start = 20.dp, end = 4.dp, top = 8.dp, bottom = 8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Cover(files.cover(track.id), Modifier.size(48.dp))
                Names(track.title, track.artist, Modifier.weight(1f).padding(start = 14.dp))
                PlayerButton(
                    if (track.liked) R.drawable.ic_heart_filled else R.drawable.ic_heart,
                    if (track.liked) "Unlike ${track.title}" else "Like ${track.title}",
                    active = track.liked,
                    size = 20,
                ) { onLike(track) }
                Text(time(track.durationMs), color = MaterialTheme.colorScheme.onSurfaceVariant, fontSize = 13.sp)
                // Entries from an older Hush on the PC can't be removed.
                val remove = onRemove?.takeIf { song.entryId != null }?.let { { it(song) } }
                SongMenu(track.title, onAdd = { onAdd(song) }, remove)
            }
        }
    }
}

@Composable
fun SearchBox(query: String, onChange: (String) -> Unit) {
    val focus = LocalFocusManager.current
    OutlinedTextField(
        value = query,
        onValueChange = onChange,
        modifier = Modifier.fillMaxWidth().padding(top = 12.dp),
        placeholder = { Text("Search title or artist") },
        trailingIcon = {
            if (query.isNotEmpty()) PlayerButton(R.drawable.ic_close, "Clear search") { onChange("") }
        },
        singleLine = true,
        keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
        keyboardActions = KeyboardActions(onSearch = { focus.clearFocus() }),
    )
}

/** Connects to the playback service while the screen is open. */
@Composable
private fun rememberPlayer(): Player? {
    val context = LocalContext.current.applicationContext
    var player by remember { mutableStateOf<Player?>(null) }
    DisposableEffect(Unit) {
        val token = SessionToken(context, ComponentName(context, PlaybackService::class.java))
        val future = MediaController.Builder(context, token).buildAsync()
        future.addListener({
            player = try {
                if (future.isCancelled) null else future.get()
            } catch (_: ExecutionException) {
                null
            }
        }, context.mainExecutor)
        onDispose { MediaController.releaseFuture(future) }
    }
    return player
}

@Composable
private fun rememberNowPlaying(player: Player?): NowPlaying? {
    var now by remember { mutableStateOf<NowPlaying?>(null) }
    DisposableEffect(player) {
        fun update() {
            now = player?.currentMediaItem?.let {
                NowPlaying(
                    it.mediaId,
                    player.mediaMetadata.title?.toString().orEmpty(),
                    player.mediaMetadata.artist?.toString().orEmpty(),
                    player.isPlaying,
                    player.shuffleModeEnabled,
                    player.repeatMode,
                )
            }
        }
        val listener = object : Player.Listener {
            override fun onEvents(player: Player, events: Player.Events) = update()
        }
        player?.addListener(listener)
        update()
        onDispose { player?.removeListener(listener) }
    }
    return now
}
