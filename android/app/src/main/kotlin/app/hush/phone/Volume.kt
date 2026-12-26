package app.hush.phone

import android.util.Log
import androidx.annotation.OptIn
import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.Timeline
import androidx.media3.common.audio.AudioProcessor
import androidx.media3.common.audio.BaseAudioProcessor
import androidx.media3.common.util.UnstableApi
import java.nio.ByteBuffer
import kotlin.math.abs
import kotlin.math.exp
import kotlin.math.min
import kotlin.math.pow
import kotlin.math.roundToInt

private fun ratio(db: Double) = 10.0.pow(db / 20).toFloat()

/**
 * How much to change a song's volume so that all songs sound about as loud as each other. The
 * numbers match src-tauri/src/audio/output.rs.
 */
data class Level(val gainDb: Double = 0.0, val limit: Boolean = false) {
    companion object {
        /** In LUFS. */
        const val TARGET_LOUDNESS = -14.0
        const val MAX_BOOST_DB = 12.0
        const val MAX_PEAK_DB = -1.0
        const val SILENT_BELOW = -60.0

        /** Songs the PC hasn't measured yet play unchanged. */
        fun of(track: Track): Level {
            val loudness = track.loudness
            val peak = track.peak
            if (loudness == null || peak == null || loudness <= SILENT_BELOW) return Level()
            val gain = min(TARGET_LOUDNESS - loudness, MAX_BOOST_DB)
            return Level(gain, limit = gain > 0 && peak + gain > MAX_PEAK_DB)
        }
    }
}

/** Applies a [Level], and turns down loud moments that would otherwise distort. */
class Leveler(private val level: Level, sampleRate: Int) {
    private val gain = ratio(level.gainDb)
    private val ceiling = ratio(Level.MAX_PEAK_DB) * Short.MAX_VALUE
    /** Lets the volume come back over about a tenth of a second, so it doesn't pump. */
    private val release = exp(-1.0 / (0.1 * sampleRate)).toFloat()
    private var loudest = 0f

    /** Changes one sample per channel. They share a volume, so the sound stays centered. */
    fun process(frame: ShortArray) {
        var turnDown = 1f
        if (level.limit) {
            // Reacts at once. Even a short delay would let sudden sounds, like drums, distort.
            loudest *= release
            for (sample in frame) loudest = maxOf(loudest, abs(sample * gain))
            if (loudest > ceiling) turnDown = ceiling / loudest
        }
        for (i in frame.indices) {
            val sample = (frame[i] * gain * turnDown).roundToInt()
            frame[i] = sample.coerceIn(Short.MIN_VALUE.toInt(), Short.MAX_VALUE.toInt()).toShort()
        }
    }
}

/** Balances the volume while songs play. Each song's [Level] is its media item's tag. */
@OptIn(UnstableApi::class)
class VolumeBalancer : BaseAudioProcessor() {
    private var leveler = Leveler(Level(), 44_100)
    private var frame = ShortArray(2)

    override fun onConfigure(inputAudioFormat: AudioProcessor.AudioFormat): AudioProcessor.AudioFormat =
        // Android decodes MP3s to 16-bit sound. Anything else plays unchanged.
        if (inputAudioFormat.encoding == C.ENCODING_PCM_16BIT) inputAudioFormat
        else AudioProcessor.AudioFormat.NOT_SET

    /** Called before each song's first sound, after the last of the previous song, and after seeking. */
    override fun onFlush(streamMetadata: AudioProcessor.StreamMetadata) {
        if (!isActive) return
        val item = item(streamMetadata)
        val level = item?.localConfiguration?.tag as? Level ?: Level()
        Log.d("HushVolume", "${item?.mediaId}: $level")
        leveler = Leveler(level, inputAudioFormat.sampleRate)
        frame = ShortArray(inputAudioFormat.channelCount)
    }

    private fun item(stream: AudioProcessor.StreamMetadata): MediaItem? {
        val period = stream.periodUid ?: return null
        val index = stream.timeline.getIndexOfPeriod(period)
        if (index == C.INDEX_UNSET) return null
        val window = stream.timeline.getPeriod(index, Timeline.Period()).windowIndex
        return stream.timeline.getWindow(window, Timeline.Window()).mediaItem
    }

    override fun queueInput(inputBuffer: ByteBuffer) {
        val output = replaceOutputBuffer(inputBuffer.remaining())
        while (inputBuffer.remaining() >= frame.size * 2) {
            for (i in frame.indices) frame[i] = inputBuffer.short
            leveler.process(frame)
            for (sample in frame) output.putShort(sample)
        }
        output.flip()
    }
}
