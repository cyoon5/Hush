package app.hush.phone

import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.util.Log
import androidx.annotation.OptIn
import androidx.media3.common.AudioAttributes
import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.MediaMetadata
import androidx.media3.common.PlaybackException
import androidx.media3.common.Player
import androidx.media3.common.Timeline
import androidx.media3.common.util.UnstableApi
import androidx.media3.exoplayer.DefaultRenderersFactory
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.exoplayer.audio.AudioSink
import androidx.media3.exoplayer.audio.DefaultAudioSink
import androidx.media3.exoplayer.source.ShuffleOrder.DefaultShuffleOrder
import androidx.media3.session.CommandButton
import androidx.media3.session.DefaultMediaNotificationProvider
import androidx.media3.session.MediaSession
import androidx.media3.session.MediaSessionService
import androidx.media3.session.SessionCommand
import androidx.media3.session.SessionError
import androidx.media3.session.SessionResult
import com.google.common.collect.ImmutableList
import com.google.common.util.concurrent.Futures
import com.google.common.util.concurrent.ListenableFuture
import kotlinx.coroutines.MainScope
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch
import kotlin.random.Random

/**
 * Plays music, including while the screen is off or another app is open. Android's lock screen,
 * notification and headphone buttons all control this.
 */
@OptIn(UnstableApi::class)
class PlaybackService : MediaSessionService() {
    private var session: MediaSession? = null
    private val scope = MainScope()
    /** Whether songs are being removed from the queue, which must not shuffle it again. */
    private var trimming = false
    private val settings by lazy { getSharedPreferences("playback", MODE_PRIVATE) }

    override fun onCreate() {
        super.onCreate()
        val music = AudioAttributes.Builder()
            .setUsage(C.USAGE_MEDIA)
            .setContentType(C.AUDIO_CONTENT_TYPE_MUSIC)
            .build()
        val player = ExoPlayer.Builder(this, BalancedRenderers(this))
            // Pauses for calls and other apps.
            .setAudioAttributes(music, true)
            // Pauses when headphones are unplugged.
            .setHandleAudioBecomingNoisy(true)
            // Keeps the processor awake while music plays with the screen off.
            .setWakeMode(C.WAKE_MODE_LOCAL)
            .build()
        restoreModes(player)
        player.addListener(QueueRules(player))
        scope.launch { (application as HushApp).library.collect {
            removeDeleted(player, it)
            showLike(player)
        } }
        setMediaNotificationProvider(HeartFirst(this))
        val openApp = PendingIntent.getActivity(
            this,
            0,
            Intent(this, MainActivity::class.java),
            PendingIntent.FLAG_IMMUTABLE,
        )
        session = MediaSession.Builder(this, player)
            .setSessionActivity(openApp)
            .setCallback(Requests())
            .build()
    }

    private fun restoreModes(player: Player) {
        player.shuffleModeEnabled = settings.getBoolean("shuffle", false)
        player.repeatMode = settings.getInt("repeat", Player.REPEAT_MODE_OFF)
    }

    /** Takes songs that were deleted by a sync out of the queue. The current one can finish. */
    private fun removeDeleted(player: Player, library: Library) {
        val ids = library.tracks.map { it.id }.toSet()
        trimming = true
        for (i in player.mediaItemCount - 1 downTo 0) {
            if (i != player.currentMediaItemIndex && player.getMediaItemAt(i).mediaId !in ids) {
                player.removeMediaItem(i)
            }
        }
        trimming = false
    }

    /** Makes shuffle and repeat work like desktop Hush, and remembers them. */
    private inner class QueueRules(private val player: ExoPlayer) : Player.Listener {
        private var lastSong: String? = null
        private var failures = 0

        /** Skips a song that can't be played, such as a damaged one, instead of stopping the music. */
        override fun onPlayerError(error: PlaybackException) {
            Log.w("HushPlayback", "couldn't play ${player.currentMediaItem?.mediaId}: ${error.errorCodeName}")
            // Stops if no song in the queue works.
            if (++failures >= player.mediaItemCount || !player.hasNextMediaItem()) return
            player.seekToNextMediaItem()
            player.prepare()
        }

        override fun onPlaybackStateChanged(playbackState: Int) {
            if (playbackState == Player.STATE_READY) failures = 0
        }

        override fun onTimelineChanged(timeline: Timeline, reason: Int) {
            if (reason == Player.TIMELINE_CHANGE_REASON_PLAYLIST_CHANGED && !trimming) startShuffleHere()
        }

        override fun onShuffleModeEnabledChanged(shuffleModeEnabled: Boolean) {
            settings.edit().putBoolean("shuffle", shuffleModeEnabled).apply()
            startShuffleHere()
        }

        override fun onRepeatModeChanged(repeatMode: Int) {
            settings.edit().putInt("repeat", repeatMode).apply()
        }

        /** Changes "repeat one" to "repeat all" when you choose another song. */
        override fun onMediaItemTransition(mediaItem: MediaItem?, reason: Int) {
            val song = mediaItem?.mediaId ?: return
            val another = lastSong != null && lastSong != song
            lastSong = song
            showLike(player)
            if (another && player.repeatMode == Player.REPEAT_MODE_ONE) {
                player.repeatMode = Player.REPEAT_MODE_ALL
            }
        }

        /**
         * Puts the current song first in the shuffled order. Otherwise it could land near the end,
         * and playback would stop before the rest of the songs had played.
         */
        private fun startShuffleHere() {
            val current = player.currentMediaItemIndex
            val count = player.mediaItemCount
            if (!player.shuffleModeEnabled || current !in 0 until count) return
            // Changing the order calls this again, so stop once it's right.
            if (player.currentTimeline.getFirstWindowIndex(true) == current) return
            val order = shuffledFrom(current, count)
            player.setShuffleOrder(DefaultShuffleOrder(order, Random.nextLong()))
        }
    }

