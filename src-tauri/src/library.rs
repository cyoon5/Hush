//! Keeps the database, MP3 files and artwork in step with each other.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use hush_core::filenames::track_filename;
use hush_core::jobs::NewTrack;
use hush_core::library::Track;
use hush_core::Db;
use serde::Serialize;

use crate::download::media;
use crate::download::process::CancelToken;
use crate::download::tools::Tools;
use crate::error::{Error, Result};
use crate::files::{self, LibraryFolder, LibraryStatus};

/// How much a replacement file's length can differ from the original song's.
const MAX_LENGTH_DIFFERENCE_MS: i64 = 2000;

/// Set once songs from older versions of Hush have been renamed.
const RENAMED_SETTING: &str = "files_named_after_titles";

pub struct Library {
    pub db: Db,
    pub folder: LibraryFolder,
    pub tools: Tools,
    pub art_dir: PathBuf,
    /// Only one thread may change existing MP3s at a time.
    changing_files: Mutex<()>,
    /// Only one thread measures loudness at a time.
    measuring: Mutex<()>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryTrack {
    #[serde(flatten)]
    track: Track,
    missing: bool,
}

#[derive(Serialize)]
pub struct LibraryView {
    folder: LibraryStatus,
    tracks: Vec<LibraryTrack>,
}

impl Library {
    pub fn new(db: Db, folder: LibraryFolder, tools: Tools, data_dir: &Path) -> Self {
        Self {
            db,
            folder,
            tools,
            art_dir: data_dir.join("art"),
            changing_files: Mutex::new(()),
            measuring: Mutex::new(()),
        }
    }

    /// The small cover image shown in the app. `track_id` must be a valid ID.
    pub fn art_path(&self, track_id: &str) -> PathBuf {
        self.art_dir.join(format!("{track_id}.jpg"))
    }

    pub fn view(&self) -> Result<LibraryView> {
        let tracks = self.db.tracks()?;
        let mut folder = self.folder.status();
        let mut names = None;
        if let LibraryStatus::Ready(path) = &folder {
            match files::existing_names(path) {
                Ok(found) => names = Some(found),
                // The drive may have been disconnected after the status check.
                Err(_) => folder = LibraryStatus::Unavailable(path.clone()),
            }
        }
        let tracks = tracks
            .into_iter()
            .map(|track| LibraryTrack {
                // If the whole folder is unavailable, the UI shows one error instead of
                // marking every song as missing.
                missing: names
                    .as_ref()
                    .is_some_and(|names| !names.contains(&track.filename.to_lowercase())),
                track,
            })
            .collect();
        Ok(LibraryView { folder, tracks })
    }

    /// Returns a song's MP3 path if the file is available.
    pub fn track_file(&self, track_id: &str) -> Result<(Track, PathBuf)> {
        let track = self.db.track(track_id)?;
        let path = self.folder.get()?.join(&track.filename);
        if !path.is_file() {
            return Err(Error::msg(format!(
                "The MP3 for “{}” is missing. Use “Find file” to choose it again.",
                track.title
            )));
        }
        Ok((track, path))
    }

    pub fn edit(&self, track_id: &str, title: &str, artist: &str) -> Result<()> {
        self.db.edit_track(track_id, title, artist)?;
        // The edit is already saved. If the MP3 can't be updated yet, Hush tries again later.
        self.save_pending_tags();
        Ok(())
    }

    /// Updates the tags and filenames of edited songs. Files that can't be changed now, such as
    /// missing ones, are left for next time. Returns true if any files were renamed.
    pub fn save_pending_tags(&self) -> bool {
        let _guard = self.lock_files();
        let tracks = match self.db.tracks_with_dirty_tags() {
            Ok(tracks) if !tracks.is_empty() => tracks,
            Ok(_) => return false,
            Err(error) => {
                crate::log::log!("couldn't check for unsaved tags: {error}");
                return false;
            }
        };
        let Ok(folder) = self.folder.get() else {
            return false;
        };
        let mut any_renamed = false;
        for track in tracks {
            let saved = self.rename_to_match(&folder, &track).and_then(|renamed| {
                any_renamed |= renamed.is_some();
                let filename = renamed.as_deref().unwrap_or(&track.filename);
                self.save_tags(&folder, &track, filename)
            });
            if let Err(error) = saved {
                crate::log::log!("will save changes to {} later: {error}", track.id);
            }
        }
        any_renamed
    }

