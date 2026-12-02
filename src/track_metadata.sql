ALTER TABLE tracks ADD COLUMN bpm REAL CHECK (bpm > 0);
ALTER TABLE tracks ADD COLUMN play_count INTEGER NOT NULL DEFAULT 0 CHECK (play_count >= 0);
ALTER TABLE tracks ADD COLUMN added_at TEXT;
ALTER TABLE tracks ADD COLUMN last_played_at TEXT;
ALTER TABLE tracks ADD COLUMN file_path TEXT;
ALTER TABLE tracks ADD COLUMN is_user_track INTEGER NOT NULL DEFAULT 0 CHECK (is_user_track IN (0, 1));

-- Leave the addition date unknown for existing tracks and timestamp new ones in UTC.
CREATE TRIGGER tracks_set_added_at
AFTER INSERT ON tracks
WHEN NEW.added_at IS NULL
BEGIN
    UPDATE tracks SET added_at = CURRENT_TIMESTAMP WHERE id = NEW.id;
END;
