CREATE TABLE IF NOT EXISTS tanda_folders (
    id INTEGER PRIMARY KEY,
    parent_id INTEGER REFERENCES tanda_folders (id) ON DELETE CASCADE,
    name TEXT NOT NULL CHECK (length(trim(name)) > 0),
    icon TEXT
) STRICT;

CREATE INDEX IF NOT EXISTS tanda_folders_by_parent ON tanda_folders (parent_id);

CREATE TABLE IF NOT EXISTS tanda_folder_tandas (
    id INTEGER PRIMARY KEY,
    tanda_id INTEGER NOT NULL REFERENCES tandas (id) ON DELETE CASCADE,
    folder_id INTEGER NOT NULL REFERENCES tanda_folders (id) ON DELETE CASCADE,
    UNIQUE (tanda_id, folder_id)
) STRICT;

CREATE INDEX IF NOT EXISTS tanda_folder_tandas_by_folder ON tanda_folder_tandas (folder_id);
