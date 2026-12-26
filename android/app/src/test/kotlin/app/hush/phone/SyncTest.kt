package app.hush.phone

import com.sun.net.httpserver.HttpServer
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import java.io.IOException
import java.net.InetSocketAddress

/** Syncs with a small pretend PC. */
class SyncTest {
    @get:Rule
    val folder = TemporaryFolder()

    private val requests = mutableListOf<String>()
    private var library = Library()
    private var missing = emptySet<String>()
    private var cutOff = false
    private val server = HttpServer.create(InetSocketAddress("127.0.0.1", 0), 0).apply {
        createContext("/") { exchange ->
            val path = exchange.requestURI.path
            synchronized(requests) { requests += path }
            val id = path.split("/").getOrNull(3)
            val body = when {
                exchange.requestHeaders.getFirst("X-Hush-Code") != "CODE" -> null to 401
                path == "/v1/library" -> library.toJson() to 200
                id in missing -> null to 404
                else -> "$id ${path.substringAfterLast('/')}" to 200
            }
            val bytes = body.first.orEmpty().toByteArray()
            // Promises more than it sends, like a connection that drops.
            val extra = if (cutOff && path.endsWith("audio")) 10 else 0
            exchange.sendResponseHeaders(body.second, if (bytes.isEmpty()) -1L else bytes.size + extra.toLong())
            if (bytes.isNotEmpty()) exchange.responseBody.write(bytes)
            try {
                exchange.close()
            } catch (_: IOException) {
                // Expected when the reply was cut off.
            }
        }
        start()
    }
    private val files by lazy { LibraryFiles(folder.root) }

    @After
    fun stop() = server.stop(0)

    private fun track(id: String, title: String = id) = Track(id, title, "Artist", 1000, liked = false)

    private fun sync(code: String = "CODE", allow: Boolean = false) =
        Sync(Pc("127.0.0.1:${server.address.port}", code), files).run(files.load(), allow)

    @Test
    fun `only new songs are downloaded`() {
        library = Library(listOf(track("a"), track("b")), listOf(Playlist("p", "Mix", listOf("b", "a", "b"))))
        assertEquals(SyncResult(added = 2, removed = 0, failed = 0), sync())
        assertEquals("a audio", files.audio("a").readText())
        assertEquals("b cover", files.cover("b").readText())
        assertEquals(library, files.load())

        requests.clear()
        library = library.copy(tracks = listOf(track("c"), track("a", "새 제목")))
        assertEquals(SyncResult(added = 1, removed = 1, failed = 0), sync())
        assertEquals(listOf("/v1/library", "/v1/tracks/c/cover", "/v1/tracks/c/audio"), requests)
        assertEquals("새 제목", files.load().tracks[1].title)
        assertFalse(files.audio("b").exists() || files.cover("b").exists())
    }

    @Test
    fun `an interrupted download is not added and is tried again`() {
        library = Library(listOf(track("a")))
        cutOff = true
        assertThrows(IOException::class.java) { sync() }
        assertTrue(files.load().tracks.isEmpty())
        cutOff = false
        assertEquals(1, sync().added)
        assertEquals("a audio", files.audio("a").readText())
    }

    @Test
    fun `a song missing on the PC does not stop the others`() {
        library = Library(listOf(track("a"), track("b")))
        missing = setOf("a")
        assertEquals(SyncResult(added = 1, removed = 0, failed = 1), sync())
        assertEquals(listOf("b"), files.load().tracks.map { it.id })
    }

    @Test
    fun `losing most songs needs confirmation`() {
        library = Library((1..10).map { track("t$it") })
        sync()
        library = Library()
        assertEquals(10, assertThrows(ManyRemovals::class.java) { sync() }.count)
        assertEquals(10, files.load().tracks.size)
        assertEquals(10, sync(allow = true).removed)
        assertTrue(files.load().tracks.isEmpty())
    }

    @Test
    fun `a wrong code or an unsafe ID changes nothing`() {
        library = Library(listOf(track("a")))
        assertThrows(SyncException::class.java) { sync(code = "WRONG") }
        library = Library(listOf(track("../../evil")))
        assertThrows(SyncException::class.java) { sync() }
        assertTrue(files.load().tracks.isEmpty())
    }

    /** Runs only if HUSH_TEST_ADDRESS and HUSH_TEST_CODE point to a running copy of Hush. */
    @Test
    fun `syncs with Hush on the PC`() {
        val address = System.getenv("HUSH_TEST_ADDRESS").orEmpty()
        assumeTrue(address.isNotEmpty())
        val pc = Pc(address, System.getenv("HUSH_TEST_CODE").orEmpty())
        val result = Sync(pc, files).run(Library())
        val synced = files.load()
        println("synced ${synced.tracks.size} songs and ${synced.playlists.map { it.name }}")
        assertEquals(result.added, synced.tracks.size)
        assertTrue(synced.tracks.isNotEmpty())
        assertTrue(synced.tracks.all { files.audio(it.id).length() > 100_000 })
        assertEquals(SyncResult(0, 0, 0), Sync(pc, files).run(synced))
    }
}
