package app.hush.phone

import androidx.compose.animation.core.animate
import androidx.compose.animation.core.tween
import androidx.compose.foundation.gestures.DraggableState
import androidx.compose.foundation.gestures.Orientation
import androidx.compose.foundation.gestures.draggable
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.dp
import androidx.media3.common.Player
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch
import kotlin.math.abs

/** Plays the next song after a swipe to the left, or the previous one after a swipe to the right. */
class SongSwipe(private val scope: CoroutineScope, private val dp: Float) {
    /** How far the song in the bottom bar is moved sideways, in pixels. */
    var shift by mutableFloatStateOf(0f)
        private set
    /** The width that the song slides across. */
    var width = 0
    private var settling: Job? = null

    private val drag = DraggableState { change ->
        settling?.cancel()
        shift += change
    }

    fun on(player: Player?, enabled: Boolean) = Modifier.draggable(
        drag,
        Orientation.Horizontal,
        enabled = enabled && player != null,
        onDragStopped = { speed -> if (player != null) release(player, speed) },
    )

    private fun release(player: Player, speed: Float) {
        val next = shift < 0
        // A quick flick counts even if it's short, unless it goes back the other way.
        val flicked = abs(speed) > 300 * dp && (speed < 0) == next && abs(shift) > 8 * dp
        if (flicked || abs(shift) > 56 * dp) {
            // Changes the song before the animation, so that nothing can interrupt it.
            if (next && player.hasNextMediaItem()) {
                player.seekToNextMediaItem()
                shift = width.toFloat()
            } else if (!next && player.hasPreviousMediaItem()) {
                player.seekToPreviousMediaItem()
                shift = -width.toFloat()
            }
        }
        settling = scope.launch { animate(shift, 0f, animationSpec = tween(200)) { value, _ -> shift = value } }
    }
}

@Composable
fun rememberSongSwipe(): SongSwipe {
    val scope = rememberCoroutineScope()
    val dp = with(LocalDensity.current) { 1.dp.toPx() }
    return remember(scope, dp) { SongSwipe(scope, dp) }
}
