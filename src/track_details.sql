ALTER TABLE musical_genres RENAME TO musical_types;
ALTER TABLE tracks RENAME COLUMN musical_genre_id TO musical_type_id;
ALTER TABLE tandas RENAME COLUMN musical_genre_id TO musical_type_id;
DROP INDEX IF EXISTS musical_genre_unique_name;
CREATE UNIQUE INDEX musical_type_unique_name ON musical_types(trim(name) COLLATE NOCASE);

ALTER TABLE tracks ADD COLUMN genre TEXT;
ALTER TABLE tracks ADD COLUMN comments TEXT;

UPDATE tracks SET is_cortina = 1
WHERE is_cortina = 0
  AND musical_type_id = (SELECT id FROM musical_types WHERE trim(name) = 'Cortina' COLLATE NOCASE);
INSERT INTO orchestras (name)
SELECT 'Unknown' WHERE EXISTS (SELECT 1 FROM tracks WHERE is_cortina = 1)
ON CONFLICT DO NOTHING;

-- Retain the former credit as free text when no artist was entered.
UPDATE tracks
SET artist = coalesce(nullif(trim(artist), ''), (
    SELECT name FROM orchestras WHERE id = primary_orchestra_id AND trim(name) != 'Unknown' COLLATE NOCASE
))
WHERE is_cortina = 1;

-- The existing schema represents an absent primary orchestra with the Unknown link.
DELETE FROM track_orchestras
WHERE (track_id, orchestra_id) IN (
    SELECT id, primary_orchestra_id FROM tracks WHERE is_cortina = 1
);
UPDATE tracks
SET primary_orchestra_id = (SELECT id FROM orchestras WHERE trim(name) = 'Unknown' COLLATE NOCASE)
WHERE is_cortina = 1;
INSERT INTO track_orchestras (track_id, orchestra_id)
SELECT id, primary_orchestra_id FROM tracks WHERE is_cortina = 1
ON CONFLICT DO NOTHING;
