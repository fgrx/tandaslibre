INSERT INTO musical_types (name) VALUES ('Other') ON CONFLICT DO NOTHING;

UPDATE tracks
SET is_cortina = 1,
    musical_type_id = (SELECT id FROM musical_types WHERE trim(name) = 'Other' COLLATE NOCASE)
WHERE musical_type_id = (SELECT id FROM musical_types WHERE trim(name) = 'Cortina' COLLATE NOCASE);

UPDATE tandas
SET musical_type_id = (SELECT id FROM musical_types WHERE trim(name) = 'Other' COLLATE NOCASE)
WHERE musical_type_id = (SELECT id FROM musical_types WHERE trim(name) = 'Cortina' COLLATE NOCASE);

DELETE FROM musical_types WHERE trim(name) = 'Cortina' COLLATE NOCASE;
