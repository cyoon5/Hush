//! Everything the UI can ask Rust to do.
//!
//! Commands that use the disk, database or player are marked `async`, so they run on a
//! background thread and can't freeze the window.

use std::process::Command as Process;
use std::sync::Arc;
use std::time::Duration;

use hush_core::jobs::Job;
use hush_core::playlists::{Playlist, PlaylistEntry};
use hush_core::queue::Repeat;
use tauri::{AppHandle, Emitter, State};
use tauri_plugin_dialog::DialogExt;

use crate::audio::engine::{Command, PlayerHandle, PlayerState};
use crate::download::Downloads;
use crate::error::{Error, Result};
use crate::library::{Library, LibraryView};
use crate::sync::{PhoneSharing, Sharing};

type Lib<'a> = State<'a, Arc<Library>>;
type Dl<'a> = State<'a, Arc<Downloads>>;
type Player<'a> = State<'a, PlayerHandle>;

pub const LIBRARY_CHANGED: &str = "library-changed";
pub const PLAYLISTS_CHANGED: &str = "playlists-changed";

#[tauri::command]
pub fn app_version() -> &'static str {
    // Shows in the dev log that the UI loaded and can reach Rust.
    #[cfg(debug_assertions)]
    println!("[hush] UI connected");

    hush_core::version()
}

// Library

#[tauri::command(async)]
pub fn get_library(library: Lib) -> Result<LibraryView> {
    library.view()
}

#[tauri::command(async)]
pub fn set_liked(app: AppHandle, library: Lib, track_id: String, liked: bool) -> Result<()> {
    library.db.set_liked(&track_id, liked)?;
    Ok(app.emit(LIBRARY_CHANGED, ())?)
}

#[tauri::command(async)]
pub fn edit_track(
    app: AppHandle,
    library: Lib,
    player: Player,
    track_id: String,
    title: String,
    artist: String,
) -> Result<()> {
    library.edit(&track_id, &title, &artist)?;
    player.send(Command::TrackEdited(track_id))?;
    Ok(app.emit(LIBRARY_CHANGED, ())?)
}

#[tauri::command(async)]
pub fn delete_track(app: AppHandle, library: Lib, player: Player, track_id: String) -> Result<()> {
    // Checked first so that an unavailable drive doesn't interrupt playback.
    library.folder.get()?;
    player.ask(|done| Command::Forget(track_id.clone(), done))?;
    library.delete(&track_id)?;
    app.emit(LIBRARY_CHANGED, ())?;
    Ok(app.emit(PLAYLISTS_CHANGED, ())?)
}

/// Asks for a missing song's MP3. Returns false if the user cancels.
#[tauri::command(async)]
pub fn find_track_file(app: AppHandle, library: Lib, track_id: String) -> Result<bool> {
    let track = library.db.track(&track_id)?;
    let chosen = app
        .dialog()
        .file()
        .set_title(format!("Find the MP3 for “{}”", track.title))
        .add_filter("MP3 audio", &["mp3"])
        .blocking_pick_file();
    let Some(chosen) = chosen else {
        return Ok(false);
    };
    let path = chosen.into_path().map_err(|e| Error::msg(e.to_string()))?;
    library.restore_file(&track_id, &path)?;
    library.save_pending_tags();
    crate::measure_in_background(&library);
    app.emit(LIBRARY_CHANGED, ())?;
    Ok(true)
}

/// Asks for a library folder. Returns false if the user cancels.
#[tauri::command(async)]
pub fn choose_library_folder(app: AppHandle, library: Lib, downloads: Dl) -> Result<bool> {
    let chosen = app
        .dialog()
        .file()
        .set_title("Choose where Hush saves your music")
        .blocking_pick_folder();
    let Some(chosen) = chosen else {
        return Ok(false);
    };
    let path = chosen.into_path().map_err(|e| Error::msg(e.to_string()))?;
    library.folder.choose(&library.db, path)?;
    downloads.wake_workers();
    app.emit(LIBRARY_CHANGED, ())?;
    Ok(true)
}

/// Adds MP3s that are in the library folder but aren't songs yet. Returns how many.
#[tauri::command(async)]
pub fn import_library_files(app: AppHandle, library: Lib) -> Result<usize> {
    let added = library.import_new_files()?;
    if added > 0 {
        crate::measure_in_background(&library);
        app.emit(LIBRARY_CHANGED, ())?;
    }
    Ok(added)
}

#[tauri::command(async)]
pub fn open_library_folder(library: Lib) -> Result<()> {
    // The UI can't choose this path. Explorer receives it as one argument, without a shell.
    Process::new("explorer.exe")
        .arg(library.folder.get()?)
        .spawn()?;
    Ok(())
}

// Playlists

#[tauri::command(async)]
pub fn get_playlists(library: Lib) -> Result<Vec<Playlist>> {
    Ok(library.db.playlists()?)
}

#[tauri::command(async)]
pub fn get_playlist_entries(library: Lib, playlist_id: String) -> Result<Vec<PlaylistEntry>> {
    Ok(library.db.playlist_entries(&playlist_id)?)
}

#[tauri::command(async)]
pub fn create_playlist(app: AppHandle, library: Lib, name: String) -> Result<String> {
    let id = library.db.create_playlist(&name)?;
    app.emit(PLAYLISTS_CHANGED, ())?;
    Ok(id)
}

