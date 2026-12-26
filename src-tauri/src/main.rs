// Don't open a console window alongside the release app.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod audio;
mod commands;
mod download;
mod error;
mod files;
mod library;
mod log;
mod sync;
mod taskbar;

use std::fs::{File, TryLockError};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use audio::engine::{self, Command, Notice, PlayerHandle};
use audio::media_controls::WindowsControls;
use audio::output::DeviceOutput;
use download::tools::Tools;
use download::{Downloads, Event};
use error::{Error, Result};
use files::LibraryFolder;
use hush_core::library::Track;
use hush_core::Db;
use library::Library;
use log::log;
use serde::Serialize;
use tauri::http::{header, Response, StatusCode};
use tauri::{App, AppHandle, Emitter, Manager, RunEvent, WebviewWindow, WebviewWindowBuilder};

#[derive(Clone, Serialize)]
struct Progress {
    id: String,
    percent: f64,
}

/// Kept for as long as Hush is open, so a second copy can't use the same library.
struct InstanceLock(#[allow(dead_code)] File);

fn main() {
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        // Shows small cover images. It only accepts song IDs, so it can't read other files.
        .register_asynchronous_uri_scheme_protocol("hush-art", |context, request, responder| {
            let app = context.app_handle().clone();
            let id = request.uri().path().trim_start_matches('/').to_string();
            std::thread::spawn(move || responder.respond(artwork(&app, &id)));
        })
        .setup(|app| {
            if let Err(error) = set_up(app) {
                log!("Hush couldn't start: {error}");
                show_error(&error.to_string());
                // Nothing has started yet, so there is nothing to save.
                std::process::exit(1);
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::app_version,
            commands::get_library,
            commands::set_liked,
            commands::edit_track,
            commands::delete_track,
            commands::find_track_file,
            commands::choose_library_folder,
            commands::open_library_folder,
            commands::import_library_files,
            commands::get_playlists,
            commands::get_playlist_entries,
            commands::create_playlist,
            commands::rename_playlist,
            commands::delete_playlist,
            commands::add_to_playlist,
            commands::remove_playlist_entry,
            commands::move_playlist_entry,
            commands::get_downloads,
            commands::add_download,
            commands::cancel_download,
            commands::retry_download,
            commands::clear_finished_downloads,
            commands::update_downloader,
            commands::get_player,
            commands::play_tracks,
            commands::toggle_play,
            commands::next_track,
            commands::previous_track,
            commands::seek,
            commands::seek_by,
            commands::set_volume,
            commands::set_shuffle,
            commands::set_repeat,
            commands::jump_to,
            commands::enqueue,
            commands::remove_from_queue,
            commands::set_ui_visible,
            commands::log_ui_error,
            commands::get_phone_sharing,
            commands::set_phone_sharing,
            commands::new_phone_code,
        ])
        .build(tauri::generate_context!());

    match app {
        Ok(app) => app.run(|app, event| {
            if let RunEvent::Exit = event {
                // Saves the queue and position. Windows then stops any running downloads,
                // which start again next time.
                if let Some(player) = app.try_state::<PlayerHandle>() {
                    let _ = player.ask(Command::Quit);
                }
            }
        }),
        Err(error) => show_error(&format!("Hush couldn't start. {error}")),
    }
}

/// Lets a test copy share its library while the installed Hush is also sharing.
fn sharing_port() -> u16 {
    #[cfg(debug_assertions)]
    if let Some(port) = std::env::var("HUSH_TEST_PORT")
        .ok()
        .and_then(|port| port.parse().ok())
    {
        return port;
    }
    sync::PORT
}

/// Measures the loudness of any new songs without holding anything else up.
fn measure_in_background(library: &Arc<Library>) {
    let library = library.clone();
    std::thread::spawn(move || library.measure_new_songs());
}

fn set_up(app: &App) -> Result<()> {
    let handle = app.handle();
    let (data_dir, default_library) = folders(handle)?;
    std::fs::create_dir_all(&data_dir)?;
    app.manage(lock_instance(&data_dir.join("hush.lock"))?);
    // After the lock, so a second copy can't write to the same log.
    log::init(&data_dir);

    let db = Db::open(&data_dir.join("hush.db"))?;
    let folder = LibraryFolder::load(&db, default_library)?;
    let exe = std::env::current_exe()?;
    let bundled = exe
        .parent()
        .ok_or_else(|| Error::msg("Hush couldn't find its own folder."))?;
    let tools = Tools::new(bundled.to_path_buf(), &data_dir);
    let library = Arc::new(Library::new(db, folder, tools, &data_dir));
    app.manage(library.clone());

    let controls = start_player(app, library.clone(), &data_dir)?;

    let sharing = sync::Sharing::new(library.clone(), sharing_port(), {
        let events = handle.clone();
        move || {
            let _ = events.emit(commands::LIBRARY_CHANGED, ());
            let _ = events.emit(commands::PLAYLISTS_CHANGED, ());
        }
    });
    // Everything else still works without it.
    if let Err(error) = sharing.resume() {
        log!("phone sharing isn't available: {error}");
    }
    app.manage(sharing);

    measure_in_background(&library);
    let events = handle.clone();
    let measured_library = library.clone();
    let downloads = Downloads::start(library, move |event| {
        let _ = match event {
            Event::JobsChanged => events.emit("downloads-changed", ()),
            Event::Progress { id, percent } => {
                events.emit("download-progress", Progress { id, percent })
            }
            Event::LibraryChanged => {
                measure_in_background(&measured_library);
                events.emit(commands::LIBRARY_CHANGED, ())
            }
        };
    })?;
    app.manage(downloads);

    // The window is created last, so everything the UI asks for is already available.
    let window = create_window(app)?;
    connect_media_controls(app, &window, &controls, data_dir);
    connect_taskbar(app, &window);
    Ok(())
}

/// Returns the app data folder and the default music folder.
fn folders(app: &AppHandle) -> Result<(PathBuf, Option<PathBuf>)> {
    // Lets development builds use a separate test library.
    #[cfg(debug_assertions)]
    if let Some(root) = std::env::var_os("HUSH_TEST_DIR").map(PathBuf::from) {
        return Ok((root.join("data"), Some(root.join("Library"))));
    }
    // Windows provides this location, so it's correct even if the Music folder was moved.
    let music = app.path().audio_dir().ok();
    Ok((
        app.path().app_local_data_dir()?,
        music.map(|music| music.join("Hush").join("Library")),
    ))
}

fn lock_instance(path: &std::path::Path) -> Result<InstanceLock> {
    let file = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)?;
    match file.try_lock() {
        Ok(()) => Ok(InstanceLock(file)),
        Err(TryLockError::WouldBlock) => Err(Error::msg("Hush is already open.")),
        Err(TryLockError::Error(error)) => Err(error.into()),
    }
}

/// Creates the window from tauri.conf.json. Hush does this itself, after checking for another
/// copy, so that any error can be shown instead of crashing.
fn create_window(app: &App) -> Result<WebviewWindow> {
    let config = app
        .config()
        .app
        .windows
        .first()
        .ok_or_else(|| Error::msg("Hush's window settings are missing."))?;
    WebviewWindowBuilder::from_config(app.handle(), config)
        .and_then(|builder| builder.build())
        .map_err(|error| Error::msg(format!("Hush couldn't open its window. {error}")))
}

/// The name Windows shows when you point at Hush's taskbar button. The title comes first because
/// Windows cuts off long names. Hush's own title bar doesn't use this.
fn window_title(track: Option<&Track>) -> String {
    match track {
        Some(track) if track.artist.is_empty() => track.title.clone(),
        Some(track) => format!("{} - {}", track.title, track.artist),
        None => "Hush".to_string(),
    }
}

type SharedControls = Arc<std::sync::Mutex<Option<WindowsControls>>>;

/// Starts the player. Windows media controls are added once the window exists.
fn start_player(app: &App, library: Arc<Library>, data_dir: &Path) -> Result<SharedControls> {
    std::fs::write(
        data_dir.join("default-cover.png"),
        include_bytes!("../icons/icon.png"),
    )?;
    let controls: SharedControls = Arc::default();
    let app_handle = app.handle().clone();
    let (notify_library, notify_controls) = (library.clone(), controls.clone());
    let player = engine::start(library, DeviceOutput::default, move |notice| {
        let result = match notice {
            Notice::State(state) => app_handle.emit("player-changed", state),
            Notice::PositionMs(position) => app_handle.emit("player-position", position),
            Notice::Error(message) => app_handle.emit("player-error", message),
            Notice::SongChanged => {
                // Saves any edits that were waiting for the previous file to close. This can be
                // slow, so it doesn't run on the player thread.
                let (library, app) = (notify_library.clone(), app_handle.clone());
                std::thread::spawn(move || {
                    if library.save_pending_tags() {
                        let _ = app.emit(commands::LIBRARY_CHANGED, ());
                    }
                });
                Ok(())
            }
            Notice::NowPlaying {
                track,
                playing,
                position,
            } => {
                // The taskbar belongs to the window, which is on the main thread.
                let has_song = track.is_some();
                let title = window_title(track.as_ref());
                let app = app_handle.clone();
                let _ = app_handle.run_on_main_thread(move || {
                    taskbar::set_state(playing, has_song);
                    if let Some(window) = app.get_webview_window("main") {
                        let _ = window.set_title(&title);
                    }
                });
                if let Ok(mut controls) = notify_controls.lock() {
                    if let Some(controls) = controls.as_mut() {
                        let cover = track.as_ref().map(|t| notify_library.art_path(&t.id));
                        controls.update(track.as_ref(), cover.as_deref(), playing, position);
                    }
                }
                Ok(())
            }
        };
        if let Err(error) = result {
            log!("couldn't update the window: {error}");
        }
    })?;
    app.manage(player);
    Ok(controls)
}

/// Adds previous, play/pause and next buttons to the taskbar preview. Music still works without
/// them.
fn connect_taskbar(app: &App, window: &WebviewWindow) {
    let player = app.state::<PlayerHandle>().inner().clone();
    let connected = window
        .hwnd()
        .map_err(|e| e.to_string())
        .and_then(|hwnd| taskbar::connect(hwnd.0, player.clone()));
    match connected {
        // Shows whether a song is playing.
        Ok(()) => {
            let _ = player.send(Command::SetUiVisible(true));
        }
        Err(error) => log!("taskbar buttons aren't available: {error}"),
    }
}

/// Music still works if the Windows media controls don't.
fn connect_media_controls(
    app: &App,
    window: &WebviewWindow,
    controls: &SharedControls,
    data_dir: PathBuf,
) {
    let player = app.state::<PlayerHandle>().inner().clone();
    let connected = window
        .hwnd()
        .map_err(|e| e.to_string())
        .and_then(|hwnd| WindowsControls::new(hwnd.0, data_dir.join("default-cover.png")))
        .and_then(|mut new| new.attach(player.clone()).map(|()| new));
    match connected {
        Ok(new) => {
            if let Ok(mut controls) = controls.lock() {
                *controls = Some(new);
            }
            // Shows the current song in the media controls.
            let _ = player.send(Command::SetUiVisible(true));
        }
        Err(error) => log!("media controls aren't available: {error}"),
    }
}

fn artwork(app: &AppHandle, id: &str) -> Response<Vec<u8>> {
    let image = uuid::Uuid::parse_str(id).ok().and_then(|id| {
        let library = app.try_state::<Arc<Library>>()?;
        std::fs::read(library.art_path(&id.to_string())).ok()
    });
    let (status, body) = match image {
        Some(image) => (StatusCode::OK, image),
        None => (StatusCode::NOT_FOUND, Vec::new()),
    };
    let mut response = Response::new(body);
    *response.status_mut() = status;
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        header::HeaderValue::from_static("image/jpeg"),
    );
    // A song's cover never changes.
    if status == StatusCode::OK {
        headers.insert(
            header::CACHE_CONTROL,
            header::HeaderValue::from_static("max-age=31536000, immutable"),
        );
    }
    response
}

/// Shows an error even if Hush's own window couldn't open.
fn show_error(message: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};
    let wide = |text: &str| -> Vec<u16> { text.encode_utf16().chain([0]).collect() };
    let (text, title) = (wide(message), wide("Hush"));
    // SAFETY: both strings end with a null character and outlive the call.
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            text.as_ptr(),
            title.as_ptr(),
            MB_OK | MB_ICONERROR,
        );
    }
}
