-- The database holds library data only. MP3 audio stays in the library folder, and
-- filenames are stored relative to that folder.
CREATE TABLE settings (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
) STRICT;

CREATE TABLE tracks (
    id          TEXT PRIMARY KEY,
    youtube_id  TEXT NOT NULL UNIQUE,
    title       TEXT NOT NULL,
    artist      TEXT NOT NULL,
    duration_ms INTEGER NOT NULL,
    filename    TEXT NOT NULL COLLATE NOCASE UNIQUE,
    size        INTEGER NOT NULL,
    liked       INTEGER NOT NULL DEFAULT 0,
    added_at    INTEGER NOT NULL DEFAULT (unixepoch()),
    -- Increases whenever the title or artist changes.
    revision    INTEGER NOT NULL DEFAULT 1,
    -- 1 while the MP3's tags still need to be updated to match this row.
    tags_dirty  INTEGER NOT NULL DEFAULT 0
) STRICT;

CREATE TABLE playlists (
    id         TEXT PRIMARY KEY,
    name       TEXT NOT NULL,
    created_at INTEGER NOT NULL DEFAULT (unixepoch()),
    revision   INTEGER NOT NULL DEFAULT 1
) STRICT;

-- Each entry has its own ID so a playlist can contain the same song twice.
CREATE TABLE playlist_entries (
    id          TEXT PRIMARY KEY,
    playlist_id TEXT NOT NULL REFERENCES playlists(id) ON DELETE CASCADE,
    track_id    TEXT NOT NULL REFERENCES tracks(id) ON DELETE CASCADE,
    position    INTEGER NOT NULL
) STRICT;

CREATE INDEX playlist_entries_by_playlist ON playlist_entries(playlist_id, position);
CREATE INDEX playlist_entries_by_track ON playlist_entries(track_id);

CREATE TABLE download_jobs (
    id          TEXT PRIMARY KEY,
    youtube_id  TEXT NOT NULL,
    state       TEXT NOT NULL CHECK (state IN
        ('queued', 'fetching', 'downloading', 'converting', 'finalizing',
         'ready', 'failed', 'cancelled')),
    title       TEXT,
    error       TEXT,
    -- Saved before the MP3 is moved into the library, so a crash can be recovered.
    track_id    TEXT,
    artist      TEXT,
    duration_ms INTEGER,
    filename    TEXT,
    size        INTEGER,
    created_at  INTEGER NOT NULL DEFAULT (unixepoch())
) STRICT;

-- Only one unfinished download per video.
CREATE UNIQUE INDEX download_jobs_unfinished ON download_jobs(youtube_id)
    WHERE state IN ('queued', 'fetching', 'downloading', 'converting', 'finalizing');
