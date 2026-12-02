CREATE TRIGGER playlist_folder_membership_insert
BEFORE INSERT ON playlist_folder_playlists
WHEN (SELECT is_cortina FROM playlist_folders WHERE id = NEW.folder_id)
  != (SELECT is_cortina FROM playlists WHERE id = NEW.playlist_id)
BEGIN
    SELECT RAISE(ABORT, 'The playlist and folder must belong to the same tab');
END;

CREATE TRIGGER playlist_folder_membership_update
BEFORE UPDATE OF folder_id, playlist_id ON playlist_folder_playlists
WHEN (SELECT is_cortina FROM playlist_folders WHERE id = NEW.folder_id)
  != (SELECT is_cortina FROM playlists WHERE id = NEW.playlist_id)
BEGIN
    SELECT RAISE(ABORT, 'The playlist and folder must belong to the same tab');
END;

CREATE TRIGGER playlist_folder_type_update
BEFORE UPDATE OF is_cortina ON playlist_folders
WHEN EXISTS (
    SELECT 1 FROM playlist_folder_playlists pf JOIN playlists p ON p.id = pf.playlist_id
    WHERE pf.folder_id = OLD.id AND p.is_cortina != NEW.is_cortina
)
BEGIN
    SELECT RAISE(ABORT, 'The playlist and folder must belong to the same tab');
END;

CREATE TRIGGER playlist_folder_playlist_type_update
BEFORE UPDATE OF is_cortina ON playlists
WHEN EXISTS (
    SELECT 1 FROM playlist_folder_playlists pf JOIN playlist_folders f ON f.id = pf.folder_id
    WHERE pf.playlist_id = OLD.id AND f.is_cortina != NEW.is_cortina
)
BEGIN
    SELECT RAISE(ABORT, 'The playlist and folder must belong to the same tab');
END;
