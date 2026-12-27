package app.hush.phone

import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.media.MediaMetadataRetriever
import android.util.LruCache
import androidx.activity.compose.BackHandler
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.Orientation
import androidx.compose.foundation.gestures.draggable
import androidx.compose.foundation.gestures.rememberDraggableState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.systemBarsPadding
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Slider
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.media3.common.Player
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.io.File
import kotlin.math.roundToInt

private val Bright = Color(0xFFEDEDED)
private val Muted = Color(0xFFA1A1A1)

data class NowPlaying(
    val id: String,
    val title: String,
    val artist: String,
    val isPlaying: Boolean,
    val shuffle: Boolean,
    val repeat: Int,
)

/** The small bar under the lists. Tapping it opens [PlayerScreen]. */
@Composable
fun MiniPlayer(
    player: Player,
    playing: NowPlaying,
    files: LibraryFiles,
    liked: Boolean,
    swipe: SongSwipe,
    onLike: () -> Unit,
    onOpen: () -> Unit,
) {
    val position = rememberPosition(player, playing)
    Column(
        Modifier
            .background(Color(0xFF111111))
            .clickable(onClickLabel = "Open player", onClick = onOpen),
    ) {
        Row(
            Modifier.padding(start = 12.dp, top = 6.dp, end = 4.dp, bottom = 6.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Box(Modifier.weight(1f).clipToBounds().onSizeChanged { swipe.width = it.width }) {
                Row(
                    Modifier.offset { IntOffset(swipe.shift.roundToInt(), 0) },
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Cover(files.cover(playing.id), Modifier.size(42.dp))
                    Names(playing.title, playing.artist, Modifier.weight(1f).padding(horizontal = 12.dp))
                }
            }
            LikeButton(liked, onLike)
            PlayPauseButton(player, playing)
        }
        val played = position.toFloat() / player.duration.coerceAtLeast(1L)
        Box(Modifier.fillMaxWidth().height(2.dp).background(Color(0xFF2A2A2A))) {
            Box(Modifier.fillMaxWidth(played.coerceIn(0f, 1f)).fillMaxHeight().background(Bright))
        }
    }
}

/** The large player. Swiping down, the arrow and the Back button all close it. */
@Composable
fun PlayerScreen(
    open: Boolean,
    player: Player,
    playing: NowPlaying,
    /** The name of the list the song was chosen from. */
    source: String,
    files: LibraryFiles,
    liked: Boolean,
    onLike: () -> Unit,
    onClose: () -> Unit,
) {
    // How far down the screen is: 0 is fully open and 1 is out of sight.
    val down = remember { Animatable(1f) }
    val scope = rememberCoroutineScope()
    LaunchedEffect(open) { down.animateTo(if (open) 0f else 1f, tween(260)) }
    if (!open && down.value == 1f) return
    BackHandler(enabled = open, onBack = onClose)

    BoxWithConstraints(Modifier.fillMaxSize()) {
        val height = constraints.maxHeight.toFloat()
        val drag = rememberDraggableState { change ->
            scope.launch { down.snapTo((down.value + change / height).coerceIn(0f, 1f)) }
        }
        val art = rememberLargeCover(files, playing.id)
        Column(
            Modifier
                .offset { IntOffset(0, (down.value * height).roundToInt()) }
                .fillMaxSize()
                .background(Color.Black)
                .background(Brush.verticalGradient(listOf(art?.color ?: Color(0xFF1A1A1A), Color.Black)))
                // Also stops touches from reaching the list behind.
                .draggable(
                    drag,
                    Orientation.Vertical,
                    onDragStopped = { speed ->
                        if (down.value > 0.2f || speed > height) onClose() else down.animateTo(0f, tween(180))
                    },
                )
                .clickable(interactionSource = null, indication = null) {}
                .systemBarsPadding()
                .padding(horizontal = 24.dp),
        ) {
            Row(Modifier.fillMaxWidth().padding(vertical = 8.dp), verticalAlignment = Alignment.CenterVertically) {
                PlayerButton(R.drawable.ic_down, "Close player", onClick = onClose)
                Text(
                    source,
                    Modifier.weight(1f),
                    textAlign = TextAlign.Center,
                    fontSize = 14.sp,
                    fontWeight = FontWeight.SemiBold,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                // Keeps the name centered.
                Spacer(Modifier.size(48.dp))
            }
            // Leaves spare space at the bottom, and shrinks the cover if the screen is short.
            Box(
                Modifier.weight(1f, fill = false).fillMaxWidth().padding(top = 48.dp),
                contentAlignment = Alignment.Center,
            ) {
                val shape = Modifier.fillMaxWidth(0.86f).aspectRatio(1f).clip(RoundedCornerShape(10.dp)).background(Color(0xFF1F1F1F))
                if (art != null) {
                    Image(art.bitmap.asImageBitmap(), null, shape, contentScale = ContentScale.Crop)
                } else {
                    Box(shape)
                }
            }
            Row(Modifier.padding(top = 28.dp), verticalAlignment = Alignment.CenterVertically) {
                Names(playing.title, playing.artist, Modifier.weight(1f), titleSize = 22, artistSize = 16)
                LikeButton(liked, onLike)
            }
            SeekBar(player, playing)
            Controls(player, playing)
        }
    }
}

@Composable
private fun Controls(player: Player, playing: NowPlaying) {
    Row(
        Modifier.fillMaxWidth().padding(top = 8.dp, bottom = 24.dp),
        horizontalArrangement = Arrangement.SpaceBetween,
        verticalAlignment = Alignment.CenterVertically,
    ) {
        PlayerButton(
            R.drawable.ic_shuffle,
            if (playing.shuffle) "Turn shuffle off" else "Turn shuffle on",
            active = playing.shuffle,
        ) { player.shuffleModeEnabled = !playing.shuffle }
        PlayerButton(R.drawable.ic_previous, "Previous", size = 32) { player.seekToPrevious() }
        IconButton(
            { if (playing.isPlaying) player.pause() else player.resume() },
            Modifier.size(68.dp).clip(CircleShape).background(Bright),
        ) {
            Icon(
                painterResource(if (playing.isPlaying) R.drawable.ic_pause else R.drawable.ic_play),
                if (playing.isPlaying) "Pause" else "Play",
                Modifier.size(32.dp),
                tint = Color.Black,
            )
        }
        PlayerButton(R.drawable.ic_next, "Next", size = 32) {
            // Skipping means you want to move on, so the rest of the queue repeats instead.
            if (playing.repeat == Player.REPEAT_MODE_ONE) player.repeatMode = Player.REPEAT_MODE_ALL
            player.seekToNext()
        }
        val (label, next) = when (playing.repeat) {
            Player.REPEAT_MODE_OFF -> "Repeat all" to Player.REPEAT_MODE_ALL
            Player.REPEAT_MODE_ALL -> "Repeat this song" to Player.REPEAT_MODE_ONE
            else -> "Turn repeat off" to Player.REPEAT_MODE_OFF
        }
        PlayerButton(
            if (playing.repeat == Player.REPEAT_MODE_ONE) R.drawable.ic_repeat_one else R.drawable.ic_repeat,
            label,
            active = playing.repeat != Player.REPEAT_MODE_OFF,
        ) { player.repeatMode = next }
    }
}

/** A thin line with a small dot. The area that can be touched is taller than it looks. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun SeekBar(player: Player, playing: NowPlaying) {
    var dragging by remember(playing.id) { mutableStateOf(false) }
    var dragged by remember { mutableFloatStateOf(0f) }
    // Shows the new place at once, instead of jumping back until the player gets there.
    var sought by remember(playing.id) { mutableStateOf<Long?>(null) }
    val current = rememberPosition(player, playing)
    LaunchedEffect(sought) {
        delay(700)
        sought = null
    }
    val length = player.duration.coerceAtLeast(1L)
    val position = if (dragging) (dragged * length).toLong() else sought ?: current
    Slider(
        value = (position.toFloat() / length).coerceIn(0f, 1f),
        onValueChange = { dragging = true; dragged = it },
        onValueChangeFinished = {
            val target = (dragged * length).toLong()
            sought = target
            player.seekTo(target)
            dragging = false
        },
        modifier = Modifier.fillMaxWidth().height(36.dp),
        // The dot is drawn with the line, so that they always line up.
        thumb = { Spacer(Modifier.size(12.dp)) },
        track = { state ->
            Canvas(Modifier.fillMaxWidth().height(12.dp)) {
                val dot = Offset(size.width * state.value.coerceIn(0f, 1f), center.y)
                val thickness = 3.dp.toPx()
                drawLine(Color(0x40FFFFFF), Offset(0f, center.y), Offset(size.width, center.y), thickness, StrokeCap.Round)
                drawLine(Bright, Offset(0f, center.y), dot, thickness, StrokeCap.Round)
                drawCircle(Bright, (if (dragging) 6.dp else 4.5.dp).toPx(), dot)
            }
        },
    )
    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
        Text(time(position), color = Muted, fontSize = 12.sp)
        Text(time(if (length > 1) length else 0), color = Muted, fontSize = 12.sp)
    }
}

@Composable
private fun PlayPauseButton(player: Player, playing: NowPlaying) = PlayerButton(
    if (playing.isPlaying) R.drawable.ic_pause else R.drawable.ic_play,
    if (playing.isPlaying) "Pause" else "Play",
) { if (playing.isPlaying) player.pause() else player.resume() }

/** Plays, including after an error or the end of the queue. */
private fun Player.resume() {
    if (playbackState == Player.STATE_IDLE) prepare()
    if (playbackState == Player.STATE_ENDED) seekToDefaultPosition()
    play()
}

@Composable
private fun LikeButton(liked: Boolean, onLike: () -> Unit) = PlayerButton(
    if (liked) R.drawable.ic_heart_filled else R.drawable.ic_heart,
    if (liked) "Unlike" else "Like",
    onClick = onLike,
)

@Composable
fun PlayerButton(icon: Int, label: String, active: Boolean = true, size: Int = 24, onClick: () -> Unit) {
    IconButton(onClick) {
        Icon(painterResource(icon), label, Modifier.size(size.dp), tint = if (active) Bright else Color(0xFF7A7A7A))
    }
}

@Composable
fun Names(title: String, artist: String, modifier: Modifier, titleSize: Int = 15, artistSize: Int = 13) {
    Column(modifier) {
        Text(
            title,
            fontSize = titleSize.sp,
            fontWeight = FontWeight.SemiBold,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
        Text(
            artist,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            fontSize = artistSize.sp,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
    }
}

/** Where the song is, in milliseconds. Updates twice a second. */
@Composable
private fun rememberPosition(player: Player, playing: NowPlaying): Long {
    var position by remember(playing.id) { mutableLongStateOf(player.currentPosition) }
    LaunchedEffect(player, playing) {
        while (true) {
            position = player.currentPosition
            delay(500)
        }
    }
    return position
}

private val covers = LruCache<String, Bitmap>(200)

@Composable
fun Cover(file: File, modifier: Modifier) {
    val image by produceState(covers[file.path], file.path) {
        // When the song changes, this starts with the previous song's cover, so always replace it.
        value = covers[file.path]
            ?: withContext(Dispatchers.IO) { BitmapFactory.decodeFile(file.path) }
                ?.also { covers.put(file.path, it) }
    }
    val shape = modifier.clip(RoundedCornerShape(6.dp)).background(Color(0xFF1F1F1F))
    image?.let { Image(it.asImageBitmap(), null, shape, contentScale = ContentScale.Crop) } ?: Box(shape)
}

/** A cover, and a dark version of its main color for the background. */
private class LargeCover(val bitmap: Bitmap) {
    val color = run {
        // Shrinking straight to one pixel would only use the middle of the picture.
        val small = Bitmap.createScaledBitmap(bitmap, 16, 16, true)
        val pixels = IntArray(256).also { small.getPixels(it, 0, 16, 0, 0, 16, 16) }.map { Color(it) }
        fun average(part: (Color) -> Float) = pixels.map(part).average().toFloat() * 0.45f
        Color(average { it.red }, average { it.green }, average { it.blue })
    }
}

private val largeCovers = LruCache<String, LargeCover>(6)

/** The full-size cover inside the MP3. The separate cover files are only big enough for lists. */
@Composable
private fun rememberLargeCover(files: LibraryFiles, id: String): LargeCover? {
    val cover by produceState(largeCovers[id], id) {
        value = largeCovers[id]
            ?: withContext(Dispatchers.IO) { readLargeCover(files, id) }?.also { largeCovers.put(id, it) }
    }
    return cover
}

private fun readLargeCover(files: LibraryFiles, id: String): LargeCover? {
    val embedded = runCatching {
        val reader = MediaMetadataRetriever()
        try {
            reader.setDataSource(files.audio(id).path)
            reader.embeddedPicture?.let { decodeSmaller(it) }
        } finally {
            reader.release()
        }
    }.getOrNull()
    val bitmap = embedded ?: BitmapFactory.decodeFile(files.cover(id).path) ?: return null
    return LargeCover(bitmap)
}

/** Shrinks very large pictures while reading them, because they could use up the phone's memory. */
private fun decodeSmaller(bytes: ByteArray): Bitmap? {
    val size = BitmapFactory.Options().apply { inJustDecodeBounds = true }
    BitmapFactory.decodeByteArray(bytes, 0, bytes.size, size)
    var shrink = 1
    while (maxOf(size.outWidth, size.outHeight) / shrink > 2000) shrink *= 2
    return BitmapFactory.decodeByteArray(bytes, 0, bytes.size, BitmapFactory.Options().apply { inSampleSize = shrink })
}

fun time(ms: Long): String {
    val seconds = ms.coerceAtLeast(0) / 1000
    return "%d:%02d".format(seconds / 60, seconds % 60)
}
