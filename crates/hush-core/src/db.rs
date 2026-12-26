use std::path::Path;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use rusqlite::{params, Connection, OptionalExtension};

use crate::{Error, Result};

/// Add new migrations to the end. Never edit one that has been released.
const MIGRATIONS: &[&str] = &[
    include_str!("../migrations/0001_initial.sql"),
    include_str!("../migrations/0002_loudness.sql"),
];

pub struct Db(Mutex<Connection>);

impl Db {
    pub fn open(path: &Path) -> Result<Self> {
        Self::prepare(Connection::open(path)?)
    }

    pub fn open_in_memory() -> Result<Self> {
        Self::prepare(Connection::open_in_memory()?)
    }

    fn prepare(mut conn: Connection) -> Result<Self> {
        conn.busy_timeout(Duration::from_secs(5))?;
        conn.pragma_update_and_check(None, "journal_mode", "WAL", |_| Ok(()))?;
        conn.pragma_update(None, "synchronous", "FULL")?;
        conn.pragma_update(None, "foreign_keys", true)?;

        let version: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
        let version = usize::try_from(version).map_err(|_| Error::NewerDatabase)?;
        if version > MIGRATIONS.len() {
            return Err(Error::NewerDatabase);
        }
        for (index, sql) in MIGRATIONS.iter().enumerate().skip(version) {
            let tx = conn.transaction()?;
            tx.execute_batch(sql)?;
            tx.pragma_update(None, "user_version", (index + 1) as i64)?;
            tx.commit()?;
        }
        Ok(Self(Mutex::new(conn)))
    }

    pub(crate) fn conn(&self) -> MutexGuard<'_, Connection> {
        // An unfinished transaction rolls back when dropped, so the connection stays usable
        // even if another thread panicked.
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn setting(&self, key: &str) -> Result<Option<String>> {
        Ok(self
            .conn()
            .query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| {
                r.get(0)
            })
            .optional()?)
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<()> {
        self.conn().execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2)
             ON CONFLICT (key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }
}

/// Turns "no rows changed" into `NotFound`.
pub(crate) fn expect_changed(rows: usize) -> Result<()> {
    if rows == 0 {
        Err(Error::NotFound)
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_remains_after_reopening() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("hush.db");
        Db::open(&path).unwrap().set_setting("a", "1").unwrap();

        let db = Db::open(&path).unwrap();
        assert_eq!(db.setting("a").unwrap().as_deref(), Some("1"));
        db.set_setting("a", "2").unwrap();
        assert_eq!(db.setting("a").unwrap().as_deref(), Some("2"));
        assert_eq!(db.setting("missing").unwrap(), None);
    }

    #[test]
    fn upgrading_keeps_existing_songs() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("hush.db");
        let old = Connection::open(&path).unwrap();
        old.execute_batch(MIGRATIONS[0]).unwrap();
        old.pragma_update(None, "user_version", 1).unwrap();
        old.execute(
            "INSERT INTO tracks (id, youtube_id, title, artist, duration_ms, filename, size, liked)
             VALUES ('t1', 'v1', 'Song', 'Artist', 1000, 'Song.mp3', 10, 1)",
            [],
        )
        .unwrap();
        drop(old);

        let track = Db::open(&path).unwrap().track("t1").unwrap();
        assert_eq!((track.title.as_str(), track.liked), ("Song", true));
        assert_eq!(track.loudness, None);
    }

    #[test]
    fn refuses_a_newer_database() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("hush.db");
        Connection::open(&path)
            .unwrap()
            .pragma_update(None, "user_version", 999)
            .unwrap();
        assert!(matches!(Db::open(&path), Err(Error::NewerDatabase)));
    }
}
