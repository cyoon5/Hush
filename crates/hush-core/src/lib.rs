//! Library logic for Hush. This crate must not depend on Tauri.

pub mod db;
pub mod filenames;
pub mod jobs;
pub mod library;
pub mod playlists;
pub mod queue;
pub mod youtube;

pub use db::Db;

/// The Hush version shown in the app.
pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// Messages are shown to the user as they are.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Library database error: {0}")]
    Database(#[from] rusqlite::Error),
    #[error("This library was created by a newer version of Hush. Update Hush to open it.")]
    NewerDatabase,
    #[error("That item no longer exists.")]
    NotFound,
    #[error("{0}")]
    Invalid(String),
}

impl Error {
    pub(crate) fn invalid(message: impl Into<String>) -> Self {
        Self::Invalid(message.into())
    }
}

pub type Result<T> = std::result::Result<T, Error>;

pub(crate) fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

/// Trims a name, replaces control characters and limits its length.
pub(crate) fn clean_text(text: &str, max_chars: usize) -> String {
    let spaced: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let joined = spaced.split_whitespace().collect::<Vec<_>>().join(" ");
    joined
        .chars()
        .take(max_chars)
        .collect::<String>()
        .trim_end()
        .to_string()
}
