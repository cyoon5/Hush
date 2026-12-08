//! The saved download queue.
//!
//! A download goes through `queued -> fetching -> downloading -> converting -> finalizing ->
//! ready`, and can also end as `failed` or `cancelled`. `finalizing` is saved, along with the
//! final filename, before the MP3 is moved into the library. If Hush stops at that point, the
//! next start can finish adding the song.

use rusqlite::{params, OptionalExtension, Row};
use serde::Serialize;

use crate::db::expect_changed;
use crate::{clean_text, new_id, Db, Error, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum JobState {
    Queued,
    Fetching,
    Downloading,
    Converting,
    Finalizing,
    Ready,
    Failed,
    Cancelled,
}

impl JobState {
    fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Fetching => "fetching",
            Self::Downloading => "downloading",
            Self::Converting => "converting",
            Self::Finalizing => "finalizing",
            Self::Ready => "ready",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }

    fn parse(text: &str) -> Self {
        match text {
            "queued" => Self::Queued,
            "fetching" => Self::Fetching,
            "downloading" => Self::Downloading,
            "converting" => Self::Converting,
            "finalizing" => Self::Finalizing,
            "ready" => Self::Ready,
            "cancelled" => Self::Cancelled,
            // The table's CHECK rule means this is always "failed".
            _ => Self::Failed,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Job {
    pub id: String,
    pub youtube_id: String,
    pub state: JobState,
    pub title: Option<String>,
    pub error: Option<String>,
}

/// Everything needed to add a finished download to the library.
#[derive(Debug, Clone, PartialEq)]
pub struct NewTrack {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub duration_ms: i64,
    pub filename: String,
    pub size: i64,
}

fn job_from_row(row: &Row) -> rusqlite::Result<Job> {
    Ok(Job {
        id: row.get(0)?,
        youtube_id: row.get(1)?,
        state: JobState::parse(&row.get::<_, String>(2)?),
        title: row.get(3)?,
        error: row.get(4)?,
    })
}

const JOB_COLUMNS: &str = "id, youtube_id, state, title, error";
const UNFINISHED: &str = "('queued', 'fetching', 'downloading', 'converting', 'finalizing')";

impl Db {
    /// Newest downloads first.
    pub fn jobs(&self) -> Result<Vec<Job>> {
        let conn = self.conn();
        let mut statement = conn.prepare(&format!(
            "SELECT {JOB_COLUMNS} FROM download_jobs ORDER BY created_at DESC, rowid DESC"
        ))?;
        let jobs = statement
            .query_map([], job_from_row)?
            .collect::<rusqlite::Result<_>>()?;
        Ok(jobs)
    }

    pub fn has_unfinished_jobs(&self) -> Result<bool> {
        Ok(self.conn().query_row(
            &format!("SELECT EXISTS (SELECT 1 FROM download_jobs WHERE state IN {UNFINISHED})"),
            [],
            |r| r.get(0),
        )?)
    }

    /// Adds a video to the queue unless it is already in the library or the queue. An earlier
    /// failed or cancelled attempt is reused.
    pub fn enqueue(&self, youtube_id: &str) -> Result<String> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let title: Option<String> = tx
            .query_row(
                "SELECT title FROM tracks WHERE youtube_id = ?1",
                [youtube_id],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(title) = title {
            return Err(Error::invalid(format!(
                "“{title}” is already in your library."
            )));
        }
        let unfinished: bool = tx.query_row(
            &format!(
                "SELECT EXISTS (SELECT 1 FROM download_jobs
                 WHERE youtube_id = ?1 AND state IN {UNFINISHED})"
            ),
            [youtube_id],
            |r| r.get(0),
        )?;
        if unfinished {
            return Err(Error::invalid("That video is already in your downloads."));
        }
        let previous: Option<String> = tx
            .query_row(
                "SELECT id FROM download_jobs WHERE youtube_id = ?1
                 AND state IN ('failed', 'cancelled') ORDER BY rowid DESC LIMIT 1",
                [youtube_id],
                |r| r.get(0),
            )
            .optional()?;
        let id = match previous {
            Some(id) => {
                tx.execute(
                    "UPDATE download_jobs SET state = 'queued', error = NULL, track_id = NULL,
                     filename = NULL, created_at = unixepoch() WHERE id = ?1",
                    [&id],
                )?;
                id
            }
            None => {
                let id = new_id();
                tx.execute(
                    "INSERT INTO download_jobs (id, youtube_id, state) VALUES (?1, ?2, 'queued')",
                    params![id, youtube_id],
                )?;
                id
            }
        };
        tx.commit()?;
        Ok(id)
    }

    /// Takes the oldest queued download and marks it as started.
    pub fn claim_next_job(&self) -> Result<Option<Job>> {
        Ok(self
            .conn()
            .query_row(
                &format!(
                    "UPDATE download_jobs SET state = 'fetching', error = NULL
                     WHERE id = (SELECT id FROM download_jobs WHERE state = 'queued'
                                 ORDER BY created_at, rowid LIMIT 1)
                     RETURNING {JOB_COLUMNS}"
                ),
                [],
                job_from_row,
            )
            .optional()?)
    }

    /// Updates a running download. Finished downloads are never changed.
    pub fn set_job_progress(&self, id: &str, state: JobState, title: Option<&str>) -> Result<()> {
        expect_changed(self.conn().execute(
            "UPDATE download_jobs SET state = ?2, title = coalesce(?3, title)
             WHERE id = ?1 AND state IN ('fetching', 'downloading', 'converting')",
            params![id, state.as_str(), title.map(|t| clean_text(t, 300))],
        )?)
    }

    pub fn fail_job(&self, id: &str, error: &str) -> Result<()> {
        self.end_job(id, "failed", Some(error))
    }

    pub fn cancel_job(&self, id: &str) -> Result<()> {
        self.end_job(id, "cancelled", None)
    }

    fn end_job(&self, id: &str, state: &str, error: Option<&str>) -> Result<()> {
        expect_changed(self.conn().execute(
            &format!(
                "UPDATE download_jobs SET state = ?2, error = ?3, track_id = NULL, filename = NULL
                 WHERE id = ?1 AND state IN {UNFINISHED}"
            ),
            params![id, state, error],
        )?)
    }

    /// Cancels a download that hasn't started. Returns false if it has already started.
    pub fn cancel_queued_job(&self, id: &str) -> Result<bool> {
        Ok(self.conn().execute(
            "UPDATE download_jobs SET state = 'cancelled' WHERE id = ?1 AND state = 'queued'",
            [id],
        )? > 0)
    }

    /// Saves the song's details and final filename. Call this before moving the MP3.
    pub fn begin_finalizing(&self, job_id: &str, track: &NewTrack) -> Result<()> {
        expect_changed(self.conn().execute(
            "UPDATE download_jobs SET state = 'finalizing', track_id = ?2, title = ?3,
             artist = ?4, duration_ms = ?5, filename = ?6, size = ?7
             WHERE id = ?1 AND state IN ('fetching', 'downloading', 'converting')",
            params![
                job_id,
                track.id,
                clean_text(&track.title, 300),
                clean_text(&track.artist, 300),
                track.duration_ms,
                track.filename,
                track.size
            ],
        )?)
    }

    /// Downloads that stopped after `begin_finalizing`.
    pub fn finalizing_jobs(&self) -> Result<Vec<(Job, NewTrack)>> {
        let conn = self.conn();
        let mut statement = conn.prepare(&format!(
            "SELECT {JOB_COLUMNS}, track_id, artist, duration_ms, filename, size
             FROM download_jobs WHERE state = 'finalizing'"
        ))?;
        let jobs = statement
            .query_map([], |r| {
                let job = job_from_row(r)?;
                let track = NewTrack {
                    id: r.get(5)?,
                    title: job.title.clone().unwrap_or_default(),
                    artist: r.get(6)?,
                    duration_ms: r.get(7)?,
                    filename: r.get(8)?,
                    size: r.get(9)?,
                };
                Ok((job, track))
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(jobs)
    }

    /// Adds the song and finishes the download together. Call this after moving the MP3.
    pub fn finish_job(&self, job_id: &str) -> Result<()> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        expect_changed(tx.execute(
            "INSERT INTO tracks (id, youtube_id, title, artist, duration_ms, filename, size)
             SELECT track_id, youtube_id, title, artist, duration_ms, filename, size
             FROM download_jobs WHERE id = ?1 AND state = 'finalizing'",
            [job_id],
        )?)?;
        tx.execute(
            "UPDATE download_jobs SET state = 'ready', error = NULL WHERE id = ?1",
            [job_id],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Puts one unfinished download back in the queue.
    pub fn requeue_job(&self, id: &str) -> Result<()> {
        expect_changed(self.conn().execute(
            &format!(
                "UPDATE download_jobs SET state = 'queued', track_id = NULL, filename = NULL
                 WHERE id = ?1 AND state IN {UNFINISHED}"
            ),
            [id],
        )?)
    }

    /// At startup, queues downloads that were interrupted. Those in `finalizing` are recovered
    /// separately.
    pub fn requeue_interrupted_jobs(&self) -> Result<()> {
        self.conn().execute(
            "UPDATE download_jobs SET state = 'queued'
             WHERE state IN ('fetching', 'downloading', 'converting')",
            [],
        )?;
        Ok(())
    }

    /// Queues a failed or cancelled download again, with the same checks as a new one.
    pub fn retry_job(&self, id: &str) -> Result<()> {
        let youtube_id: String = self
            .conn()
            .query_row(
                "SELECT youtube_id FROM download_jobs
                 WHERE id = ?1 AND state IN ('failed', 'cancelled')",
                [id],
                |r| r.get(0),
            )
            .optional()?
            .ok_or(Error::NotFound)?;
        self.enqueue(&youtube_id)?;
        Ok(())
    }

    /// Removes finished downloads from the list. Songs stay in the library.
    pub fn clear_finished_jobs(&self) -> Result<()> {
        self.conn().execute(
            "DELETE FROM download_jobs WHERE state IN ('ready', 'failed', 'cancelled')",
            [],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn new_track(id: &str) -> NewTrack {
        NewTrack {
            id: id.into(),
            title: "Song".into(),
            artist: "Artist".into(),
            duration_ms: 1000,
            filename: format!("{id}.mp3"),
            size: 5,
        }
    }

    #[test]
    fn a_download_becomes_a_song() {
        let db = Db::open_in_memory().unwrap();
        let id = db.enqueue("video000001").unwrap();
        assert!(db.enqueue("video000001").is_err());
        assert_eq!(db.claim_next_job().unwrap().unwrap().id, id);
        assert_eq!(db.claim_next_job().unwrap(), None);
        db.set_job_progress(&id, JobState::Converting, Some("Song"))
            .unwrap();
        db.begin_finalizing(&id, &new_track("t1")).unwrap();
        assert_eq!(db.finalizing_jobs().unwrap()[0].1, new_track("t1"));
        db.finish_job(&id).unwrap();

        assert_eq!(db.tracks().unwrap()[0].filename, "t1.mp3");
        assert_eq!(db.jobs().unwrap()[0].state, JobState::Ready);
        assert!(
            db.finish_job(&id).is_err(),
            "a song must only be added once"
        );
        let error = db.enqueue("video000001").unwrap_err().to_string();
        assert!(error.contains("already in your library"));

        db.clear_finished_jobs().unwrap();
        assert!(db.jobs().unwrap().is_empty());
        assert_eq!(db.track_count().unwrap(), 1);
    }

    #[test]
    fn starts_downloads_in_order() {
        let db = Db::open_in_memory().unwrap();
        let first = db.enqueue("video000001").unwrap();
        let second = db.enqueue("video000002").unwrap();
        assert_eq!(db.claim_next_job().unwrap().unwrap().id, first);
        assert!(!db.cancel_queued_job(&first).unwrap());
        assert!(db.cancel_queued_job(&second).unwrap());
        assert_eq!(db.claim_next_job().unwrap(), None);
    }

    #[test]
    fn cancelled_downloads_can_be_retried_but_not_changed() {
        let db = Db::open_in_memory().unwrap();
        let id = db.enqueue("video000001").unwrap();
        db.claim_next_job().unwrap();
        db.cancel_job(&id).unwrap();

        // A worker that hasn't noticed the cancellation must not bring the download back.
        assert!(db
            .set_job_progress(&id, JobState::Downloading, None)
            .is_err());
        assert!(db.begin_finalizing(&id, &new_track("t1")).is_err());
        assert!(db.fail_job(&id, "late").is_err());

        db.retry_job(&id).unwrap();
        assert!(db.retry_job(&id).is_err());
        assert_eq!(db.jobs().unwrap().len(), 1);
        assert_eq!(db.claim_next_job().unwrap().unwrap().id, id);
        db.fail_job(&id, "Network error").unwrap();
        assert_eq!(
            db.jobs().unwrap()[0].error.as_deref(),
            Some("Network error")
        );
        assert!(!db.has_unfinished_jobs().unwrap());
    }

    #[test]
    fn interrupted_downloads_are_recovered() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("hush.db");
        let (running, finalizing) = {
            let db = Db::open(&path).unwrap();
            let running = db.enqueue("video000001").unwrap();
            let finalizing = db.enqueue("video000002").unwrap();
            db.claim_next_job().unwrap();
            db.claim_next_job().unwrap();
            db.begin_finalizing(&finalizing, &new_track("t2")).unwrap();
            (running, finalizing)
        };

        let db = Db::open(&path).unwrap();
        db.requeue_interrupted_jobs().unwrap();
        assert_eq!(db.claim_next_job().unwrap().unwrap().id, running);
        assert_eq!(db.claim_next_job().unwrap(), None);
        assert_eq!(db.finalizing_jobs().unwrap()[0].0.id, finalizing);
        db.finish_job(&finalizing).unwrap();
        assert_eq!(db.track_count().unwrap(), 1);
    }
}
