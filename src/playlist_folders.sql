CREATE TABLE IF NOT EXISTS playlist_folders (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL CHECK (length(trim(name)) > 0)
) STRICT;

CREATE TABLE IF NOT EXISTS playlist_folder_playlists (
    folder_id INTEGER NOT NULL REFERENCES playlist_folders (id) ON DELETE CASCADE,
    playlist_id INTEGER NOT NULL REFERENCES playlists (id) ON DELETE CASCADE,
    PRIMARY KEY (folder_id, playlist_id)
) STRICT;

CREATE INDEX IF NOT EXISTS playlist_folder_playlists_by_playlist
ON playlist_folder_playlists (playlist_id);