    private fun isLiked(id: String) = (application as HushApp).library.value.tracks.any { it.id == id && it.liked }

    /** Shows a heart for the current song on the lock screen and in the notification. */
    private fun showLike(player: Player) {
        val liked = isLiked(player.currentMediaItem?.mediaId ?: return)
        val icon = if (liked) CommandButton.ICON_HEART_FILLED else CommandButton.ICON_HEART_UNFILLED
        val heart = CommandButton.Builder(icon)
            .setDisplayName(if (liked) "Unlike" else "Like")
            .setSessionCommand(LIKE)
            .build()
        session?.setMediaButtonPreferences(listOf(heart))
    }

    private inner class Requests : MediaSession.Callback {
        /** Allows the heart, as well as everything that's normally allowed. */
        override fun onConnect(
            session: MediaSession,
            controller: MediaSession.ControllerInfo,
        ): MediaSession.ConnectionResult {
            val commands = MediaSession.ConnectionResult.DEFAULT_SESSION_COMMANDS.buildUpon().add(LIKE).build()
            return MediaSession.ConnectionResult.AcceptedResultBuilder(session, controller)
                .setAvailableSessionCommands(commands)
                .build()
        }

        override fun onCustomCommand(
            session: MediaSession,
            controller: MediaSession.ControllerInfo,
            customCommand: SessionCommand,
            args: Bundle,
        ): ListenableFuture<SessionResult> {
            val song = session.player.currentMediaItem?.mediaId
            if (customCommand != LIKE || song == null) {
                return Futures.immediateFuture(SessionResult(SessionError.ERROR_NOT_SUPPORTED))
            }
            (application as HushApp).setLiked(song, !isLiked(song))
            return Futures.immediateFuture(SessionResult(SessionResult.RESULT_SUCCESS))
        }

        /** The screens only send song IDs. This finds their files and details. */
        override fun onAddMediaItems(
            mediaSession: MediaSession,
            controller: MediaSession.ControllerInfo,
            mediaItems: List<MediaItem>,
        ): ListenableFuture<List<MediaItem>> {
            val app = application as HushApp
            val tracks = app.library.value.tracks.associateBy { it.id }
            return Futures.immediateFuture(
                mediaItems.mapNotNull { item -> tracks[item.mediaId]?.let { playable(app.files, it) } },
            )
        }
    }

    private fun playable(files: LibraryFiles, track: Track): MediaItem {
        val cover = files.cover(track.id)
        val details = MediaMetadata.Builder()
            .setTitle(track.title)
            .setArtist(track.artist)
            .setArtworkUri(if (cover.isFile) Uri.fromFile(cover) else null)
            .build()
        return MediaItem.Builder()
            .setMediaId(track.id)
            .setUri(Uri.fromFile(files.audio(track.id)))
            // Read by VolumeBalancer.
            .setTag(Level.of(track))
            .setMediaMetadata(details)
            .build()
    }

    override fun onGetSession(controllerInfo: MediaSession.ControllerInfo) = session

    /** Stops the music when the app is swiped away. Leaving it open in the background doesn't. */
    override fun onTaskRemoved(rootIntent: Intent?) = pauseAllPlayersAndStopSelf()

    override fun onDestroy() {
        scope.cancel()
        session?.run {
            player.release()
            release()
        }
        session = null
        super.onDestroy()
    }

    private companion object {
        val LIKE = SessionCommand("app.hush.phone.LIKE", Bundle.EMPTY)
    }
}

/** Puts the heart to the left of the other buttons on the lock screen and in the notification. */
@OptIn(UnstableApi::class)
private class HeartFirst(context: Context) : DefaultMediaNotificationProvider(context) {
    override fun getMediaButtons(
        session: MediaSession,
        playerCommands: Player.Commands,
        mediaButtonPreferences: ImmutableList<CommandButton>,
        showPauseButton: Boolean,
    ): ImmutableList<CommandButton> {
        val usual = super.getMediaButtons(session, playerCommands, mediaButtonPreferences, showPauseButton)
        // The heart is the only button that isn't one of the player's own.
        val (hearts, others) = usual.partition { it.sessionCommand != null }
        return ImmutableList.copyOf(hearts + others)
    }
}

/** Every position once, in a random order that starts with [first]. */
fun shuffledFrom(first: Int, count: Int): IntArray =
    intArrayOf(first) + (0 until count).filter { it != first }.shuffled()

/** Plays audio as usual, but through [VolumeBalancer]. */
@OptIn(UnstableApi::class)
private class BalancedRenderers(context: Context) : DefaultRenderersFactory(context) {
    override fun buildAudioSink(
        context: Context,
        enableFloatOutput: Boolean,
        enableAudioOutputPlaybackParams: Boolean,
    ): AudioSink = DefaultAudioSink.Builder(context)
        .setAudioProcessors(arrayOf(VolumeBalancer()))
        .build()
}
