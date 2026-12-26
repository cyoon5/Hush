package app.hush.phone

import java.text.Normalizer

private val ACCENTS = Regex("[\\u0300-\\u036f]")
private val SPACES = Regex("\\s+")

/** Ignores capitalization and accents, so "cafe" matches "Café". */
private fun normalize(text: String) =
    Normalizer.normalize(text, Normalizer.Form.NFKD).replace(ACCENTS, "").lowercase()

/** Keeps songs whose title or artist contains every search word, like desktop Hush. */
fun List<Track>.search(query: String): List<Track> {
    val words = normalize(query).split(SPACES).filter { it.isNotEmpty() }
    if (words.isEmpty()) return this
    return filter { track ->
        val text = normalize("${track.title} ${track.artist}")
        words.all { it in text }
    }
}
