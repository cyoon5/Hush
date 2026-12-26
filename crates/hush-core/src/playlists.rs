use rusqlite::{params, OptionalExtension, Transaction};
use serde::Serialize;

use crate::db::expect_changed;
use crate::{clean_text, new_id, Db, Error, Result};

const MAX_PLAYLIST_NAME_CHARS: usize = 100;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Playlist {
    pub id: String,
    pub name: String,
    pub track_count: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaylistEntry {
    pub id: String,
    pub track_id: String,
}

fn clean_name(name: &str) -> Result<String> {
    let name = clean_text(name, MAX_PLAYLIST_NAME_CHARS);
    if name.is_empty() {
        return Err(Error::invalid("Enter a playlist name."));
    }
    Ok(name)
}

/// Phones choose the IDs of what they create, so they must look like Hush's own.
fn check_id(id: &str) -> Result<()> {
    match uuid::Uuid::parse_str(id) {
        Ok(uuid) if uuid.to_string() == id => Ok(()),
        _ => Err(Error::invalid("That ID isn't valid.")),
    }
}

fn bump(tx: &Transaction, playlist_id: &str) -> Result<()> {
    expect_changed(tx.execute(
        "UPDATE playlists SET revision = revision + 1 WHERE id = ?1",
        [playlist_id],
    )?)
}

fn playlist_of(tx: &Transaction, entry_id: &str) -> Result<String> {
    tx.query_row(
        "SELECT playlist_id FROM playlist_entries WHERE id = ?1",
        [entry_id],
        |r| r.get(0),
    )
    .optional()?
    .ok_or(Error::NotFound)
}

impl Db {
    pub fn playlists(&self) -> Result<Vec<Playlist>> {
        let conn = self.conn();
        let mut statement = conn.prepare(
            "SELECT p.id, p.name, count(e.id) FROM playlists p
             LEFT JOIN playlist_entries e ON e.playlist_id = p.id
             GROUP BY p.id ORDER BY p.created_at, p.rowid",
        )?;
        let playlists = statement
            .query_map([], |r| {
                Ok(Playlist {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    track_count: r.get(2)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(playlists)
    }

    /// Returns the new playlist's ID.
    pub fn create_playlist(&self, name: &str) -> Result<String> {
        let id = new_id();
        self.conn().execute(
            "INSERT INTO playlists (id, name) VALUES (?1, ?2)",
            params![id, clean_name(name)?],
        )?;
        Ok(id)
    }

    /// Creates a playlist that was made on a phone. Does nothing if it's already here, because
    /// the phone tries again if it missed the reply.
    pub fn create_phone_playlist(&self, id: &str, name: &str) -> Result<()> {
        check_id(id)?;
        self.conn().execute(
            "INSERT INTO playlists (id, name) VALUES (?1, ?2) ON CONFLICT (id) DO NOTHING",
            params![id, clean_name(name)?],
        )?;
        Ok(())
    }

    pub fn rename_playlist(&self, id: &str, name: &str) -> Result<()> {
        expect_changed(self.conn().execute(
            "UPDATE playlists SET name = ?2, revision = revision + 1 WHERE id = ?1",
            params![id, clean_name(name)?],
        )?)
    }

    /// Deletes the playlist only. Its songs stay in the library.
    pub fn delete_playlist(&self, id: &str) -> Result<()> {
        expect_changed(
            self.conn()
                .execute("DELETE FROM playlists WHERE id = ?1", [id])?,
        )
    }

    pub fn playlist_entries(&self, playlist_id: &str) -> Result<Vec<PlaylistEntry>> {
        let conn = self.conn();
        let mut statement = conn.prepare(
            "SELECT id, track_id FROM playlist_entries WHERE playlist_id = ?1 ORDER BY position",
        )?;
        let entries = statement
            .query_map([playlist_id], |r| {
                Ok(PlaylistEntry {
                    id: r.get(0)?,
                    track_id: r.get(1)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(entries)
    }

    /// Adds songs to the end, in order. Adds all of them or none.
    pub fn add_to_playlist(&self, playlist_id: &str, track_ids: &[String]) -> Result<()> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        bump(&tx, playlist_id)?;
        let start: i64 = tx.query_row(
            "SELECT coalesce(max(position) + 1, 0) FROM playlist_entries WHERE playlist_id = ?1",
            [playlist_id],
            |r| r.get(0),
        )?;
        for (position, track_id) in (start..).zip(track_ids) {
            // Inserting through SELECT means a song that no longer exists adds no row.
            expect_changed(tx.execute(
                "INSERT INTO playlist_entries (id, playlist_id, track_id, position)
                 SELECT ?1, ?2, id, ?4 FROM tracks WHERE id = ?3",
                params![new_id(), playlist_id, track_id, position],
            )?)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Adds one song to the end, from a phone. Does nothing if that entry is already here.
    pub fn add_phone_entry(&self, playlist_id: &str, entry_id: &str, track_id: &str) -> Result<()> {
        check_id(entry_id)?;
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        if playlist_of(&tx, entry_id).is_ok() {
            return Ok(());
        }
        bump(&tx, playlist_id)?;
        expect_changed(tx.execute(
            "INSERT INTO playlist_entries (id, playlist_id, track_id, position)
             SELECT ?1, ?2, id, (SELECT coalesce(max(position) + 1, 0)
                                 FROM playlist_entries WHERE playlist_id = ?2)
             FROM tracks WHERE id = ?3",
            params![entry_id, playlist_id, track_id],
        )?)?;
        tx.commit()?;
        Ok(())
    }

    pub fn remove_playlist_entry(&self, entry_id: &str) -> Result<()> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let playlist_id = playlist_of(&tx, entry_id)?;
        tx.execute("DELETE FROM playlist_entries WHERE id = ?1", [entry_id])?;
        bump(&tx, &playlist_id)?;
        tx.commit()?;
        Ok(())
    }

    /// Moves an entry to `new_index` in the resulting order. Larger indexes mean the end.
    pub fn move_playlist_entry(&self, entry_id: &str, new_index: usize) -> Result<()> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let playlist_id = playlist_of(&tx, entry_id)?;
        let mut ids: Vec<String> = tx
            .prepare(
                "SELECT id FROM playlist_entries WHERE playlist_id = ?1 AND id <> ?2
                 ORDER BY position",
            )?
            .query_map(params![playlist_id, entry_id], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        ids.insert(new_index.min(ids.len()), entry_id.to_string());
        for (position, id) in (0_i64..).zip(&ids) {
            tx.execute(
                "UPDATE playlist_entries SET position = ?2 WHERE id = ?1",
                params![id, position],
            )?;
        }
        bump(&tx, &playlist_id)?;
        tx.commit()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::tests::add_track;

    fn order(db: &Db, playlist: &str) -> Vec<String> {
        let entries = db.playlist_entries(playlist).unwrap();
        entries.into_iter().map(|e| e.track_id).collect()
    }

    #[test]
    fn keeps_order_and_repeated_songs() {
        let db = Db::open_in_memory().unwrap();
        for id in ["a", "b", "c"] {
            add_track(&db, id, id);
        }
        let mix = db.create_playlist(" Road  Trip ").unwrap();
        db.add_to_playlist(&mix, &["a".into(), "b".into()]).unwrap();
        db.add_to_playlist(&mix, &["c".into(), "a".into()]).unwrap();
        assert_eq!(order(&db, &mix), ["a", "b", "c", "a"]);
        assert_eq!(db.playlists().unwrap()[0].name, "Road Trip");
        assert_eq!(db.playlists().unwrap()[0].track_count, 4);

        let entries = db.playlist_entries(&mix).unwrap();
        db.move_playlist_entry(&entries[3].id, 1).unwrap();
        assert_eq!(order(&db, &mix), ["a", "a", "b", "c"]);
        db.move_playlist_entry(&entries[0].id, 99).unwrap();
        assert_eq!(order(&db, &mix), ["a", "b", "c", "a"]);

        // Removing one copy keeps the other.
        db.remove_playlist_entry(&entries[3].id).unwrap();
        assert_eq!(order(&db, &mix), ["b", "c", "a"]);
        db.add_to_playlist(&mix, &["b".into()]).unwrap();
        assert_eq!(order(&db, &mix), ["b", "c", "a", "b"]);
    }

    #[test]
    fn changes_from_a_phone_can_be_repeated() {
        let db = Db::open_in_memory().unwrap();
        add_track(&db, "a", "a");
        add_track(&db, "b", "b");
        let (mix, first, second) = (crate::new_id(), crate::new_id(), crate::new_id());
        for _ in 0..2 {
            db.create_phone_playlist(&mix, "Mix").unwrap();
            db.add_phone_entry(&mix, &first, "a").unwrap();
            db.add_phone_entry(&mix, &second, "b").unwrap();
        }
        assert_eq!(db.playlists().unwrap().len(), 1);
        assert_eq!(order(&db, &mix), ["a", "b"]);

        assert!(db.create_phone_playlist("not-an-id", "Mix").is_err());
        assert!(db.create_phone_playlist(&crate::new_id(), " ").is_err());
        assert!(db.add_phone_entry(&mix, "not-an-id", "a").is_err());
        let gone = db.add_phone_entry(&mix, &crate::new_id(), "gone");
        assert!(matches!(gone, Err(Error::NotFound)));
        let gone = db.add_phone_entry(&crate::new_id(), &crate::new_id(), "a");
        assert!(matches!(gone, Err(Error::NotFound)));
        assert_eq!(order(&db, &mix), ["a", "b"]);
    }

    #[test]
    fn adding_a_missing_song_changes_nothing() {
        let db = Db::open_in_memory().unwrap();
        add_track(&db, "a", "a");
        let mix = db.create_playlist("Mix").unwrap();
        let result = db.add_to_playlist(&mix, &["a".into(), "missing".into()]);
        assert!(matches!(result, Err(Error::NotFound)));
        assert!(order(&db, &mix).is_empty());
    }

    #[test]
    fn deleting_a_playlist_keeps_its_songs() {
        let db = Db::open_in_memory().unwrap();
        add_track(&db, "a", "a");
        let mix = db.create_playlist("Mix").unwrap();
        db.add_to_playlist(&mix, &["a".into()]).unwrap();
        db.rename_playlist(&mix, "New").unwrap();
        assert!(db.rename_playlist(&mix, "  ").is_err());
        db.delete_playlist(&mix).unwrap();
        assert!(db.playlists().unwrap().is_empty());
        assert!(db.track("a").is_ok());
    }
}
