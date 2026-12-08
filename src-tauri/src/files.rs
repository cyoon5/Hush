//! Library folder and file handling. Hush only changes files that it created.

use std::collections::HashSet;
use std::ffi::OsStr;
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::{PoisonError, RwLock};

use hush_core::Db;
use serde::Serialize;
use windows_sys::Win32::Storage::FileSystem::{MoveFileExW, MOVEFILE_WRITE_THROUGH};

use crate::error::{Error, Result};

const LIBRARY_SETTING: &str = "library_dir";
const WORK_FOLDER: &str = ".hush-tmp";

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", tag = "state", content = "path")]
pub enum LibraryStatus {
    Ready(PathBuf),
    /// No folder has been chosen because the default one is in OneDrive.
    NeedsFolder,
    /// The folder or its drive is missing.
    Unavailable(PathBuf),
}

pub struct LibraryFolder(RwLock<Option<PathBuf>>);

impl LibraryFolder {
    /// Uses the saved folder. On the first run, uses `default` unless it is in OneDrive.
    pub fn load(db: &Db, default: Option<PathBuf>) -> Result<Self> {
        let folder = match db.setting(LIBRARY_SETTING)? {
            Some(saved) => {
                let saved = PathBuf::from(saved);
                // Never replace a missing folder that should contain songs.
                if !saved.is_dir() && db.track_count()? == 0 && !db.has_unfinished_jobs()? {
                    let _ = std::fs::create_dir_all(&saved);
                }
                Some(saved)
            }
            None => match default {
                Some(folder) if !is_in_onedrive(&folder) => {
                    std::fs::create_dir_all(&folder)?;
                    save(db, &folder)?;
                    Some(folder)
                }
                _ => None,
            },
        };
        Ok(Self(RwLock::new(folder)))
    }

    pub fn status(&self) -> LibraryStatus {
        let folder = self.0.read().unwrap_or_else(PoisonError::into_inner);
        match folder.as_ref() {
            None => LibraryStatus::NeedsFolder,
            Some(path) if path.is_dir() => LibraryStatus::Ready(path.clone()),
            Some(path) => LibraryStatus::Unavailable(path.clone()),
        }
    }

    /// Returns the folder only if it can be used right now.
    pub fn get(&self) -> Result<PathBuf> {
        match self.status() {
            LibraryStatus::Ready(path) => Ok(path),
            LibraryStatus::NeedsFolder => Err(Error::msg("Choose a music folder first.")),
            LibraryStatus::Unavailable(path) => Err(Error::msg(format!(
                "Hush can't find your music folder: {}. If it's on another drive, connect it.",
                path.display()
            ))),
        }
    }

    /// Changes the folder. This is only allowed while the library is empty.
    pub fn choose(&self, db: &Db, folder: PathBuf) -> Result<()> {
        if db.track_count()? > 0 || db.has_unfinished_jobs()? {
            return Err(Error::msg(
                "You can only change the music folder while your library and downloads are empty.",
            ));
        }
        if is_in_onedrive(&folder) {
            return Err(Error::msg(
                "That folder is in OneDrive, which could upload your music. Choose another folder.",
            ));
        }
        if !folder.is_dir() {
            return Err(Error::msg("That folder doesn't exist."));
        }
        save(db, &folder)?;
        *self.0.write().unwrap_or_else(PoisonError::into_inner) = Some(folder);
        Ok(())
    }
}

fn save(db: &Db, folder: &Path) -> Result<()> {
    let text = folder
        .to_str()
        .ok_or_else(|| Error::msg("Hush can't use that folder's name."))?;
    Ok(db.set_setting(LIBRARY_SETTING, text)?)
}

fn is_in_onedrive(path: &Path) -> bool {
    let lower = |p: &Path| -> Vec<String> {
        p.components()
            .map(|c| c.as_os_str().to_string_lossy().to_lowercase())
            .collect()
    };
    let parts = lower(path);
    // OneDrive folders are named "OneDrive" or "OneDrive - Company".
    if parts
        .iter()
        .any(|part| part == "onedrive" || part.starts_with("onedrive - "))
    {
        return true;
    }
    ["OneDrive", "OneDriveConsumer", "OneDriveCommercial"]
        .iter()
        .filter_map(std::env::var_os)
        .filter(|root| !root.is_empty())
        .any(|root| parts.starts_with(&lower(Path::new(&root))))
}

/// The temporary folder for one download. It is on the same drive as the library so that
/// finished files can be moved instead of copied.
pub fn work_dir(library: &Path, job_id: &str) -> PathBuf {
    library.join(WORK_FOLDER).join(job_id)
}

