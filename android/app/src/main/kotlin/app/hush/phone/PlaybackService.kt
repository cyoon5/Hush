package app.hush.phone

import android.app.PendingIntent
import android.content.Intent
import android.net.Uri
import androidx.annotation.OptIn
import androidx.media3.common.AudioAttributes
import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.MediaMetadata
import androidx.media3.common.util.UnstableApi
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.session.MediaSession
import androidx.media3.session.MediaSessionService
import com.google.common.util.concurrent.Futures
import com.google.common.util.concurrent.ListenableFuture

/**
 * Plays music, including while the screen is off or another app is open. Android's lock screen,
 * notification and headphone buttons all control this.
 */
class PlaybackService : MediaSessionService() {
    private var session: MediaSession? = null

    @OptIn(UnstableApi::class)
    override fun onCreate() {
        super.onCreate()
        val music = AudioAttributes.Builder()
            .setUsage(C.USAGE_MEDIA)
            .setContentType(C.AUDIO_CONTENT_TYPE_MUSIC)
            .build()
        val player = ExoPlayer.Builder(this)
            // Pauses for calls and other apps.
            .setAudioAttributes(music, true)
            // Pauses when headphones are unplugged.
            .setHandleAudioBecomingNoisy(true)
            // Keeps the processor awake while music plays with the screen off.
            .setWakeMode(C.WAKE_MODE_LOCAL)
            .build()
        val openApp = PendingIntent.getActivity(
            this,
            0,
            Intent(this, MainActivity::class.java),
            PendingIntent.FLAG_IMMUTABLE,
        )
        session = MediaSession.Builder(this, player)
            .setSessionActivity(openApp)
            .setCallback(FindSongs())
            .build()
    }

    /** The screens only send song IDs. This finds their files and details. */
    private inner class FindSongs : MediaSession.Callback {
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
            .setMediaMetadata(details)
            .build()
    }

    override fun onGetSession(controllerInfo: MediaSession.ControllerInfo) = session

    override fun onDestroy() {
        session?.run {
            player.release()
            release()
        }
        session = null
        super.onDestroy()
    }
}
