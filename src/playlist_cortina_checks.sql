CREATE TRIGGER cortina_playlist_track_insert
BEFORE INSERT ON playlist_tracks
WHEN (SELECT is_cortina FROM playlists WHERE id = NEW.playlist_id) = 1
 AND (SELECT is_cortina FROM {table} WHERE id = NEW.track_id) = 0
BEGIN
    SELECT RAISE(ABORT, 'Only cortina tracks can be added to a cortina playlist');
END;

CREATE TRIGGER cortina_playlist_track_update
BEFORE UPDATE OF playlist_id, track_id ON playlist_tracks
WHEN (SELECT is_cortina FROM playlists WHERE id = NEW.playlist_id) = 1
 AND (SELECT is_cortina FROM {table} WHERE id = NEW.track_id) = 0
BEGIN
    SELECT RAISE(ABORT, 'Only cortina tracks can be added to a cortina playlist');
END;

CREATE TRIGGER cortina_playlist_type_update
BEFORE UPDATE OF is_cortina ON playlists
WHEN NEW.is_cortina = 1 AND EXISTS (
    SELECT 1 FROM playlist_tracks pt JOIN {table} t ON t.id = pt.track_id
    WHERE pt.playlist_id = OLD.id AND t.is_cortina = 0
)
BEGIN
    SELECT RAISE(ABORT, 'A cortina playlist can contain only cortina tracks');
END;
