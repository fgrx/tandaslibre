ALTER TABLE playlists ADD COLUMN created_at TEXT;
ALTER TABLE playlists ADD COLUMN updated_at TEXT;
ALTER TABLE playlists ADD COLUMN is_system INTEGER NOT NULL DEFAULT 0 CHECK (is_system IN (0, 1));

ALTER TABLE playlist_tracks ADD COLUMN is_system INTEGER NOT NULL DEFAULT 0 CHECK (is_system IN (0, 1));
ALTER TABLE playlist_tracks ADD COLUMN is_last_track_played INTEGER NOT NULL DEFAULT 0
    CHECK (is_last_track_played IN (0, 1));

CREATE TRIGGER playlists_set_timestamps
AFTER INSERT ON playlists
WHEN NEW.created_at IS NULL OR NEW.updated_at IS NULL
BEGIN
    UPDATE playlists
    SET created_at = coalesce(NEW.created_at, CURRENT_TIMESTAMP),
        updated_at = coalesce(NEW.updated_at, NEW.created_at, CURRENT_TIMESTAMP)
    WHERE id = NEW.id;
END;

CREATE TRIGGER playlists_touch_on_update
AFTER UPDATE OF name, is_system ON playlists
WHEN OLD.name IS NOT NEW.name OR OLD.is_system IS NOT NEW.is_system
BEGIN
    UPDATE playlists SET updated_at = CURRENT_TIMESTAMP WHERE id = NEW.id;
END;

CREATE TRIGGER playlists_touch_on_track_insert
AFTER INSERT ON playlist_tracks
BEGIN
    UPDATE playlists SET updated_at = CURRENT_TIMESTAMP WHERE id = NEW.playlist_id;
END;

CREATE TRIGGER playlists_touch_on_track_update
AFTER UPDATE ON playlist_tracks
WHEN OLD.playlist_id IS NOT NEW.playlist_id OR OLD.position IS NOT NEW.position
    OR OLD.track_id IS NOT NEW.track_id OR OLD.is_system IS NOT NEW.is_system
    OR OLD.is_last_track_played IS NOT NEW.is_last_track_played
BEGIN
    UPDATE playlists SET updated_at = CURRENT_TIMESTAMP WHERE id IN (OLD.playlist_id, NEW.playlist_id);
END;

CREATE TRIGGER playlists_touch_on_track_delete
AFTER DELETE ON playlist_tracks
BEGIN
    UPDATE playlists SET updated_at = CURRENT_TIMESTAMP WHERE id = OLD.playlist_id;
END;

INSERT INTO playlists (name, is_system) VALUES ('broadcast', 1);
