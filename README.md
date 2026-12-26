# Hush

Hush is an offline desktop music player for Windows, built with Tauri, Rust and React. It manages a local MP3 library and provides music playback, playlists, likes, search, queue management and Windows media controls.

![Hush library with a song playing](docs/screenshots/library.png)

![A Hush playlist](docs/screenshots/playlist.png)

<sub>Screenshots use made-up songs and generated cover art.</sub>

## Features

- **Local library:** Automatically indexes MP3 files in the library folder, including their title, artist and cover art metadata.
- **Playlists and likes:** Create and manage playlists, and reorder songs through drag and drop.
- **Playback:** Supports shuffle, repeat, a persistent playback queue, keyboard shortcuts and Windows media keys.
- **Balanced volume:** Measures each song's loudness and evens it out during playback, without changing the MP3s.
- **Audio downloads:** Accepts links and saves their audio as MP3 files using [yt-dlp](https://github.com/yt-dlp/yt-dlp).

## How it was built

Hush was built mostly with AI coding agents. I chose the stack and overall direction, and I'm using it to learn how to work with agents on a larger project. It was developed privately before I published it, so the commit history is short; new changes will be committed incrementally.

## Responsible use

Only save content that you own or have permission to download. Many sites, including YouTube, restrict downloading in their terms of service, and you're responsible for following them. Hush doesn't use browser cookies, bypass DRM or download whole playlists. This project isn't affiliated with YouTube or Google.

## Where your data is stored

| Data | Location |
|---|---|
| Songs | `Music\Hush\Library`, as normal 192 kbps MP3s. If your Music folder is in OneDrive, Hush asks you to choose another folder. |
| Playlists, likes, queue, settings and small cover images | `%LOCALAPPDATA%\app.hush.player` |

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

### Project layout

- `src`: React interface. `src/lib/api.ts` lists every Rust command it can use.
- `crates/hush-core`: database, playlists, download queue, playback queue, link checks and filenames. It doesn't depend on Tauri.
- `src-tauri/src/download`: yt-dlp, FFmpeg, tags and download recovery
- `src-tauri/src/audio`: audio output, playback and Windows media controls
- `src-tauri/src/library.rs`: changes to MP3 files

## License

Hush's own code is under the [MIT License](LICENSE). The installer bundles yt-dlp, Deno and FFmpeg, which have their own licenses. See `src-tauri/licenses/README.txt` before sharing an installer. This repository doesn't publish installers.
