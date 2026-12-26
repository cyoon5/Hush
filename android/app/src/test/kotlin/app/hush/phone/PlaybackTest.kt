package app.hush.phone

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import kotlin.math.PI
import kotlin.math.abs
import kotlin.math.pow
import kotlin.math.sin

class PlaybackTest {
    private fun track(title: String, artist: String = "", loudness: Double? = null, peak: Double? = null) =
        Track(title, title, artist, 1000, liked = false, loudness, peak)

    @Test
    fun `search matches every word in the title or artist`() {
        val songs = listOf(track("Café del Mar", "Energy 52"), track("밤편지", "IU"), track("Mars", "Someone")).map { Song(it) }
        fun find(query: String) = songs.search(query).map { it.track.title }
        assertEquals(songs, songs.search("  "))
        assertEquals(listOf("Café del Mar"), find("CAFE energy"))
        assertEquals(listOf("밤편지"), find("밤편"))
        assertEquals(listOf("Café del Mar", "Mars"), find("mar"))
        assertTrue(find("cafe iu").isEmpty())
    }

    @Test
    fun `a shuffled order starts with the chosen song and has every song once`() {
        repeat(50) {
            val order = shuffledFrom(3, 10)
            assertEquals(3, order.first())
            assertEquals((0 until 10).toList(), order.sorted())
        }
        assertEquals(listOf(0), shuffledFrom(0, 1).toList())
    }

    @Test
    fun `levels match desktop Hush`() {
        assertEquals(Level(-5.0, limit = false), Level.of(track("loud", loudness = -9.0, peak = 0.0)))
        assertEquals(Level(4.0, limit = true), Level.of(track("quiet", loudness = -18.0, peak = -2.0)))
        assertEquals(Level(12.0, limit = false), Level.of(track("very quiet", loudness = -40.0, peak = -20.0)))
        assertEquals(Level(), Level.of(track("silent", loudness = -70.0, peak = -70.0)))
        assertEquals(Level(), Level.of(track("not measured")))
    }

    @Test
    fun `volume changes by the right amount`() {
        val frame = shortArrayOf(10_000, -10_000)
        Leveler(Level(-6.0206), 44_100).process(frame)
        assertEquals(listOf<Short>(5_000, -5_000), frame.toList())
        val unchanged = shortArrayOf(Short.MAX_VALUE, Short.MIN_VALUE)
        Leveler(Level(), 44_100).process(unchanged)
        assertEquals(listOf(Short.MAX_VALUE, Short.MIN_VALUE), unchanged.toList())
    }

    @Test
    fun `boosted songs never go above the ceiling, even with sudden sounds`() {
        val leveler = Leveler(Level(12.0, limit = true), 44_100)
        val ceiling = 10.0.pow(-1.0 / 20) * Short.MAX_VALUE + 1
        for (i in 0 until 44_100) {
            // A quiet tone with a full-volume hit every tenth of a second.
            val size = if (i % 4_410 < 40) 32_000 else 3_000
            val sample = (sin(2 * PI * 440 * i / 44_100) * size).toInt().toShort()
            val frame = shortArrayOf(sample, (sample / 2).toShort())
            leveler.process(frame)
            assertTrue("$i: ${frame.toList()}", frame.all { abs(it.toInt()) <= ceiling })
        }
    }

    @Test
    fun `loudness is saved, and older saved lists still open`() {
        val library = Library(listOf(track("a", loudness = -9.5, peak = -0.1), track("b")))
        assertEquals(library, Library.fromJson(library.toJson()))
        assertFalse("loudness" in Library(listOf(track("b"))).toJson())
        val fromPc = library.toJson().replace("-9.5", "null")
        assertNull(Library.fromJson(fromPc).tracks[0].loudness)
    }
}
