package app.hush.phone

import android.widget.Toast
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

/** What is being asked about playlists. */
sealed interface PlaylistDialog {
    data class AddSong(val trackId: String) : PlaylistDialog
    /** Also adds a song, if there is one. */
    data class Create(val trackId: String? = null) : PlaylistDialog
    data class Rename(val playlist: Playlist) : PlaylistDialog
    data class Delete(val playlist: Playlist) : PlaylistDialog
}

@Composable
fun PlaylistDialogs(
    dialog: PlaylistDialog?,
    playlists: List<Playlist>,
    app: HushApp,
    /** Shows another question, or none. */
    onChange: (PlaylistDialog?) -> Unit,
    /** Opens a new, empty playlist. */
    onOpen: (String) -> Unit,
) {
    val context = LocalContext.current
    val close = { onChange(null) }
    fun add(trackId: String, playlistId: String, name: String) {
        app.addToPlaylist(playlistId, listOf(trackId))
        Toast.makeText(context, "Added to $name", Toast.LENGTH_SHORT).show()
    }
    when (dialog) {
        null -> {}
        is PlaylistDialog.AddSong -> AlertDialog(
            onDismissRequest = close,
            title = { Text("Add to playlist") },
            text = {
                LazyColumn(Modifier.heightIn(max = 320.dp)) {
                    items(playlists, key = { it.id }) {
                        Text(
                            it.name,
                            Modifier
                                .fillMaxWidth()
                                .clickable {
                                    add(dialog.trackId, it.id, it.name)
                                    close()
                                }
                                .padding(vertical = 14.dp),
                            color = MaterialTheme.colorScheme.onSurface,
                            fontSize = 16.sp,
                        )
                    }
                }
            },
            confirmButton = {
                TextButton({ onChange(PlaylistDialog.Create(dialog.trackId)) }) { Text("New playlist") }
            },
            dismissButton = { TextButton(close) { Text("Cancel") } },
        )
        is PlaylistDialog.Create -> NameDialog("New playlist", "", "Create", close) { name ->
            val id = app.createPlaylist(name)
            if (dialog.trackId != null) add(dialog.trackId, id, name) else onOpen(id)
            close()
        }
        is PlaylistDialog.Rename -> NameDialog("Rename playlist", dialog.playlist.name, "Rename", close) { name ->
            app.renamePlaylist(dialog.playlist.id, name)
            close()
        }
        is PlaylistDialog.Delete -> AlertDialog(
            onDismissRequest = close,
            title = { Text("Delete ${dialog.playlist.name}?") },
            text = { Text("It's also deleted on your PC. The songs stay in your library.") },
            confirmButton = {
                TextButton({
                    app.deletePlaylist(dialog.playlist.id)
                    close()
                }) { Text("Delete") }
            },
            dismissButton = { TextButton(close) { Text("Cancel") } },
        )
    }
}

@Composable
private fun NameDialog(
    title: String,
    before: String,
    action: String,
    onDismiss: () -> Unit,
    onDone: (String) -> Unit,
) {
    var name by remember { mutableStateOf(TextFieldValue(before, TextRange(before.length))) }
    val focus = remember { FocusRequester() }
    val done = { if (name.text.isNotBlank()) onDone(name.text.trim()) }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(title) },
        text = {
            OutlinedTextField(
                value = name,
                // The PC allows this many characters too.
                onValueChange = { if (it.text.length <= 100) name = it },
                modifier = Modifier.fillMaxWidth().focusRequester(focus),
                placeholder = { Text("Name") },
                singleLine = true,
                keyboardOptions = KeyboardOptions(KeyboardCapitalization.Sentences, imeAction = ImeAction.Done),
                keyboardActions = KeyboardActions(onDone = { done() }),
            )
            LaunchedEffect(Unit) { focus.requestFocus() }
        },
        confirmButton = { TextButton(done, enabled = name.text.isNotBlank()) { Text(action) } },
        dismissButton = { TextButton(onDismiss) { Text("Cancel") } },
    )
}

/** The three dots beside a song. */
@Composable
fun SongMenu(title: String, onAdd: () -> Unit, onRemove: (() -> Unit)?) {
    var open by remember { mutableStateOf(false) }
    Box {
        PlayerButton(R.drawable.ic_more, "More for $title", active = false, size = 20) { open = true }
        DropdownMenu(open, onDismissRequest = { open = false }) {
            DropdownMenuItem({ Text("Add to playlist") }, onClick = { open = false; onAdd() })
            if (onRemove != null) {
                DropdownMenuItem({ Text("Remove from this playlist") }, onClick = { open = false; onRemove() })
            }
        }
    }
}

/** Chooses several songs to add to a playlist at once. */
@Composable
fun SongPicker(playlist: Playlist, tracks: List<Track>, files: LibraryFiles, onAdd: (List<String>) -> Unit) {
    var query by remember { mutableStateOf("") }
    var chosen by remember { mutableStateOf(listOf<String>()) }
    val songs = remember(tracks, playlist) {
        val present = playlist.entries.map { it.trackId }.toSet()
        tracks.filter { it.id !in present }.map { Song(it) }
    }
    val shown = remember(songs, query) { songs.search(query) }
    Column(Modifier.fillMaxSize()) {
        ScrollList(Modifier.weight(1f).fillMaxWidth()) {
            item {
                Column(Modifier.padding(horizontal = 20.dp, vertical = 12.dp)) {
                    Text("Add to ${playlist.name}", fontSize = 28.sp, fontWeight = FontWeight.Bold)
                    if (songs.isEmpty()) {
                        Text("Every song is already in this playlist.", Modifier.padding(top = 16.dp))
                    } else {
                        SearchBox(query) { query = it }
                    }
                }
            }
            items(shown, key = { it.track.id }) { (track) ->
                val picked = track.id in chosen
                Row(
                    Modifier
                        .fillMaxWidth()
                        .clickable { chosen = if (picked) chosen - track.id else chosen + track.id }
                        .padding(horizontal = 20.dp, vertical = 8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Cover(files.cover(track.id), Modifier.size(48.dp))
                    Names(track.title, track.artist, Modifier.weight(1f).padding(horizontal = 14.dp))
                    Icon(
                        painterResource(if (picked) R.drawable.ic_check else R.drawable.ic_add),
                        if (picked) "Chosen" else "Not chosen",
                        Modifier.size(24.dp),
                        tint = MaterialTheme.colorScheme.run { if (picked) onSurface else onSurfaceVariant },
                    )
                }
            }
        }
        Button(
            { onAdd(chosen) },
            Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 10.dp),
            enabled = chosen.isNotEmpty(),
        ) {
            Text(if (chosen.size == 1) "Add 1 song" else "Add ${chosen.size} songs")
        }
    }
}