    /// Older versions of Hush put the artist and an ID in filenames. This renames those files
    /// after their songs, once. Returns true if any files were renamed.
    pub fn rename_old_files(&self) -> Result<bool> {
        let _guard = self.lock_files();
        if self.db.setting(RENAMED_SETTING)?.is_some() {
            return Ok(false);
        }
        let folder = self.folder.get()?;
        let (mut renamed, mut failed) = (0, 0);
        // Oldest first, so the first song with a title gets the name without a number.
        for track in self.db.tracks()?.iter().rev() {
            match self.rename_to_match(&folder, track) {
                Ok(Some(_)) => renamed += 1,
                Ok(None) => {}
                Err(error) => {
                    crate::log::log!("didn't rename {}: {error}", track.filename);
                    // Missing files can't be renamed, so they aren't tried again.
                    if folder.join(&track.filename).exists() {
                        failed += 1;
                    }
                }
            }
        }
        if failed == 0 {
            self.db.set_setting(RENAMED_SETTING, "1")?;
        }
        crate::log::log!("renamed {renamed} songs after their titles");
        Ok(renamed > 0)
    }

    /// Renames an edited song's MP3 to match its title. Returns the new filename if it changed.
    fn rename_to_match(&self, folder: &Path, track: &Track) -> Result<Option<String>> {
        let from = folder.join(&track.filename);
        if !from.exists() {
            return self.finish_rename(folder, track);
        }
        let filename = self.free_filename(folder, &track.title, Some(track))?;
        if filename == track.filename {
            return Ok(None);
        }
        let to = folder.join(&filename);
        files::move_new(&from, &to)?;
        if let Err(error) = self.db.file_renamed(&track.id, &filename) {
            // Otherwise, the song would appear to be missing.
            let _ = files::move_new(&to, &from);
            return Err(error.into());
        }
        Ok(Some(filename))
    }

    /// Finds the MP3 if Hush stopped after renaming it but before saving its new name. Renaming
    /// doesn't change a file's size, so the size shows whether it's the same one.
    fn finish_rename(&self, folder: &Path, track: &Track) -> Result<Option<String>> {
        let taken = self.taken_filenames(Some(track))?;
        for number in 1.. {
            let filename = track_filename(&track.title, number);
            let used = taken.contains(&filename.to_lowercase());
            match folder.join(&filename).metadata() {
                Ok(file) if !used && file.is_file() && file.len() as i64 == track.size => {
                    self.db.file_renamed(&track.id, &filename)?;
                    return Ok(Some(filename));
                }
                Err(_) if !used => break,
                _ => {}
            }
        }
        Err(Error::msg("its MP3 is missing"))
    }

    /// Prevents other threads from renaming or adding MP3s until the guard is dropped.
    pub fn lock_files(&self) -> MutexGuard<'_, ()> {
        self.changing_files
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Returns a filename for `title` that no other song or file has. `current` is the song
    /// being renamed, if any. Call `lock_files` first, and keep the guard until the name is used.
    pub fn free_filename(
        &self,
        folder: &Path,
        title: &str,
        current: Option<&Track>,
    ) -> Result<String> {
        let taken = self.taken_filenames(current)?;
        let current = current.map(|track| track.filename.to_lowercase());
        let mut number = 1;
        loop {
            let filename = track_filename(title, number);
            let lower = filename.to_lowercase();
            let is_current = current.as_ref() == Some(&lower);
            if !taken.contains(&lower) && (is_current || !folder.join(&filename).exists()) {
                return Ok(filename);
            }
            number += 1;
        }
    }

    /// Lowercase filenames of all songs except `current`, including missing songs and downloads
    /// that are still being added.
    fn taken_filenames(&self, current: Option<&Track>) -> Result<HashSet<String>> {
        let songs = self.db.tracks()?.into_iter();
        let songs = songs.filter(|track| current.is_none_or(|current| current.id != track.id));
        let downloads = self.db.finalizing_jobs()?.into_iter();
        Ok(songs
            .map(|track| track.filename)
            .chain(downloads.map(|(_, track)| track.filename))
            .map(|filename| filename.to_lowercase())
            .collect())
    }

