//! Finds the bundled tools and manages the copy of yt-dlp that can be updated.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, PoisonError};

use hush_core::Db;

use super::process::{self, CancelToken};
use crate::error::{Error, Result};

/// The Hush version that last checked the working copy of yt-dlp.
const CHECKED_SETTING: &str = "ytdlp_checked_by";

pub struct Tools {
    /// Contains deno, ffmpeg, ffprobe and the original yt-dlp. Tauri puts them next to the app.
    bundled: PathBuf,
    /// Hush's own copy of yt-dlp, which can be updated without changing the installed app.
    working_ytdlp: PathBuf,
    pub cache: PathBuf,
    preparing: Mutex<()>,
}

impl Tools {
    pub fn new(bundled: PathBuf, data_dir: &Path) -> Self {
        Self {
            bundled,
            working_ytdlp: data_dir.join("tools").join("yt-dlp.exe"),
            cache: data_dir.join("yt-dlp-cache"),
            preparing: Mutex::new(()),
        }
    }

    pub fn dir(&self) -> &Path {
        &self.bundled
    }

    pub fn path(&self, name: &str) -> PathBuf {
        self.bundled.join(format!("{name}.exe"))
    }

    /// Returns the working copy of yt-dlp. Creates it on first use, and replaces it if a Hush
    /// update includes a newer version.
    pub fn ytdlp(&self, db: &Db) -> Result<PathBuf> {
        let _guard = self
            .preparing
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let checked = db.setting(CHECKED_SETTING)?;
        if self.working_ytdlp.is_file() && checked.as_deref() == Some(hush_core::version()) {
            return Ok(self.working_ytdlp.clone());
        }

        let bundled = self.path("yt-dlp");
        // Versions are dates, such as 2026.11.23, so they can be compared as text. If the
        // working copy is broken, it has no version and is replaced.
        let working_version = version(&self.working_ytdlp).unwrap_or_default();
        if version(&bundled)? > working_version {
            copy_safely(&bundled, &self.working_ytdlp)?;
        }
        db.set_setting(CHECKED_SETTING, hush_core::version())?;
        Ok(self.working_ytdlp.clone())
    }

    /// Runs yt-dlp's official updater and returns the resulting version. If the new copy
    /// doesn't work, the previous one is restored. No downloads may be running.
    pub fn update_ytdlp(&self, db: &Db) -> Result<String> {
        let exe = self.ytdlp(db)?;
        let backup = exe.with_file_name("yt-dlp.previous.exe");
        copy_safely(&exe, &backup)?;

        let updated = process::output(
            Command::new(&exe).args(["--ignore-config", "--no-plugin-dirs", "--update"]),
            &CancelToken::default(),
        );
        match (updated, version(&exe)) {
            (Ok(_), Ok(version)) => Ok(version),
            // The update failed, but the current copy still works.
            (Err(error), Ok(_)) => Err(Error::msg(format!(
                "The downloader couldn't be updated, so Hush kept the current version. {error}"
            ))),
            (_, Err(_)) => {
                copy_safely(&backup, &exe)?;
                Err(Error::msg(
                    "The updated downloader didn't work, so Hush restored the previous version.",
                ))
            }
        }
    }
}

fn version(exe: &Path) -> Result<String> {
    let text = process::output(
        Command::new(exe).args(["--ignore-config", "--no-plugin-dirs", "--version"]),
        &CancelToken::default(),
    )?;
    let version = text.lines().next().unwrap_or_default().trim();
    if version.starts_with(|c: char| c.is_ascii_digit()) {
        Ok(version.to_string())
    } else {
        Err(Error::msg("The downloader returned an unexpected version."))
    }
}

/// Replaces `to` only after the whole file has been copied.
fn copy_safely(from: &Path, to: &Path) -> Result<()> {
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let partial = to.with_extension("partial");
    std::fs::copy(from, &partial)?;
    std::fs::rename(&partial, to)?;
    Ok(())
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// The real ffmpeg and ffprobe, which the Tauri build copies here, with a fake yt-dlp.
    pub fn fake_tools(data_dir: &Path) -> Tools {
        let target = Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/debug");
        let target = target.canonicalize().unwrap();
        let tools = Tools::new(target.clone(), data_dir);
        copy_safely(
            &target.join("examples").join("fake_ytdlp.exe"),
            &tools.working_ytdlp,
        )
        .unwrap();
        tools
    }

    #[test]
    fn a_broken_working_copy_is_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let bundled = dir.path().join("app");
        let data = dir.path().join("data");
        let fake = fake_tools(&data).working_ytdlp;
        copy_safely(&fake, &bundled.join("yt-dlp.exe")).unwrap();
        std::fs::write(&fake, "not a program").unwrap();

        let db = Db::open_in_memory().unwrap();
        let exe = Tools::new(bundled, &data).ytdlp(&db).unwrap();
        assert_eq!(version(&exe).unwrap(), "2000.01.01");
    }

    #[test]
    fn a_bad_update_is_undone() {
        let dir = tempfile::tempdir().unwrap();
        let tools = fake_tools(dir.path());
        let db = Db::open_in_memory().unwrap();
        db.set_setting(CHECKED_SETTING, hush_core::version())
            .unwrap();
        // The fake updater marks itself as broken, which makes its version check fail.
        let error = tools.update_ytdlp(&db).unwrap_err().to_string();
        assert!(error.contains("restored"), "{error}");
    }
}
