# Hush

Hush is a music player for Windows with a companion Android app. It plays the MP3s in a folder on your PC, organizes them into playlists, and can save the audio from a YouTube link as a new MP3. The phone app copies your songs, playlists and likes over your home Wi-Fi, so you can listen anywhere.

Your music and library data stay on your own devices.

![Hush library with a song playing](docs/screenshots/library.png)

![A Hush playlist](docs/screenshots/playlist.png)

### On your phone

![The phone app's library, a playlist and the full-screen player](docs/screenshots/phone.png)

<sub>Screenshots use made-up songs and generated cover art.</sub>

## Features

### Windows app

- **Library:** Finds the MP3s in your music folder and reads their title, artist and cover art. Search, like, edit and delete songs. Editing a title also renames its file.
- **Playlists:** Create and rename playlists, and change the order of their songs. A song can be in several playlists.
- **Playback:** Shuffle, repeat one or all, and a queue that's still there after a restart.
- **Balanced volume:** Measures how loud each song is and evens it out during playback. The MP3s aren't changed.
- **Downloads:** Paste a YouTube link to save its audio as a 192 kbps MP3 with its title, artist and cover art. Two downloads can run at once, and interrupted ones start again the next time you open Hush.
- **Windows controls:** Media keys, the Windows media controls, and previous, play/pause and next buttons in the taskbar preview, which also shows the current song.

### Android app

- **Sync over Wi-Fi:** Copies new songs, playlists and likes from your PC, and removes songs you deleted there. It asks first if most of your songs would be removed.
- **Works away from home:** Songs are stored on the phone, so they play without a connection.
- **Changes go both ways:** Make and edit playlists or like songs on the phone, and the PC gets the changes too. Changes made away from home are sent at the next sync.
- **Player:** Background playback, lock screen controls with a like button, swiping to change songs, a full-screen player, search, shuffle, repeat and the same balanced volume as the PC.
- **Private connection:** Pair by scanning a QR code. Syncing is encrypted, and the phone only accepts the PC it was paired with.

## Tech stack

| Part | Built with |
|---|---|
| Windows app | [Tauri 2](https://tauri.app) |
| Windows interface | React 19, TypeScript, Vite, Zustand, TanStack Virtual |
| Windows app logic | Rust |
| Database | SQLite, through rusqlite |
| Audio | rodio and Symphonia for playback, Lofty for MP3 tags |
| Windows features | souvlaki for media controls, the `windows` crate for taskbar buttons |
| Downloads | yt-dlp, Deno and FFmpeg |
| Android app | Kotlin, Jetpack Compose, Media3 |
| Sync | HTTPS with TLS 1.3 through rustls, paired with a QR code |
| Tests | cargo test, Vitest, JUnit |

## Architecture

On the PC, the React interface only shows things and sends requests. Rust does everything else: it plays audio, changes files, runs downloads and owns the database.

```mermaid
flowchart TD
    UI["React interface<br/>src"]
    App["Rust app<br/>src-tauri"]
    Core["hush-core<br/>library, playlists and queue rules"]
    DB[("SQLite<br/>hush.db")]
    Files["MP3 files"]
    Audio["Audio thread<br/>rodio"]
    Tools["yt-dlp, Deno and FFmpeg"]
    Phone["Android app<br/>android"]

    UI -- commands --> App
    App -- events --> UI
    App --> Core
    Core --> DB
    App --> Audio
    App --> Tools
    Audio -- reads --> Files
    Tools -- creates --> Files
    Phone -- encrypted sync over Wi-Fi --> App
```

- **Interface and Rust:** The interface calls Rust commands, all listed in `src/lib/api.ts`. Rust sends events back when the library, player or downloads change.
- **Audio:** Playback runs on its own thread, so downloads and file changes don't interrupt it. The audio device is only open while music plays, which lets Windows sleep.
- **Database:** SQLite stores songs, playlists, downloads and settings. The audio itself stays in normal MP3 files that other apps can play.
- **Sync:** While phone sharing is on, the Rust app runs a small HTTPS server on your network. The phone gets the song list, compares it with what it has, and downloads only what's new.
- **Pairing:** The QR code holds the PC's address, a secret code and the fingerprint of its certificate. The phone checks that fingerprint before it sends anything, so another device can't pretend to be your PC.
- **Crash recovery:** Hush saves what it's about to do before it moves a download or updates an edited MP3. If it closes partway through, it finishes or retries the next time it opens.
- **Core library:** `hush-core` holds the database, queue and filename rules. It doesn't depend on Tauri, so it can be tested without opening the app.

### Project layout

- `src`: React interface
- `crates/hush-core`: database, playlists, download queue, playback queue, link checks and filenames
- `src-tauri/src/audio`: playback, volume balancing and Windows media controls
- `src-tauri/src/download`: yt-dlp, FFmpeg, MP3 tags and download recovery
- `src-tauri/src/library.rs`: adding, renaming, measuring and deleting MP3s
- `src-tauri/src/sync.rs`: the server that shares songs with the phone
- `src-tauri/src/taskbar.rs`: taskbar buttons
- `android`: Android app

## Connect your phone

1. In Hush on your PC, open **Settings**, find **Phone** and click **Turn on**. If Windows Firewall asks, allow Hush.
2. In the phone app, tap **Scan code** and scan the QR code on your PC.

Both devices need to be on the same network, with Hush open on the PC. After that, the phone syncs each time you open the app, or when you tap **Sync**. Keep the QR code private, because it lets a phone copy your songs and change your likes and playlists. **New code** disconnects phones that used the old one.

If your PC's address changes, scan the code again.

## Where your data is stored

| Data | Location |
|---|---|
| Songs | `Music\Hush\Library`, as normal MP3 files. If your Music folder is in OneDrive, Hush asks you to choose another folder. |
| Song details, playlists, likes, queue, settings and small cover images | `%LOCALAPPDATA%\app.hush.player` |
| Copies on your phone | The phone app's private storage. Uninstalling the app deletes them, but not the originals on your PC. |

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

### Android app

You need JDK 21, the Android SDK (platform 37) and Gradle 9. Set `ANDROID_HOME` to the SDK's folder, then run:

```powershell
cd android
gradle :app:assembleDebug :app:testDebugUnitTest
```

The app is saved as `android/app/build/outputs/apk/debug/app-debug.apk`. It needs Android 10 or later.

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
