use rusqlite::{params, OptionalExtension, Row};
use serde::Serialize;

use crate::db::expect_changed;
use crate::jobs::NewTrack;
use crate::{clean_text, Db, Error, Result};

const MAX_NAME_CHARS: usize = 300;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Track {
    pub id: String,
    pub youtube_id: String,
    pub title: String,
    pub artist: String,
    pub duration_ms: i64,
    pub filename: String,
    pub size: i64,
    pub liked: bool,
    pub added_at: i64,
    #[serde(skip)]
    pub revision: i64,
    /// Average loudness in LUFS, once measured.
    #[serde(skip)]
    pub loudness: Option<f64>,
    /// Highest true peak in dBFS, once measured.
    #[serde(skip)]
    pub peak: Option<f64>,
}

pub(crate) const TRACK_COLUMNS: &str =
    "id, youtube_id, title, artist, duration_ms, filename, size, liked, added_at, revision,
     loudness, peak";

pub(crate) fn track_from_row(row: &Row) -> rusqlite::Result<Track> {
    Ok(Track {
        id: row.get(0)?,
        youtube_id: row.get(1)?,
        title: row.get(2)?,
        artist: row.get(3)?,
        duration_ms: row.get(4)?,
        filename: row.get(5)?,
        size: row.get(6)?,
        liked: row.get(7)?,
        added_at: row.get(8)?,
        revision: row.get(9)?,
        loudness: row.get(10)?,
        peak: row.get(11)?,
    })
}

impl Db {
    /// Newest songs first.
    pub fn tracks(&self) -> Result<Vec<Track>> {
        self.select_tracks("ORDER BY added_at DESC, rowid DESC")
    }

    /// Songs whose MP3 tags don't match the database yet.
    pub fn tracks_with_dirty_tags(&self) -> Result<Vec<Track>> {
        self.select_tracks("WHERE tags_dirty = 1")
    }

    /// Songs whose loudness hasn't been measured yet.
    pub fn tracks_without_loudness(&self) -> Result<Vec<Track>> {
        self.select_tracks("WHERE loudness IS NULL ORDER BY added_at DESC, rowid DESC")
    }

    pub fn set_loudness(&self, id: &str, loudness: f64, peak: f64) -> Result<()> {
        expect_changed(self.conn().execute(
            "UPDATE tracks SET loudness = ?2, peak = ?3 WHERE id = ?1",
            params![id, loudness, peak],
        )?)
    }

    fn select_tracks(&self, clause: &str) -> Result<Vec<Track>> {
        let conn = self.conn();
        let mut statement =
            conn.prepare(&format!("SELECT {TRACK_COLUMNS} FROM tracks {clause}"))?;
        let tracks = statement
            .query_map([], track_from_row)?
            .collect::<rusqlite::Result<_>>()?;
        Ok(tracks)
    }

    pub fn track_count(&self) -> Result<i64> {
        Ok(self
            .conn()
            .query_row("SELECT count(*) FROM tracks", [], |r| r.get(0))?)
    }

    pub fn track(&self, id: &str) -> Result<Track> {
        self.conn()
            .query_row(
                &format!("SELECT {TRACK_COLUMNS} FROM tracks WHERE id = ?1"),
                [id],
                track_from_row,
            )
            .optional()?
            .ok_or(Error::NotFound)
    }

    pub fn set_liked(&self, id: &str, liked: bool) -> Result<()> {
        expect_changed(self.conn().execute(
            "UPDATE tracks SET liked = ?2 WHERE id = ?1",
            params![id, liked],
        )?)
    }

    /// Changes a song's details and marks its MP3 for updating. The filename changes
    /// once the file itself has been renamed.
    pub fn edit_track(&self, id: &str, title: &str, artist: &str) -> Result<()> {
        let title = clean_text(title, MAX_NAME_CHARS);
        if title.is_empty() {
            return Err(Error::invalid("Enter a title."));
        }
        expect_changed(self.conn().execute(
            "UPDATE tracks SET title = ?2, artist = ?3, revision = revision + 1, tags_dirty = 1
             WHERE id = ?1",
            params![id, title, clean_text(artist, MAX_NAME_CHARS)],
        )?)
    }

    /// Records that the MP3 now has the tags from `revision`. Does nothing if the song has
    /// been edited again since then, so the newer edit still gets saved.
    pub fn tags_saved(&self, id: &str, revision: i64, size: i64) -> Result<()> {
        self.conn().execute(
            "UPDATE tracks SET tags_dirty = 0, size = ?3 WHERE id = ?1 AND revision = ?2",
            params![id, revision, size],
        )?;
        Ok(())
    }

    /// Records that the MP3 was renamed. This applies even if the song has been edited again
    /// since, because it describes the file as it is now.
    pub fn file_renamed(&self, id: &str, filename: &str) -> Result<()> {
        expect_changed(self.conn().execute(
            "UPDATE tracks SET filename = ?2 WHERE id = ?1",
            params![id, filename],
        )?)
    }

    /// Records that a missing MP3 was put back. Its tags may be different, so they are updated.
    /// The new file's loudness is measured again too.
    pub fn file_restored(&self, id: &str, size: i64) -> Result<()> {
        expect_changed(self.conn().execute(
            "UPDATE tracks SET size = ?2, tags_dirty = 1, loudness = NULL, peak = NULL
             WHERE id = ?1",
            params![id, size],
        )?)
    }