/// A temporary copy used while changing a song's file.
pub fn temp_file(library: &Path, purpose: &str, track_id: &str) -> Result<PathBuf> {
    let folder = library.join(WORK_FOLDER);
    std::fs::create_dir_all(&folder)?;
    Ok(folder.join(format!("{purpose}-{track_id}.mp3")))
}

pub fn remove_dir_if_present(path: &Path) -> io::Result<()> {
    ignore_missing(std::fs::remove_dir_all(path))
}

pub fn remove_file_if_present(path: &Path) -> io::Result<()> {
    ignore_missing(std::fs::remove_file(path))
}

fn ignore_missing(result: io::Result<()>) -> io::Result<()> {
    match result {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

/// Moves a file on the same drive. Fails if `to` already exists, unlike `std::fs::rename`.
pub fn move_new(from: &Path, to: &Path) -> io::Result<()> {
    let wide = |path: &Path| -> Vec<u16> {
        OsStr::new(path)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    };
    let (from, to) = (wide(from), wide(to));
    // SAFETY: both strings end with a null character and outlive the call.
    let moved = unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), MOVEFILE_WRITE_THROUGH) };
    if moved == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

/// Lists the library once, which is much faster than checking each song's file.
pub fn existing_names(library: &Path) -> io::Result<HashSet<String>> {
    let mut names = HashSet::new();
    for entry in std::fs::read_dir(library)? {
        names.insert(entry?.file_name().to_string_lossy().to_lowercase());
    }
    Ok(names)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moving_never_overwrites() {
        let dir = tempfile::tempdir().unwrap();
        let (from, to) = (dir.path().join("새 노래.mp3"), dir.path().join("b.mp3"));
        std::fs::write(&from, "new").unwrap();
        std::fs::write(&to, "old").unwrap();
        assert!(move_new(&from, &to).is_err());
        assert_eq!(std::fs::read_to_string(&to).unwrap(), "old");
        assert_eq!(std::fs::read_to_string(&from).unwrap(), "new");

        std::fs::remove_file(&to).unwrap();
        move_new(&from, &to).unwrap();
        assert_eq!(std::fs::read_to_string(&to).unwrap(), "new");
        assert!(!from.exists());
    }

    #[test]
    fn detects_onedrive_folders() {
        assert!(is_in_onedrive(Path::new(r"C:\Users\me\OneDrive\Music")));
        assert!(is_in_onedrive(Path::new(r"D:\onedrive - Contoso\Music")));
        assert!(!is_in_onedrive(Path::new(r"C:\Users\me\Music\Hush")));
        assert!(!is_in_onedrive(Path::new(r"C:\OneDriveBackup\Music")));
    }

    #[test]
    fn uses_the_default_folder_and_remembers_it() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open_in_memory().unwrap();
        let default = dir.path().join("Hush").join("Library");
        let folder = LibraryFolder::load(&db, Some(default.clone())).unwrap();
        assert_eq!(folder.status(), LibraryStatus::Ready(default.clone()));

        // A different default later must not move the library.
        let other = Some(dir.path().join("Other"));
        let folder = LibraryFolder::load(&db, other).unwrap();
        assert_eq!(folder.status(), LibraryStatus::Ready(default));
    }

    #[test]
    fn onedrive_folders_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let onedrive = dir.path().join("OneDrive").join("Music");
        std::fs::create_dir_all(&onedrive).unwrap();
        let db = Db::open_in_memory().unwrap();
        let folder = LibraryFolder::load(&db, Some(onedrive.clone())).unwrap();
        assert_eq!(folder.status(), LibraryStatus::NeedsFolder);
        assert!(folder.get().is_err());
        assert!(folder.choose(&db, onedrive).is_err());

        let good = dir.path().join("Music");
        std::fs::create_dir_all(&good).unwrap();
        folder.choose(&db, good.clone()).unwrap();
        assert_eq!(folder.get().unwrap(), good);
    }

    #[test]
    fn a_missing_library_is_not_recreated_or_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open_in_memory().unwrap();
        let library = dir.path().join("Library");
        LibraryFolder::load(&db, Some(library.clone())).unwrap();
        db.enqueue("video000001").unwrap();
        std::fs::remove_dir(&library).unwrap();

        let folder = LibraryFolder::load(&db, None).unwrap();
        assert_eq!(folder.status(), LibraryStatus::Unavailable(library.clone()));
        assert!(!library.exists());
        assert!(folder.choose(&db, dir.path().to_path_buf()).is_err());
    }
}