    /// Changes a copy, checks it, then replaces the original.
    fn save_tags(&self, folder: &Path, track: &Track, filename: &str) -> Result<()> {
        let path = folder.join(filename);
        let copy = files::temp_file(folder, "edit", &track.id)?;
        let result = (|| {
            std::fs::copy(&path, &copy)?;
            media::write_tags(&copy, &track.title, &track.artist, None, None)?;
            media::check_mp3(&self.tools, &copy, &CancelToken::default())?;
            sync(&copy)?;
            let size = copy.metadata()?.len() as i64;
            std::fs::rename(&copy, &path)?;
            self.db.tags_saved(&track.id, track.revision, size)?;
            Ok(())
        })();
        let _ = files::remove_file_if_present(&copy);
        result
    }

    /// Measures songs that haven't been measured yet, so they can be played at a similar volume.
    /// This takes about a second per song, so it needs its own thread.
    pub fn measure_new_songs(&self) {
        let _guard = self
            .measuring
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        // Songs that fail are skipped until next time.
        let mut skipped = HashSet::new();
        let mut measured = 0;
        // Checks again after each song, because songs can be added or deleted in between.
        while let Some(id) = self.next_unmeasured(&skipped) {
            let result = self.track_file(&id).and_then(|(_, path)| {
                let (loudness, peak) =
                    media::measure_loudness(&self.tools, &path, &CancelToken::default())?;
                Ok(self.db.set_loudness(&id, loudness, peak)?)
            });
            match result {
                Ok(()) => measured += 1,
                Err(error) => {
                    crate::log::log!("didn't measure {id}: {error}");
                    skipped.insert(id);
                }
            }
        }
        if measured > 0 {
            crate::log::log!("measured the loudness of {measured} songs");
        }
    }

    fn next_unmeasured(&self, skipped: &HashSet<String>) -> Option<String> {
        let tracks = self.db.tracks_without_loudness().ok()?;
        let mut ids = tracks.into_iter().map(|track| track.id);
        ids.find(|id| !skipped.contains(id))
    }

    /// Adds MP3s in the library folder that aren't songs yet, such as songs whose library data
    /// was lost. Files are never changed, moved or renamed. Returns how many were added.
    pub fn import_new_files(&self) -> Result<usize> {
        let _guard = self.lock_files();
        let folder = self.folder.get()?;
        let known: HashSet<String> = self
            .db
            .tracks()?
            .into_iter()
            .map(|t| t.filename.to_lowercase())
            .collect();
        let mut added = 0;
        for entry in std::fs::read_dir(&folder)? {
            let entry = entry?;
            let Some(filename) = entry.file_name().to_str().map(str::to_string) else {
                continue;
            };
            let is_mp3 = Path::new(&filename)
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("mp3"));
            if !is_mp3 || filename.starts_with('.') || known.contains(&filename.to_lowercase()) {
                continue;
            }
            if !entry.file_type()?.is_file() {
                continue;
            }
            match self.import_file(&folder, &filename) {
                Ok(true) => added += 1,
                Ok(false) => {}
                Err(error) => crate::log::log!("didn't add {filename}: {error}"),
            }
        }
        if added > 0 {
            crate::log::log!("added {added} MP3s that were already in the library folder");
        }
        Ok(added)
    }

    fn import_file(&self, folder: &Path, filename: &str) -> Result<bool> {
        let path = folder.join(filename);
        let duration_ms = media::check_mp3(&self.tools, &path, &CancelToken::default())?;
        let size = path.metadata()?.len() as i64;
        let tags = media::read_tags(&path);
        let (guessed_artist, guessed_title) = names_from_filename(filename);
        let has_tags = !tags.title.trim().is_empty();
        let (title, artist) = if has_tags {
            (tags.title, tags.artist)
        } else {
            (guessed_title, guessed_artist)
        };
        let youtube_id = tags
            .source_url
            .and_then(|url| hush_core::youtube::parse_video_id(&url).ok());
        let id = uuid::Uuid::new_v4().to_string();
        if let Some(cover) = tags.cover {
            // A song without artwork is better than one that isn't added.
            if let Err(error) = self.save_small_art(folder, &id, &cover) {
                crate::log::log!("no artwork for {filename}: {error}");
            }
        }
        let track = NewTrack {
            id: id.clone(),
            title,
            artist,
            duration_ms,
            filename: filename.to_string(),
            size,
        };
        let added = self.db.import_track(&track, youtube_id.as_deref());
        if !matches!(added, Ok(true)) {
            let _ = files::remove_file_if_present(&self.art_path(&id));
        }
        Ok(added?)
    }

