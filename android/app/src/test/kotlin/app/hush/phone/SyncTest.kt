package app.hush.phone

import app.hush.phone.PlaylistChange.Action
import com.sun.net.httpserver.HttpsConfigurator
import com.sun.net.httpserver.HttpsServer
import org.json.JSONObject
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import java.io.File
import java.io.IOException
import java.net.InetSocketAddress
import java.security.KeyStore
import java.security.MessageDigest
import javax.net.ssl.KeyManagerFactory
import javax.net.ssl.SSLContext

/** A certificate made for one test run. */
private object TestCertificate {
    private val store: KeyStore = run {
        val file = File.createTempFile("hush", ".p12").apply { delete() }
        val keytool = File(System.getProperty("java.home"), "bin/keytool").path
        val made = ProcessBuilder(
            keytool, "-genkeypair", "-alias", "hush", "-keyalg", "EC", "-dname", "CN=test",
            "-storetype", "PKCS12", "-storepass", "for-tests", "-keystore", file.path,
        ).redirectErrorStream(true).start()
        val output = made.inputStream.bufferedReader().readText()
        check(made.waitFor() == 0) { output }
        try {
            KeyStore.getInstance(file, "for-tests".toCharArray())
        } finally {
            file.delete()
        }
    }
    val fingerprint = MessageDigest.getInstance("SHA-256").digest(store.getCertificate("hush").encoded)
        .joinToString("") { "%02x".format(it) }
    val server: SSLContext = SSLContext.getInstance("TLS").apply {
        val keys = KeyManagerFactory.getInstance(KeyManagerFactory.getDefaultAlgorithm())
        keys.init(store, "for-tests".toCharArray())
        init(keys.keyManagers, null, null)
    }
}

/** Syncs with a small pretend PC. */
class SyncTest {
    @get:Rule
    val folder = TemporaryFolder()

