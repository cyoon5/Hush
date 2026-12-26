-- How loud each MP3 is, so songs can be played at a similar volume. Empty until measured.
ALTER TABLE tracks ADD COLUMN loudness REAL; -- Average loudness in LUFS.
ALTER TABLE tracks ADD COLUMN peak REAL;     -- Highest true peak in dBFS.