    fn save_small_art(&self, folder: &Path, track_id: &str, cover: &[u8]) -> Result<()> {
        let original = files::temp_file(folder, "art", track_id)?.with_extension("img");
        let large = original.with_extension("jpg");
        let result = (|| {
            std::fs::write(&original, cover)?;
            std::fs::create_dir_all(&self.art_dir)?;
            media::make_artwork(
                &self.tools,
                &original,
                &large,
                &self.art_path(track_id),
                &CancelToken::default(),
            )
        })();
        let _ = files::remove_file_if_present(&original);
        let _ = files::remove_file_if_present(&large);
        result
    }

    /// Permanently deletes a song and its MP3. If the MP3 can't be deleted, the song stays in
    /// the library. The player must not be using the file.
    pub fn delete(&self, track_id: &str) -> Result<()> {
        let _guard = self.lock_files();
        let track = self.db.track(track_id)?;
        let folder = self.folder.get()?;
        files::remove_file_if_present(&folder.join(&track.filename))?;
        self.db.delete_track(track_id)?;
        let _ = files::remove_file_if_present(&self.art_path(track_id));
        Ok(())
    }

    /// Restores a missing MP3 by copying `chosen` to its original filename. `chosen` isn't
    /// changed.
    pub fn restore_file(&self, track_id: &str, chosen: &Path) -> Result<()> {
        let _guard = self.lock_files();
        let track = self.db.track(track_id)?;
        let folder = self.folder.get()?;
        let destination = folder.join(&track.filename);
        if destination.exists() {
            return Err(Error::msg("This song's MP3 is already in your library."));
        }
        let copy = files::temp_file(&folder, "find", &track.id)?;
        let result = (|| {
            std::fs::copy(chosen, &copy)?;
            // Copying a read-only file also makes the copy read-only.
            let mut permissions = copy.metadata()?.permissions();
            #[allow(clippy::permissions_set_readonly_false)] // Only affects Unix.
            permissions.set_readonly(false);
            std::fs::set_permissions(&copy, permissions)?;

            let length = media::check_mp3(&self.tools, &copy, &CancelToken::default())?;
            if (length - track.duration_ms).abs() > MAX_LENGTH_DIFFERENCE_MS {
                return Err(Error::msg(
                    "That MP3's length doesn't match this song. Choose the original file.",
                ));
            }
            sync(&copy)?;
            let size = copy.metadata()?.len() as i64;
            files::move_new(&copy, &destination)?;
            self.db.file_restored(&track.id, size)?;
            Ok(())
        })();
        let _ = files::remove_file_if_present(&copy);
        result
    }
}

/// Guesses the artist and title from names like "Artist - Title [a1b2c3d4].mp3".
fn names_from_filename(filename: &str) -> (String, String) {
    let stem = Path::new(filename)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let stem = match stem.rsplit_once(" [") {
        Some((name, id))
            if id.len() == 9
                && id.ends_with(']')
                && id[..8].chars().all(|c| c.is_ascii_hexdigit()) =>
        {
            name.to_string()
        }
        _ => stem,
    };
    match stem.split_once(" - ") {
        Some((artist, title)) if !artist.trim().is_empty() && !title.trim().is_empty() => {
            (artist.trim().to_string(), title.trim().to_string())
        }
        _ => (String::new(), stem.trim().to_string()),
    }
}

