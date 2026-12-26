# Hush

Hush is a music player for Windows. It plays the MP3s in a folder on your PC, organizes them into playlists, and can save the audio from a YouTube link as a new MP3.

Your music and library data stay on your PC. There are no accounts, ads or subscriptions, and only downloading needs an internet connection.

![Hush library with a song playing](docs/screenshots/library.png)

![A Hush playlist](docs/screenshots/playlist.png)

<sub>Screenshots use made-up songs and generated cover art.</sub>

## Features

- **Library:** Finds the MP3s in your music folder and reads their title, artist and cover art. Search, like, edit and delete songs. Editing a title also renames its file.
- **Playlists:** Create and rename playlists, and change the order of their songs. A song can be in several playlists.
- **Playback:** Shuffle, repeat one or all, and a queue that's still there after a restart.
- **Balanced volume:** Measures how loud each song is and evens it out during playback. The MP3s aren't changed.
- **Downloads:** Paste a YouTube link to save its audio as a 192 kbps MP3 with its title, artist and cover art. Two downloads can run at once, and interrupted ones start again the next time you open Hush.
- **Windows controls:** Media keys, the Windows media controls, and previous, play/pause and next buttons in the taskbar preview, which also shows the current song.

## Tech stack

| Part | Built with |
|---|---|
| Desktop app | [Tauri 2](https://tauri.app) |
| Interface | React 19, TypeScript, Vite, Zustand, TanStack Virtual |
| App logic | Rust |
| Database | SQLite, through rusqlite |
| Audio | rodio and Symphonia for playback, Lofty for MP3 tags |
| Windows features | souvlaki for media controls, the `windows` crate for taskbar buttons |
| Downloads | yt-dlp, Deno and FFmpeg |
| Tests | cargo test, Vitest |

## Architecture

The React interface only shows things and sends requests. Rust does everything else: it plays audio, changes files, runs downloads and owns the database.

```mermaid
flowchart TD
    UI["React interface<br/>src"]
    App["Rust app<br/>src-tauri"]
    Core["hush-core<br/>library, playlists and queue rules"]
    DB[("SQLite<br/>hush.db")]
    Files["MP3 files"]
    Audio["Audio thread<br/>rodio"]
    Tools["yt-dlp, Deno and FFmpeg"]

    UI -- commands --> App
    App -- events --> UI
    App --> Core
    Core --> DB
    App --> Audio
    App --> Tools
    Audio -- reads --> Files
    Tools -- creates --> Files
```

- **Interface and Rust:** The interface calls Rust commands, all listed in `src/lib/api.ts`. Rust sends events back when the library, player or downloads change.
- **Audio:** Playback runs on its own thread, so downloads and file changes don't interrupt it. The audio device is only open while music plays, which lets Windows sleep.
- **Database:** SQLite stores songs, playlists, downloads and settings. The audio itself stays in normal MP3 files that other apps can play.
- **Crash recovery:** Hush saves what it's about to do before it moves a download or updates an edited MP3. If it closes partway through, it finishes or retries the next time it opens.
- **Core library:** `hush-core` holds the database, queue and filename rules. It doesn't depend on Tauri, so it can be tested without opening the app.

### Project layout

- `src`: React interface
- `crates/hush-core`: database, playlists, download queue, playback queue, link checks and filenames
- `src-tauri/src/audio`: playback, volume balancing and Windows media controls
- `src-tauri/src/download`: yt-dlp, FFmpeg, MP3 tags and download recovery
- `src-tauri/src/library.rs`: adding, renaming, measuring and deleting MP3s
- `src-tauri/src/taskbar.rs`: taskbar buttons

## Where your data is stored

| Data | Location |
|---|---|
| Songs | `Music\Hush\Library`, as normal MP3 files. If your Music folder is in OneDrive, Hush asks you to choose another folder. |
| Song details, playlists, likes, queue, settings and small cover images | `%LOCALAPPDATA%\app.hush.player` |

Use Hush to rename or delete songs. Each MP3 is named after its song, so changing a title also renames the file. If you move an MP3 yourself, Hush marks the song **Missing**. To add the MP3 back, open the song's menu and choose **Find file**.

**Back up:** close Hush, then copy both folders. Don't copy only `hush.db`, because recent changes may be in the files beside it. To restore the backup, close Hush and put both folders back in their original locations.

## Development

You need Node.js, pnpm, Rust (`stable-msvc`), and Visual Studio with **Desktop development with C++**.

```powershell
pnpm install --frozen-lockfile
powershell -ExecutionPolicy Bypass -File scripts/fetch-tools.ps1
pnpm tauri dev
```

`fetch-tools.ps1` downloads pinned versions of yt-dlp, Deno and FFmpeg, then checks their SHA-256 hashes. These files aren't stored in Git.

To use a separate test library, set `HUSH_TEST_DIR` to a folder before running `pnpm tauri dev`. Release builds ignore this setting.

### Checks

Build the UI and the app first. The Rust tests use the FFmpeg files that this build copies to `target/debug`.

```powershell
pnpm typecheck
pnpm test
pnpm build
cargo build -p hush --locked
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
```

Normal tests don't use YouTube. They use a fake yt-dlp from `src-tauri/examples`.

### Build the installer

```powershell
pnpm tauri build
```

The installer is saved in `target/release/bundle/nsis`. It isn't code-signed, so Windows may show a SmartScreen warning.

Before sharing the installer, read `src-tauri/licenses/README.txt`.

## License

Hush's own code is under the [MIT License](LICENSE). The installer bundles yt-dlp, Deno and FFmpeg, which have their own licenses. See `src-tauri/licenses/README.txt` before sharing an installer. This repository doesn't publish installers.