    private val requests = mutableListOf<String>()
    private var library = Library()
    private var missing = emptySet<String>()
    private var cutOff = emptySet<String>()
    private var audio = "audio"
    private var olderPc = false
    private val likes = PendingLikes(null) {}
    private val playlists = PendingPlaylists(null) {}
    private val server = HttpsServer.create(InetSocketAddress("127.0.0.1", 0), 0).apply {
        httpsConfigurator = HttpsConfigurator(TestCertificate.server)
        createContext("/") { exchange ->
            val path = exchange.requestURI.path
            synchronized(requests) { requests += path }
            val id = path.split("/").getOrNull(3)
            val body = when {
                exchange.requestHeaders.getFirst("X-Hush-Code") != "CODE" -> null to 401
                path == "/v1/library" -> library.toJson() to 200
                id in missing -> null to 404
                "/playlists/" in path && olderPc -> null to 405
                "/playlists/" in path -> {
                    val change = PlaylistChange.fromJson(JSONObject(exchange.requestBody.reader().readText()))
                    assertEquals("/v1/playlists/${change.playlistId}/${change.action}", path)
                    val known = change.action == Action.create || library.playlists.any { it.id == change.playlistId }
                    library = library.copy(playlists = change.applyTo(library.playlists))
                    if (known) "" to 200 else null to 404
                }
                exchange.requestMethod == "POST" -> {
                    val liked = path.endsWith("/like")
                    library = library.copy(tracks = library.tracks.map { if (it.id == id) it.copy(liked = liked) else it })
                    "" to 200
                }
                path.endsWith("cover") -> "$id cover" to 200
                else -> "$id $audio" to 200
            }
            val bytes = body.first.orEmpty().toByteArray()
            // Promises more than it sends, like a connection that drops.
            val extra = if (id in cutOff && path.endsWith("audio")) 10 else 0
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

    private fun pc(code: String = "CODE", fingerprint: String = TestCertificate.fingerprint) =
        Pc("127.0.0.1:${server.address.port}", code, fingerprint)

    private fun sync(pc: Pc = pc(), removals: Removals = Removals(), onLibrary: (Library) -> Unit = {}) =
        Sync(pc, files, likes, playlists).run(files.load(), removals, onLibrary = onLibrary)

    private fun ids() = files.load().tracks.map { it.id }

    @Test
    fun `only new songs are downloaded`() {
        library = Library(listOf(track("a"), track("b")), listOf(Playlist("p", "Mix", listOf(Entry("1", "b"), Entry("2", "a"), Entry("3", "b")))))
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
    fun `an interrupted download is tried again, and doesn't stop the others`() {
        library = Library(listOf(track("a"), track("b"), track("c")))
        cutOff = setOf("b")
        assertEquals(SyncResult(added = 2, failed = 1), sync())
        assertEquals(listOf("a", "c"), ids())
        cutOff = emptySet()
        assertEquals(SyncResult(added = 1), sync())
        assertEquals("b audio", files.audio("b").readText())
    }

    @Test
    fun `a sync stops if the PC keeps failing, but keeps what it got`() {
        library = Library((1..9).map { track("t$it") })
        cutOff = (4..9).map { "t$it" }.toSet()
        assertThrows(IOException::class.java) { sync() }
        assertEquals(listOf("t1", "t2", "t3"), ids())
        assertFalse(requests.any { "t7" in it })
    }

    @Test
    fun `deleted songs are removed even if the downloads then fail`() {
        library = Library(listOf(track("a"), track("b")))
        sync()
        library = Library(listOf(track("b")) + (1..4).map { track("t$it") })
        cutOff = (1..4).map { "t$it" }.toSet()
        assertThrows(IOException::class.java) { sync() }
        assertFalse(files.audio("a").exists())
        assertEquals(listOf("b"), ids())
    }

    @Test
    fun `replaced audio is downloaded again, but edited titles are not`() {
        val before = track("a").copy(loudness = -9.0, peak = -1.0)
        library = Library(listOf(before))
        sync()
        audio = "new audio"
        library = Library(listOf(before.copy(title = "New title")))
        assertEquals(SyncResult(), sync())
        assertEquals("a audio", files.audio("a").readText())

        // If the download fails, the next sync still notices.
        library = Library(listOf(before.copy(loudness = -12.5)))
        cutOff = setOf("a")
        assertEquals(SyncResult(failed = 1), sync())
        assertEquals(-9.0, files.load().tracks.single().loudness)
        assertEquals("a audio", files.audio("a").readText())
        cutOff = emptySet()
        assertEquals(SyncResult(updated = 1), sync())
        assertEquals("a new audio", files.audio("a").readText())
        assertEquals(-12.5, files.load().tracks.single().loudness)
        assertEquals(SyncResult(), sync())
    }

    @Test
    fun `a large sync doesn't save after every song`() {
        library = Library((1..60).map { track("t$it") })
        var saves = 0
        assertEquals(60, sync { saves++ }.added)
        assertEquals(60, ids().size)
        assertTrue("$saves", saves < 20)
    }

    @Test
    fun `a song missing on the PC does not stop the others`() {
        library = Library(listOf(track("a"), track("b")))
        missing = setOf("a")
        assertEquals(SyncResult(added = 1, removed = 0, failed = 1), sync())
        assertEquals(listOf("b"), files.load().tracks.map { it.id })
    }

    @Test
    fun `losing most songs asks first, and keeping them still allows new songs`() {
        library = Library((1..10).map { track("t$it") })
        sync()
        val old = ids().toSet()
        library = Library(listOf(track("new")))
        assertEquals(SyncResult(added = 1, toConfirm = old), sync())
        assertEquals(old + "new", ids().toSet())

        // After choosing Keep, it doesn't ask again unless Sync is tapped.
        library = Library(listOf(track("new"), track("newer")))
        assertEquals(SyncResult(added = 1), sync(removals = Removals(keep = old)))
        assertEquals(old, sync(removals = Removals(keep = old, askAgain = true)).toConfirm)
        assertEquals(12, ids().size)

        assertEquals(SyncResult(removed = 10), sync(removals = Removals(keep = old, allowAll = true)))
        assertEquals(listOf("new", "newer"), ids())
        assertFalse(files.audio("t1").exists())
    }

    @Test
    fun `playlists made on the phone reach the PC`() {
        library = Library(listOf(track("a"), track("b")))
        sync()
        val changes = listOf(
            PlaylistChange("p", Action.create, "Mix"),
            PlaylistChange("p", Action.add, entry = Entry("1", "a")),
            PlaylistChange("p", Action.add, entry = Entry("2", "b")),
            PlaylistChange("p", Action.add, entry = Entry("3", "a")),
            PlaylistChange("p", Action.remove, entry = Entry("1", "a")),
            PlaylistChange("p", Action.rename, "여행 mix"),
        )
        playlists.add(changes)
        val expected = listOf(Playlist("p", "여행 mix", listOf(Entry("2", "b"), Entry("3", "a"))))
        assertEquals(expected, playlists.applyTo(files.load()).playlists)
        // Applying them again, such as after a restart, changes nothing.
        assertEquals(expected, playlists.applyTo(playlists.applyTo(files.load())).playlists)

        // An older PC doesn't stop songs from syncing, and gets the changes once it's updated.
        olderPc = true
        library = library.copy(tracks = library.tracks + track("c"))
        assertEquals(SyncResult(added = 1, pcTooOld = true), sync())
        assertEquals(changes, playlists.all())
        olderPc = false
        assertEquals(SyncResult(), sync())
        assertTrue(playlists.all().isEmpty())
        assertEquals(expected, library.playlists)
        assertEquals(expected, files.load().playlists)

        // Deleting it on the PC wins over a change on the phone.
        library = library.copy(playlists = emptyList())
        playlists.add(listOf(PlaylistChange("p", Action.rename, "New")))
        assertEquals(SyncResult(), sync())
        assertTrue(playlists.all().isEmpty() && files.load().playlists.isEmpty())
    }

    @Test
    fun `playlist changes survive closing the app`() {
        var saved: String? = null
        val changes = listOf(
            PlaylistChange("p", Action.create, "Mix"),
            PlaylistChange("p", Action.add, entry = Entry("1", "a")),
            PlaylistChange("p", Action.delete),
        )
        PendingPlaylists(null) { saved = it }.add(changes)
        val after = PendingPlaylists(saved) { saved = it }
        assertEquals(changes, after.all())
        changes.forEach(after::sent)
        assertTrue(PendingPlaylists(saved) {}.all().isEmpty())
        assertTrue(PendingPlaylists("damaged") {}.all().isEmpty())
    }

    @Test
    fun `nothing is sent to a different PC`() {
        library = Library(listOf(track("a")))
        val error = assertThrows(SyncException::class.java) { sync(pc(fingerprint = "0".repeat(64))) }
        assertTrue(error.message!!, "Another device" in error.message!!)
        assertTrue(requests.isEmpty())
    }

    @Test
    fun `only Hush codes are accepted`() {
        val print = "0123456789abcdef".repeat(4)
        assertEquals(
            Pc("192.168.1.20:48710", "AAAA-BBBB-CCCC", print),
            Pc.fromQr("hush:1:192.168.1.20:48710:AAAA-BBBB-CCCC:$print"),
        )
        for (other in listOf("", "https://example.com", "hush:2:192.168.1.20:48710:AAAA-BBBB-CCCC:$print",
            "hush:1:example.com:48710:AAAA-BBBB-CCCC:$print", "hush:1:192.168.1.20:48710:AAAA-BBBB-CCCC:abc")) {
            assertEquals(other, null, Pc.fromQr(other))
        }
    }

    @Test
    fun `likes from the phone reach the PC before its list is copied`() {
        library = Library(listOf(track("a"), track("b").copy(liked = true)))
        sync()
        likes.set("a", true)
        likes.set("b", false)
        sync()
        assertEquals(listOf(true, false), library.tracks.map { it.liked })
        assertEquals(listOf(true, false), files.load().tracks.map { it.liked })
        assertTrue(likes.all().isEmpty())
    }

    @Test
    fun `likes wait until the PC can be reached, and are dropped for deleted songs`() {
        library = Library(listOf(track("a")))
        sync()
        likes.set("a", true)
        assertThrows(IOException::class.java) { sync(pc(code = "WRONG")) }
        assertEquals(mapOf("a" to true), likes.all())
        assertTrue(likes.applyTo(files.load()).tracks.single().liked)
        missing = setOf("gone")
        likes.set("gone", true)
        sync()
        assertTrue(likes.all().isEmpty() && library.tracks.single().liked)
    }

    @Test
    fun `likes survive a restart, and a newer tap is not forgotten`() {
        var saved: String? = null
        val before = PendingLikes(null) { saved = it }
        before.set("a", true)
        val after = PendingLikes(saved) { saved = it }
        assertEquals(mapOf("a" to true), after.all())
        after.set("a", false)
        after.sent("a", true)
        assertEquals(mapOf("a" to false), after.all())
        after.sent("a", false)
        assertTrue(PendingLikes(saved) {}.all().isEmpty())
        assertTrue(PendingLikes("damaged") {}.all().isEmpty())
    }

    @Test
    fun `a wrong code or an unsafe ID changes nothing`() {
        library = Library(listOf(track("a")))
        assertThrows(SyncException::class.java) { sync(pc(code = "WRONG")) }
        library = Library(listOf(track("../../evil")))
        assertThrows(SyncException::class.java) { sync() }
        assertTrue(files.load().tracks.isEmpty())
    }

    /** Runs only if HUSH_TEST_QR holds the text of a running Hush's QR code. */
    @Test
    fun `syncs with Hush on the PC`() {
        val text = System.getenv("HUSH_TEST_QR").orEmpty()
        assumeTrue(text.isNotEmpty())
        val pc = Pc.fromQr(text)!!
        val result = Sync(pc, files, likes, playlists).run(Library())
        val synced = files.load()
        println("synced ${synced.tracks.size} songs and ${synced.playlists.map { it.name }}")
        assertEquals(result.added, synced.tracks.size)
        assertTrue(synced.tracks.isNotEmpty())
        assertTrue(synced.tracks.all { files.audio(it.id).length() > 100_000 })
        assertEquals(SyncResult(), Sync(pc, files, likes, playlists).run(synced))
        // Changes a like and puts it back.
        val song = synced.tracks.first()
        for (liked in listOf(!song.liked, song.liked)) {
            likes.set(song.id, liked)
            Sync(pc, files, likes, playlists).run(files.load())
            assertEquals(liked, files.load().tracks.first { it.id == song.id }.liked)
        }
    }
}