    /// Adds an MP3 that was already in the library folder. Returns false if the file is
    /// already a song, or is a download that is still being added. `youtube_id` is used only
    /// if no other song has it, so a video can't be added twice by downloading it again.
    pub fn import_track(&self, track: &NewTrack, youtube_id: Option<&str>) -> Result<bool> {
        Ok(self.conn().execute(
            "INSERT INTO tracks (id, youtube_id, title, artist, duration_ms, filename, size)
             SELECT ?1,
                    CASE WHEN ?2 IS NOT NULL
                          AND NOT EXISTS (SELECT 1 FROM tracks WHERE youtube_id = ?2)
                         THEN ?2 ELSE 'file:' || ?1 END,
                    ?3, ?4, ?5, ?6, ?7
             WHERE NOT EXISTS (SELECT 1 FROM tracks WHERE filename = ?6)
               AND NOT EXISTS (SELECT 1 FROM download_jobs
                               WHERE state = 'finalizing' AND filename = ?6 COLLATE NOCASE)",
            params![
                track.id,
                youtube_id,
                clean_text(&track.title, MAX_NAME_CHARS),
                clean_text(&track.artist, MAX_NAME_CHARS),
                track.duration_ms,
                track.filename,
                track.size
            ],
        )? > 0)
    }

    /// Removes a song from the library and every playlist. The caller deletes the MP3.
    pub fn delete_track(&self, id: &str) -> Result<()> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        tx.execute(
            "UPDATE playlists SET revision = revision + 1
             WHERE id IN (SELECT playlist_id FROM playlist_entries WHERE track_id = ?1)",
            [id],
        )?;
        expect_changed(tx.execute("DELETE FROM tracks WHERE id = ?1", [id])?)?;
        tx.commit()?;
        Ok(())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn add_track(db: &Db, id: &str, youtube_id: &str) {
        db.conn()
            .execute(
                "INSERT INTO tracks (id, youtube_id, title, artist, duration_ms, filename, size)
                 VALUES (?1, ?2, 'Title', 'Artist', 1000, ?1 || '.mp3', 10)",
                params![id, youtube_id],
            )
            .unwrap();
    }

    #[test]
    fn edits_mark_tags_dirty_until_the_file_is_updated() {
        let db = Db::open_in_memory().unwrap();
        add_track(&db, "t1", "v1");
        db.edit_track("t1", "  New\n title ", "").unwrap();
        db.set_liked("t1", true).unwrap();

        let track = db.track("t1").unwrap();
        assert_eq!(
            (track.title.as_str(), track.artist.as_str()),
            ("New title", "")
        );
        assert_eq!(track.filename, "t1.mp3", "the file hasn't been renamed yet");
        assert!(track.liked);
        assert_eq!(db.tracks_with_dirty_tags().unwrap().len(), 1);
        assert!(db.edit_track("t1", " \n ", "x").is_err());
        assert!(matches!(db.set_liked("nope", true), Err(Error::NotFound)));
    }

    #[test]
    fn saving_old_tags_does_not_hide_a_newer_edit() {
        let db = Db::open_in_memory().unwrap();
        add_track(&db, "t1", "v1");
        db.edit_track("t1", "First", "A").unwrap();
        let first = db.track("t1").unwrap().revision;
        db.edit_track("t1", "Second", "A").unwrap();

        db.tags_saved("t1", first, 20).unwrap();
        assert_eq!(db.tracks_with_dirty_tags().unwrap().len(), 1);

        let second = db.track("t1").unwrap().revision;
        db.tags_saved("t1", second, 30).unwrap();
        assert!(db.tracks_with_dirty_tags().unwrap().is_empty());
        assert_eq!(db.track("t1").unwrap().size, 30);
    }

    #[test]
    fn imports_add_each_file_once_and_skip_unfinished_downloads() {
        let db = Db::open_in_memory().unwrap();
        add_track(&db, "t1", "video000001");
        let track = |id: &str, filename: &str| NewTrack {
            id: id.into(),
            title: " Found
 song "
                .into(),
            artist: "Artist".into(),
            duration_ms: 1000,
            filename: filename.into(),
            size: 5,
        };
        // Already a song, under a different capitalization.
        assert!(!db.import_track(&track("a", "T1.MP3"), None).unwrap());

        // A video that is already in the library gets a placeholder ID instead.
        assert!(db
            .import_track(&track("b", "b.mp3"), Some("video000001"))
            .unwrap());
        assert_eq!(db.track("b").unwrap().youtube_id, "file:b");
        assert_eq!(db.track("b").unwrap().title, "Found song");
        assert!(db
            .import_track(&track("c", "c.mp3"), Some("video000002"))
            .unwrap());
        assert_eq!(db.track("c").unwrap().youtube_id, "video000002");
        assert!(db.enqueue("video000002").is_err());

        let job = db.enqueue("video000003").unwrap();
        db.claim_next_job().unwrap();
        db.begin_finalizing(&job, &track("d", "d.mp3")).unwrap();
        assert!(!db.import_track(&track("e", "D.mp3"), None).unwrap());
        db.finish_job(&job).unwrap();
        assert_eq!(db.track_count().unwrap(), 4);
    }

    #[test]
    fn deleting_a_song_removes_it_from_playlists() {
        let db = Db::open_in_memory().unwrap();
        add_track(&db, "t1", "v1");
        let playlist = db.create_playlist("Mix").unwrap();
        db.add_to_playlist(&playlist, &["t1".into(), "t1".into()])
            .unwrap();
        db.delete_track("t1").unwrap();
        assert!(db.playlist_entries(&playlist).unwrap().is_empty());
        assert!(matches!(db.delete_track("t1"), Err(Error::NotFound)));
    }
}
