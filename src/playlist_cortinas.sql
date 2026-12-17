ALTER TABLE playlists ADD COLUMN is_cortina INTEGER NOT NULL DEFAULT 0
    CHECK (is_cortina IN (0, 1));

-- Keep empty and mixed playlists where they were.
UPDATE playlists AS p
SET is_cortina = 1
WHERE p.is_system = 0
  AND EXISTS (SELECT 1 FROM playlist_tracks WHERE playlist_id = p.id)
  AND NOT EXISTS (
      SELECT 1 FROM playlist_tracks pt JOIN tracks t ON t.id = pt.track_id
      WHERE pt.playlist_id = p.id AND t.is_cortina = 0
  );

CREATE TRIGGER cortina_track_type_update
BEFORE UPDATE OF is_cortina ON tracks
WHEN OLD.is_cortina = 1 AND NEW.is_cortina = 0 AND EXISTS (
    SELECT 1 FROM playlist_tracks pt JOIN playlists p ON p.id = pt.playlist_id
    WHERE pt.track_id = OLD.id AND p.is_cortina = 1
)
BEGIN
    SELECT RAISE(ABORT, 'Remove the track from its cortina playlists before unmarking it');
END;
