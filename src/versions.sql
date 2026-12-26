-- The active file stays on tracks, so all existing editors and playback consumers
-- read the same preference. Only inactive files need a separate playback snapshot.
INSERT OR IGNORE INTO settings(key,value) VALUES('group_versions','true');
CREATE TABLE IF NOT EXISTS audio_versions(
    track_id INTEGER NOT NULL REFERENCES tracks(id) ON DELETE CASCADE,
    file_path TEXT PRIMARY KEY,
    restored_file_path TEXT, prefer_restored INTEGER NOT NULL, original_restored INTEGER NOT NULL,
    eq_bass INTEGER, eq_mid INTEGER, eq_treble INTEGER, playback_speed INTEGER,
    playback_gain_db INTEGER, playback_start_ms INTEGER, playback_end_ms INTEGER
) STRICT;
CREATE INDEX IF NOT EXISTS versions_owner ON audio_versions(track_id);
-- A moved or repaired file may now point to the favorite itself. Never
-- remove an audio file or a separate restoration when folding such links.
DELETE FROM audio_versions AS v WHERE EXISTS (
    SELECT 1 FROM tracks t WHERE t.id=v.track_id AND t.file_path=v.file_path
    AND (v.restored_file_path IS NULL OR v.restored_file_path IS t.restored_file_path)
);
CREATE TRIGGER IF NOT EXISTS version_path_converged AFTER UPDATE OF file_path ON tracks
WHEN NEW.file_path IS NOT OLD.file_path
BEGIN
    DELETE FROM audio_versions WHERE track_id=NEW.id AND file_path=NEW.file_path
        AND (restored_file_path IS NULL OR restored_file_path IS NEW.restored_file_path);
END;
CREATE TRIGGER IF NOT EXISTS alternate_path_converged AFTER UPDATE OF file_path,track_id ON audio_versions
WHEN EXISTS (SELECT 1 FROM tracks t WHERE t.id=NEW.track_id AND t.file_path=NEW.file_path
    AND (NEW.restored_file_path IS NULL OR NEW.restored_file_path IS t.restored_file_path))
BEGIN
    DELETE FROM audio_versions WHERE file_path=NEW.file_path;
END;
-- An identical copy needs no listening decision. It does not count as a
-- completed comparison for cleanup. Unknown fingerprints stay pending.
CREATE VIEW IF NOT EXISTS versions_to_compare AS
    SELECT DISTINCT v.track_id
    FROM audio_versions v JOIN tracks t ON t.id=v.track_id
    LEFT JOIN version_state s ON s.track_id=v.track_id
    LEFT JOIN audio_fingerprints a ON a.path=t.file_path
    LEFT JOIN audio_fingerprints b ON b.path=v.file_path
    WHERE NOT coalesce(s.compared,0) AND (a.hash IS NULL OR b.hash IS NULL
        OR a.size<>b.size OR a.hash<>b.hash
        OR t.restored_file_path IS NOT NULL OR v.restored_file_path IS NOT NULL);
CREATE INDEX IF NOT EXISTS versions_main_path ON tracks(file_path) WHERE file_path IS NOT NULL;
CREATE INDEX IF NOT EXISTS versions_restored_path ON audio_versions(restored_file_path) WHERE restored_file_path IS NOT NULL;
CREATE VIEW IF NOT EXISTS version_files AS
    SELECT id AS track_id,file_path,restored_file_path,prefer_restored,original_restored,
           eq_bass,eq_mid,eq_treble,playback_speed,playback_gain_db,playback_start_ms,playback_end_ms
    FROM tracks WHERE file_path IS NOT NULL
    UNION ALL SELECT * FROM audio_versions;
CREATE TABLE IF NOT EXISTS version_notes(
    path TEXT PRIMARY KEY, label TEXT DEFAULT '', note TEXT DEFAULT '',
    quality INTEGER CHECK(quality BETWEEN 1 AND 5)
) STRICT;
CREATE TABLE IF NOT EXISTS version_state(
    track_id INTEGER PRIMARY KEY REFERENCES tracks(id) ON DELETE CASCADE,
    compared INTEGER NOT NULL DEFAULT 0
) STRICT;
CREATE TABLE IF NOT EXISTS version_matches(
    a INTEGER REFERENCES tracks(id) ON DELETE CASCADE,
    b INTEGER REFERENCES tracks(id) ON DELETE CASCADE,
    dismissed INTEGER NOT NULL DEFAULT 0, PRIMARY KEY(a,b), CHECK(a<b)
) STRICT;
CREATE INDEX IF NOT EXISTS versions_match_b ON version_matches(b);
CREATE VIEW IF NOT EXISTS version_candidates AS
    SELECT m.a AS track_id,m.b AS candidate FROM version_matches m
    JOIN tracks t ON t.id=m.b WHERE NOT m.dismissed AND NOT t.is_cortina AND trim(t.file_path)<>''
    UNION ALL
    SELECT m.b,m.a FROM version_matches m
    JOIN tracks t ON t.id=m.a WHERE NOT m.dismissed AND NOT t.is_cortina AND trim(t.file_path)<>'';
CREATE TRIGGER IF NOT EXISTS version_rename AFTER UPDATE OF file_path ON tracks
WHEN NEW.file_path IS NOT OLD.file_path AND NEW.file_path IS NOT NULL
 AND NOT EXISTS(SELECT 1 FROM audio_versions WHERE file_path=OLD.file_path)
BEGIN
    UPDATE OR IGNORE version_notes SET path=NEW.file_path WHERE path=OLD.file_path;
END;
