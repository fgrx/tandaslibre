CREATE TABLE {table} (
    id INTEGER PRIMARY KEY {allocation} REFERENCES track_ids(id),
    title TEXT CHECK (length(trim(title)) > 0),
    date TEXT CHECK (
        date IS NULL OR date GLOB '[0-9][0-9][0-9][0-9]'
        OR (length(date) = 7 AND date(date || '-01', '+0 days') IS (date || '-01'))
        OR (length(date) = 10 AND date(date, '+0 days') IS date)
    ),
    musical_type_id INTEGER NOT NULL REFERENCES musical_types(id),
    rating INTEGER CHECK (rating BETWEEN 1 AND 5),
    primary_orchestra_id INTEGER NOT NULL,
    bpm REAL CHECK (bpm > 0),
    play_count INTEGER NOT NULL DEFAULT 0 CHECK (play_count >= 0),
    added_at TEXT,
    last_played_at TEXT,
    file_path TEXT,
    is_local INTEGER NOT NULL DEFAULT 0 CHECK (is_local IN (0, 1)),
    is_cortina INTEGER NOT NULL DEFAULT 0 CHECK (is_cortina IN (0, 1)),
    artist TEXT,
    genre TEXT,
    comments TEXT,
    display_color TEXT,
    eq_bass INTEGER NOT NULL DEFAULT 0 CHECK (eq_bass BETWEEN -12 AND 12),
    eq_mid INTEGER NOT NULL DEFAULT 0 CHECK (eq_mid BETWEEN -12 AND 12),
    eq_treble INTEGER NOT NULL DEFAULT 0 CHECK (eq_treble BETWEEN -12 AND 12),
    playback_speed INTEGER NOT NULL DEFAULT 100 CHECK (playback_speed BETWEEN 80 AND 130),
    playback_start_ms INTEGER NOT NULL DEFAULT 0 CHECK (playback_start_ms BETWEEN 0 AND 4294967295),
    playback_end_ms INTEGER CHECK (playback_end_ms BETWEEN 1 AND 4294967295 AND playback_end_ms > playback_start_ms),
    playback_gain_db INTEGER NOT NULL DEFAULT 0 CHECK (playback_gain_db BETWEEN -12 AND 12),
    restored_file_path TEXT,
    prefer_restored INTEGER NOT NULL DEFAULT 0,
    original_restored INTEGER NOT NULL DEFAULT 0,
    instrumental_override INTEGER CHECK (instrumental_override IN (0, 1)),
    FOREIGN KEY (id, primary_orchestra_id) REFERENCES track_orchestras(track_id, orchestra_id)
        DEFERRABLE INITIALLY DEFERRED
) STRICT;

CREATE TRIGGER {table}_register AFTER INSERT ON {table}
BEGIN
    INSERT INTO track_ids(id) VALUES (NEW.id);
END;

CREATE TRIGGER {table}_unregister AFTER DELETE ON {table}
BEGIN
    DELETE FROM track_ids WHERE id = OLD.id;
END;

CREATE TRIGGER {table}_stable_id BEFORE UPDATE OF id ON {table}
WHEN OLD.id != NEW.id
BEGIN
    SELECT RAISE(ABORT, 'Track IDs cannot change');
END;

CREATE TRIGGER {table}_cortina_type BEFORE UPDATE OF is_cortina ON {table}
WHEN OLD.is_cortina = 1 AND NEW.is_cortina = 0 AND EXISTS (
    SELECT 1 FROM playlist_tracks pt JOIN playlists p ON p.id = pt.playlist_id
    WHERE pt.track_id = OLD.id AND p.is_cortina = 1
)
BEGIN
    SELECT RAISE(ABORT, 'Remove the track from its cortina playlists before unmarking it');
END;