fn sync(path: &Path) -> Result<()> {
    let file = std::fs::OpenOptions::new().write(true).open(path)?;
    Ok(file.sync_all()?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::download::process;
    use crate::download::tools::tests::fake_tools;
    use hush_core::jobs::NewTrack;
    use lofty::prelude::*;

    struct Setup {
        dir: tempfile::TempDir,
        library: Library,
        mp3: PathBuf,
    }

    /// A library with one two-second song, "t1".
    fn setup() -> Setup {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        let tools = fake_tools(&data);
        let db = Db::open_in_memory().unwrap();
        let folder_path = dir.path().join("Library");
        let folder = LibraryFolder::load(&db, Some(folder_path.clone())).unwrap();
        let library = Library::new(db, folder, tools, &data);

        let mp3 = folder_path.join("Song [t1].mp3");
        make_mp3(&library, 2, &mp3);
        let job = library.db.enqueue("video000001").unwrap();
        library.db.claim_next_job().unwrap();
        let track = NewTrack {
            id: "t1".into(),
            title: "Song".into(),
            artist: String::new(),
            duration_ms: 2000,
            filename: "Song [t1].mp3".into(),
            size: 1,
        };
        library.db.begin_finalizing(&job, &track).unwrap();
        library.db.finish_job(&job).unwrap();
        Setup { dir, library, mp3 }
    }

    fn make_mp3(library: &Library, seconds: u32, path: &Path) {
        let mut ffmpeg = std::process::Command::new(library.tools.path("ffmpeg"));
        ffmpeg
            .args(["-v", "error", "-f", "lavfi", "-i"])
            .arg(format!("sine=duration={seconds}"));
        process::output(ffmpeg.arg(path), &CancelToken::default()).unwrap();
    }

    fn title(path: &Path) -> Option<String> {
        let file = lofty::read_from_path(path).unwrap();
        let tag = file.primary_tag()?;
        tag.title().map(|t| t.into_owned())
    }

    fn missing(library: &Library) -> bool {
        library.view().unwrap().tracks[0].missing
    }

    #[test]
    fn edits_update_the_mp3() {
        let s = setup();
        s.library.edit("t1", "새 제목", "Artist").unwrap();
        let (track, path) = s.library.track_file("t1").unwrap();
        assert_eq!(track.filename, "새 제목.mp3");
        assert!(!s.mp3.exists(), "the file is renamed, not copied");
        assert_eq!(title(&path).as_deref(), Some("새 제목"));
        assert!(s.library.db.tracks_with_dirty_tags().unwrap().is_empty());
        assert_eq!(path.metadata().unwrap().len() as i64, track.size);
        assert_eq!(s.library.import_new_files().unwrap(), 0);
    }

    #[test]
    fn a_song_can_be_renamed_while_its_file_is_open() {
        let s = setup();
        // The player keeps the current song's file open.
        let mut playing = std::fs::File::open(&s.mp3).unwrap();
        s.library.edit("t1", "While playing", "").unwrap();
        let (track, path) = s.library.track_file("t1").unwrap();
        assert_eq!(track.filename, "While playing.mp3");
        assert_eq!(title(&path).as_deref(), Some("While playing"));
        let mut rest = Vec::new();
        std::io::Read::read_to_end(&mut playing, &mut rest).unwrap();
        assert!(!rest.is_empty(), "the player can still read the song");
    }

    #[test]
    fn changing_only_capital_letters_renames_the_file() {
        let s = setup();
        s.library.edit("t1", "Song", "").unwrap();
        s.library.edit("t1", "SONG", "").unwrap();
        let names: Vec<_> = std::fs::read_dir(s.dir.path().join("Library"))
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .filter(|n| n.ends_with(".mp3"))
            .collect();
        assert_eq!(names, ["SONG.mp3"]);
        assert_eq!(s.library.db.track("t1").unwrap().filename, "SONG.mp3");
    }

    #[test]
    fn renaming_never_replaces_another_file() {
        let s = setup();
        let other = s.mp3.with_file_name("taken.mp3");
        std::fs::write(&other, "mine").unwrap();
        s.library.edit("t1", "Taken", "").unwrap();
        assert_eq!(std::fs::read_to_string(&other).unwrap(), "mine");
        let (track, path) = s.library.track_file("t1").unwrap();
        assert_eq!(track.filename, "Taken (2).mp3");
        assert_eq!(title(&path).as_deref(), Some("Taken"));

        // Changing only the artist keeps the number.
        s.library.edit("t1", "Taken", "Someone").unwrap();
        assert_eq!(s.library.db.track("t1").unwrap().filename, "Taken (2).mp3");
    }

    #[test]
    fn songs_are_measured_once_and_again_after_being_replaced() {
        let s = setup();
        s.library.measure_new_songs();
        let track = s.library.db.track("t1").unwrap();
        // ffmpeg's test tone has a peak of 1/8, which is -18 dB.
        assert!((track.peak.unwrap() + 18.0).abs() < 1.0, "{track:?}");
        assert!(
            (-24.0..-16.0).contains(&track.loudness.unwrap()),
            "{track:?}"
        );
        assert!(s.library.db.tracks_without_loudness().unwrap().is_empty());

        let elsewhere = s.dir.path().join("moved.mp3");
        std::fs::rename(&s.mp3, &elsewhere).unwrap();
        s.library.restore_file("t1", &elsewhere).unwrap();
        assert_eq!(s.library.db.tracks_without_loudness().unwrap().len(), 1);

        // Must finish even though this song can't be measured.
        std::fs::remove_file(&s.mp3).unwrap();
        s.library.measure_new_songs();
        assert_eq!(s.library.db.tracks_without_loudness().unwrap().len(), 1);
    }

    #[test]
    fn old_files_are_renamed_once() {
        let s = setup();
        let folder = s.dir.path().join("Library");
        let second = folder.join("Artist - Song [0123abcd].mp3");
        make_mp3(&s.library, 1, &second);
        media::write_tags(&second, "Song", "Artist", None, None).unwrap();
        s.library.import_new_files().unwrap();
        let before = std::fs::read(&s.mp3).unwrap();

        assert!(s.library.rename_old_files().unwrap());
        let first = s.library.track_file("t1").unwrap().1;
        assert_eq!(first, folder.join("Song.mp3"));
        assert_eq!(std::fs::read(&first).unwrap(), before);
        assert!(folder.join("Song (2).mp3").is_file());
        assert!(!second.exists() && !s.mp3.exists());
        assert_eq!(s.library.import_new_files().unwrap(), 0);
        assert!(s.library.view().unwrap().tracks.iter().all(|t| !t.missing));

        // Files the user adds later keep the names they chose.
        let mine = folder.join("my own name.mp3");
        make_mp3(&s.library, 1, &mine);
        media::write_tags(&mine, "Different", "", None, None).unwrap();
        s.library.import_new_files().unwrap();
        assert!(!s.library.rename_old_files().unwrap());
        assert!(mine.is_file());
    }

    #[test]
    fn a_missing_song_keeps_its_filename_reserved() {
        let s = setup();
        s.library.edit("t1", "Same", "").unwrap();
        let (track, path) = s.library.track_file("t1").unwrap();
        std::fs::remove_file(path).unwrap();
        let folder = s.dir.path().join("Library");
        let free = |current| s.library.free_filename(&folder, "same", current).unwrap();
        assert_eq!(free(None), "same (2).mp3");
        assert_eq!(free(Some(&track)), "same.mp3");
    }

    #[test]
    fn an_interrupted_rename_is_finished_later() {
        let s = setup();
        s.library.edit("t1", "Old", "").unwrap();
        let (_, old) = s.library.track_file("t1").unwrap();
        s.library.db.edit_track("t1", "New", "").unwrap();
        // Another file has the first name, so this song got the second one.
        std::fs::write(old.with_file_name("New.mp3"), "mine").unwrap();
        let renamed = old.with_file_name("New (2).mp3");
        std::fs::rename(&old, &renamed).unwrap();
        assert!(missing(&s.library));

        assert!(s.library.save_pending_tags());
        assert!(!missing(&s.library));
        assert_eq!(title(&renamed).as_deref(), Some("New"));
        assert_eq!(s.library.import_new_files().unwrap(), 0);
    }

    #[test]
    fn edits_wait_until_the_file_is_available() {
        let s = setup();
        let elsewhere = s.dir.path().join("moved.mp3");
        std::fs::rename(&s.mp3, &elsewhere).unwrap();
        s.library.edit("t1", "Later", "").unwrap();
        assert_eq!(s.library.db.track("t1").unwrap().title, "Later");

        std::fs::rename(&elsewhere, &s.mp3).unwrap();
        assert!(s.library.save_pending_tags());
        let (_, path) = s.library.track_file("t1").unwrap();
        assert_eq!(title(&path).as_deref(), Some("Later"));
    }

    #[test]
    fn missing_files_can_be_found_again() {
        let s = setup();
        assert!(!missing(&s.library));
        let elsewhere = s.dir.path().join("renamed by me.mp3");
        std::fs::rename(&s.mp3, &elsewhere).unwrap();
        assert!(missing(&s.library));
        assert!(s.library.track_file("t1").is_err());

        let wrong = s.dir.path().join("wrong.mp3");
        make_mp3(&s.library, 9, &wrong);
        assert!(s.library.restore_file("t1", &wrong).is_err());
        assert!(!s.mp3.exists());

        s.library.restore_file("t1", &elsewhere).unwrap();
        assert!(s.library.track_file("t1").is_ok());
        assert!(elsewhere.is_file(), "the chosen file must be kept");
        assert!(
            s.library.restore_file("t1", &elsewhere).is_err(),
            "an existing file must never be replaced"
        );
    }

    #[test]
    fn an_unavailable_folder_does_not_change_any_songs() {
        let s = setup();
        let folder = s.dir.path().join("Library");
        std::fs::rename(&folder, s.dir.path().join("Offline")).unwrap();
        let view = s.library.view().unwrap();
        assert_eq!(view.folder, LibraryStatus::Unavailable(folder));
        assert!(!view.tracks[0].missing);
        assert!(s.library.delete("t1").is_err());
        assert!(s.library.db.track("t1").is_ok());
    }

    #[test]
    fn mp3s_already_in_the_folder_are_added_once() {
        let s = setup();
        let folder = s.dir.path().join("Library");
        let found = folder.join("Some Artist - A Song [0123abcd].mp3");
        make_mp3(&s.library, 3, &found);
        media::write_tags(
            &found,
            "Tagged title",
            "",
            None,
            Some("https://www.youtube.com/watch?v=video000009"),
        )
        .unwrap();
        let untagged = folder.join("Other - Name [0123abcd].mp3");
        make_mp3(&s.library, 1, &untagged);
        let before = std::fs::read(&found).unwrap();
        std::fs::write(folder.join("broken.mp3"), "not audio").unwrap();
        std::fs::write(folder.join("notes.txt"), "keep me").unwrap();

        assert_eq!(s.library.import_new_files().unwrap(), 2);
        assert_eq!(
            s.library.import_new_files().unwrap(),
            0,
            "files are only added once"
        );
        assert_eq!(
            std::fs::read(&found).unwrap(),
            before,
            "files aren't changed"
        );
        assert!(folder.join("broken.mp3").exists() && folder.join("notes.txt").exists());

        let tracks = s.library.db.tracks().unwrap();
        let by_file = |name: &str| tracks.iter().find(|t| t.filename == name).unwrap();
        let tagged = by_file("Some Artist - A Song [0123abcd].mp3");
        assert_eq!(
            (tagged.title.as_str(), tagged.artist.as_str()),
            ("Tagged title", "")
        );
        assert_eq!(tagged.youtube_id, "video000009");
        assert!((2900..3200).contains(&tagged.duration_ms));
        let guessed = by_file("Other - Name [0123abcd].mp3");
        assert_eq!(
            (guessed.title.as_str(), guessed.artist.as_str()),
            ("Name", "Other")
        );
        assert_eq!(tracks.len(), 3);
    }

    #[test]
    fn names_come_from_hush_filenames() {
        let names = |f: &str| names_from_filename(f);
        assert_eq!(
            names("A - B - C [a1b2c3d4].mp3"),
            ("A".into(), "B - C".into())
        );
        assert_eq!(
            names("Just a title.mp3"),
            ("".into(), "Just a title".into())
        );
        assert_eq!(names("Song [live].mp3"), ("".into(), "Song [live]".into()));
    }

    #[test]
    fn deleting_removes_only_that_song() {
        let s = setup();
        let other = s.mp3.with_file_name("other.mp3");
        std::fs::write(&other, "mine").unwrap();
        s.library.delete("t1").unwrap();
        assert!(!s.mp3.exists() && other.exists());
        assert!(s.library.db.tracks().unwrap().is_empty());
    }
}