#[tauri::command(async)]
pub fn rename_playlist(
    app: AppHandle,
    library: Lib,
    playlist_id: String,
    name: String,
) -> Result<()> {
    library.db.rename_playlist(&playlist_id, &name)?;
    Ok(app.emit(PLAYLISTS_CHANGED, ())?)
}

#[tauri::command(async)]
pub fn delete_playlist(app: AppHandle, library: Lib, playlist_id: String) -> Result<()> {
    library.db.delete_playlist(&playlist_id)?;
    Ok(app.emit(PLAYLISTS_CHANGED, ())?)
}

#[tauri::command(async)]
pub fn add_to_playlist(
    app: AppHandle,
    library: Lib,
    playlist_id: String,
    track_ids: Vec<String>,
) -> Result<()> {
    library.db.add_to_playlist(&playlist_id, &track_ids)?;
    Ok(app.emit(PLAYLISTS_CHANGED, ())?)
}

#[tauri::command(async)]
pub fn remove_playlist_entry(app: AppHandle, library: Lib, entry_id: String) -> Result<()> {
    library.db.remove_playlist_entry(&entry_id)?;
    Ok(app.emit(PLAYLISTS_CHANGED, ())?)
}

#[tauri::command(async)]
pub fn move_playlist_entry(
    app: AppHandle,
    library: Lib,
    entry_id: String,
    new_index: usize,
) -> Result<()> {
    library.db.move_playlist_entry(&entry_id, new_index)?;
    Ok(app.emit(PLAYLISTS_CHANGED, ())?)
}

// Downloads

#[tauri::command(async)]
pub fn get_downloads(library: Lib) -> Result<Vec<Job>> {
    Ok(library.db.jobs()?)
}

#[tauri::command(async)]
pub fn add_download(downloads: Dl, link: String) -> Result<()> {
    downloads.add(&link)
}

#[tauri::command(async)]
pub fn cancel_download(downloads: Dl, job_id: String) -> Result<()> {
    downloads.cancel(&job_id)
}

#[tauri::command(async)]
pub fn retry_download(downloads: Dl, job_id: String) -> Result<()> {
    downloads.retry(&job_id)
}

#[tauri::command(async)]
pub fn clear_finished_downloads(downloads: Dl) -> Result<()> {
    downloads.clear_finished()
}

/// Returns the version of the downloader that is now installed.
#[tauri::command(async)]
pub fn update_downloader(downloads: Dl) -> Result<String> {
    downloads.update_ytdlp()
}

// Player

#[tauri::command(async)]
pub fn get_player(player: Player) -> Result<PlayerState> {
    player.ask(Command::GetState)
}

#[tauri::command(async)]
pub fn play_tracks(player: Player, track_ids: Vec<String>, start: usize) -> Result<()> {
    player.send(Command::PlayTracks { track_ids, start })
}

#[tauri::command]
pub fn toggle_play(player: Player) -> Result<()> {
    player.send(Command::Toggle)
}

#[tauri::command]
pub fn next_track(player: Player) -> Result<()> {
    player.send(Command::Next)
}

#[tauri::command]
pub fn previous_track(player: Player) -> Result<()> {
    player.send(Command::Previous)
}

#[tauri::command]
pub fn seek(player: Player, position_ms: u64) -> Result<()> {
    player.send(Command::Seek(Duration::from_millis(position_ms)))
}

#[tauri::command]
pub fn seek_by(player: Player, change_ms: i64) -> Result<()> {
    player.send(Command::SeekBy(change_ms))
}

#[tauri::command]
pub fn set_volume(player: Player, volume: f32) -> Result<()> {
    player.send(Command::SetVolume(volume))
}

#[tauri::command]
pub fn set_shuffle(player: Player, shuffle: bool) -> Result<()> {
    player.send(Command::SetShuffle(shuffle))
}

#[tauri::command]
pub fn set_repeat(player: Player, repeat: Repeat) -> Result<()> {
    player.send(Command::SetRepeat(repeat))
}

#[tauri::command]
pub fn jump_to(player: Player, index: usize) -> Result<()> {
    player.send(Command::JumpTo(index))
}

#[tauri::command]
pub fn enqueue(player: Player, track_id: String, play_next: bool) -> Result<()> {
    player.send(Command::Enqueue {
        track_id,
        play_next,
    })
}

#[tauri::command]
pub fn remove_from_queue(player: Player, index: usize) -> Result<()> {
    player.send(Command::RemoveAt(index))
}

#[tauri::command]
pub fn set_ui_visible(player: Player, visible: bool) -> Result<()> {
    player.send(Command::SetUiVisible(visible))
}

/// Records a problem that the UI showed, so it's in hush.log too.
#[tauri::command]
pub fn log_ui_error(message: String) {
    let message: String = message.chars().take(500).collect();
    crate::log::log!("UI: {message}");
}

// Phone

#[tauri::command(async)]
pub fn get_phone_sharing(sharing: State<Sharing>) -> Result<PhoneSharing> {
    sharing.status()
}

#[tauri::command(async)]
pub fn set_phone_sharing(sharing: State<Sharing>, on: bool) -> Result<PhoneSharing> {
    sharing.set_on(on)
}

#[tauri::command(async)]
pub fn new_phone_code(sharing: State<Sharing>) -> Result<PhoneSharing> {
    sharing.new_code()
}
