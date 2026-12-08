//! Writes problems to hush.log in the app data folder, so they can be checked later. The
//! release app has no console, so `eprintln!` alone would lose them.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

/// The log starts again once it reaches this size. The previous one is kept as hush.log.old.
const MAX_BYTES: u64 = 1024 * 1024;

static FILE: OnceLock<Mutex<File>> = OnceLock::new();

pub fn init(data_dir: &Path) {
    let path = data_dir.join("hush.log");
    if path.metadata().is_ok_and(|m| m.len() > MAX_BYTES) {
        let _ = std::fs::rename(&path, data_dir.join("hush.log.old"));
    }
    if let Ok(file) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = FILE.set(Mutex::new(file));
    }
}

pub fn write(message: &str) {
    eprintln!("[hush] {message}");
    let Some(file) = FILE.get() else { return };
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let mut file = file.lock().unwrap_or_else(PoisonError::into_inner);
    // One line per message, so a message can't pretend to be a separate entry.
    let message = message.replace(['\r', '\n'], " ");
    let _ = writeln!(file, "{seconds} {message}");
}

/// Logs a problem: `log!("couldn't do something: {error}")`.
macro_rules! log {
    ($($arg:tt)*) => {
        $crate::log::write(&format!($($arg)*))
    };
}
pub(crate) use log;
