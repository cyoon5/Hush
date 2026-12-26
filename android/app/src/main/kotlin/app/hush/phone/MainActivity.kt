package app.hush.phone

import android.content.ComponentName
import android.graphics.BitmapFactory
import android.os.Bundle
import android.util.LruCache
import androidx.activity.ComponentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.compose.BackHandler
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.systemBarsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Slider
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.darkColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.compose.LifecycleStartEffect
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.media3.common.MediaItem
import androidx.media3.common.Player
import androidx.media3.session.MediaController
import androidx.media3.session.SessionToken
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext
import java.io.File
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
                    Box(Modifier.systemBarsPadding().imePadding()) {
                        if (pc == null || pairing) {
                            BackHandler(enabled = pc != null) { pairing = false }
                            PairScreen(pc) {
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
}

@Composable
private fun PairScreen(current: Pc?, onPair: (Pc) -> Unit) {
    var address by rememberSaveable { mutableStateOf(current?.address.orEmpty()) }
    var code by rememberSaveable { mutableStateOf(current?.code.orEmpty()) }
    Column(Modifier.fillMaxSize().padding(24.dp), verticalArrangement = Arrangement.Center) {
        Text("Connect to your PC", fontSize = 26.sp, fontWeight = FontWeight.Bold)
        Text(
            "On your PC, open Hush, go to Settings and turn on Phone. Then type what it shows here.",
            Modifier.padding(vertical = 12.dp),
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        val field = Modifier.fillMaxWidth().padding(vertical = 6.dp)
        OutlinedTextField(address, { address = it }, field, label = { Text("Address") }, singleLine = true)
        OutlinedTextField(code, { code = it }, field, label = { Text("Code") }, singleLine = true)
        Button(
            onClick = { onPair(Pc(address.trim(), code.trim())) },
            Modifier.fillMaxWidth().padding(top = 12.dp),
            enabled = address.isNotBlank() && code.isNotBlank(),
        ) { Text("Connect") }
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

    // Checks for new songs whenever the app is opened.
    LifecycleStartEffect(Unit) {
        app.sync()
        onStopOrDispose { }
    }
    BackHandler(enabled = playlist != null) { playlistId = null }

    Column(Modifier.fillMaxSize()) {
        Row(Modifier.padding(horizontal = 8.dp), verticalAlignment = Alignment.CenterVertically) {
            Tab.entries.forEach {
                TextButton(onClick = { tab = it; playlistId = null }) {
                    Text(
                        it.label,
                        color = if (it == tab) Color(0xFFEDEDED) else Color(0xFF6E6E6E),
                        fontWeight = FontWeight.SemiBold,
                    )
                }
            }
            Spacer(Modifier.weight(1f))
            TextButton(onClick = onPair) { Text("PC") }
            TextButton(onClick = { app.sync() }, enabled = sync !is SyncState.Running) { Text("Sync") }
        }
        SyncStatus(sync, app)
        Box(Modifier.weight(1f)) {
            fun play(tracks: List<Track>, index: Int) {
                player ?: return
                player.setMediaItems(tracks.map { MediaItem.Builder().setMediaId(it.id).build() }, index, 0)
                player.prepare()
                player.play()
            }
            when {
                playlist != null ->
                    TrackList(playlist.name, library.tracksIn(playlist), app.files, playing?.id, ::play)
                tab == Tab.Playlists -> LazyColumn(Modifier.fillMaxSize()) {
                    items(library.playlists, key = { it.id }) {
                        Row(
                            Modifier.fillMaxWidth().clickable { playlistId = it.id }.padding(20.dp),
                            horizontalArrangement = Arrangement.SpaceBetween,
                        ) {
                            Text(it.name, fontWeight = FontWeight.SemiBold)
                            Text("${library.tracksIn(it).size}", color = MaterialTheme.colorScheme.onSurfaceVariant)
                        }
                    }
                }
                tab == Tab.Liked ->
                    TrackList("Liked", library.tracks.filter { it.liked }, app.files, playing?.id, ::play)
                else -> TrackList("Library", library.tracks, app.files, playing?.id, ::play)
            }
        }
        if (player != null && playing != null) PlayerBar(player, playing, app.files)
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
            onDismissRequest = app::dismissSync,
            title = { Text("Remove ${sync.removals} songs?") },
            text = { Text("Your PC no longer has these songs. Removing them deletes them from this phone.") },
            confirmButton = { TextButton({ app.sync(allowManyRemovals = true) }) { Text("Remove") } },
            dismissButton = { TextButton(app::dismissSync) { Text("Keep") } },
        )
    }
}

@Composable
private fun TrackList(
    title: String,
    tracks: List<Track>,
    files: LibraryFiles,
    playingId: String?,
    onPlay: (List<Track>, Int) -> Unit,
) {
    LazyColumn(Modifier.fillMaxSize()) {
        item {
            Column(Modifier.padding(horizontal = 20.dp, vertical = 12.dp)) {
                Text(title, fontSize = 28.sp, fontWeight = FontWeight.Bold)
                Text(
                    if (tracks.size == 1) "1 song" else "${tracks.size} songs",
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }
        // A playlist can hold the same song twice, so its place is what identifies a row.
        itemsIndexed(tracks) { index, track ->
            Row(
                Modifier
                    .fillMaxWidth()
                    .background(if (track.id == playingId) Color(0xFF161616) else Color.Black)
                    .clickable { onPlay(tracks, index) }
                    .padding(horizontal = 20.dp, vertical = 8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Cover(files.cover(track.id))
                Names(track, Modifier.weight(1f).padding(horizontal = 14.dp))
                Text(time(track.durationMs), color = MaterialTheme.colorScheme.onSurfaceVariant, fontSize = 13.sp)
            }
        }
    }
}

@Composable
private fun Names(track: Track, modifier: Modifier) {
    Column(modifier) {
        Text(track.title, fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis)
        Text(
            track.artist,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            fontSize = 13.sp,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
    }
}

@Composable
private fun PlayerBar(player: Player, playing: NowPlaying, files: LibraryFiles) {
    HorizontalDivider()
    var position by remember { mutableLongStateOf(0L) }
    var dragging by remember { mutableStateOf(false) }
    var dragged by remember { mutableFloatStateOf(0f) }
    LaunchedEffect(playing) {
        while (true) {
            position = player.currentPosition
            delay(500)
        }
    }
    val length = player.duration.coerceAtLeast(1L)
    Column(Modifier.background(Color(0xFF0A0A0A)).padding(horizontal = 16.dp, vertical = 8.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Cover(files.cover(playing.id))
            Column(Modifier.weight(1f).padding(horizontal = 12.dp)) {
                Text(playing.title, fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis)
                Text(
                    playing.artist,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    fontSize = 13.sp,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            PlayerButton(R.drawable.ic_previous, "Previous") { player.seekToPrevious() }
            PlayerButton(
                if (playing.isPlaying) R.drawable.ic_pause else R.drawable.ic_play,
                if (playing.isPlaying) "Pause" else "Play",
            ) { if (playing.isPlaying) player.pause() else player.play() }
            PlayerButton(R.drawable.ic_next, "Next") { player.seekToNext() }
        }
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(time(if (dragging) (dragged * length).toLong() else position), fontSize = 12.sp)
            Slider(
                value = if (dragging) dragged else (position.toFloat() / length).coerceIn(0f, 1f),
                onValueChange = { dragging = true; dragged = it },
                onValueChangeFinished = {
                    position = (dragged * length).toLong()
                    player.seekTo(position)
                    dragging = false
                },
                modifier = Modifier.weight(1f).height(32.dp).padding(horizontal = 10.dp),
            )
            Text(time(length), fontSize = 12.sp)
        }
    }
}

@Composable
private fun PlayerButton(icon: Int, label: String, onClick: () -> Unit) {
    IconButton(onClick) { Icon(painterResource(icon), label, Modifier.size(24.dp)) }
}

private val covers = LruCache<String, ImageBitmap>(200)

@Composable
private fun Cover(file: File) {
    val image by produceState(covers[file.path], file.path) {
        if (value == null) {
            value = withContext(Dispatchers.IO) { BitmapFactory.decodeFile(file.path)?.asImageBitmap() }
                ?.also { covers.put(file.path, it) }
        }
    }
    val shape = Modifier.size(48.dp).clip(RoundedCornerShape(6.dp)).background(Color(0xFF1F1F1F))
    image?.let { Image(it, null, shape, contentScale = ContentScale.Crop) } ?: Box(shape)
}

private fun time(ms: Long): String {
    val seconds = ms.coerceAtLeast(0) / 1000
    return "%d:%02d".format(seconds / 60, seconds % 60)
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

private data class NowPlaying(val id: String, val title: String, val artist: String, val isPlaying: Boolean)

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
