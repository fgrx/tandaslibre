ALTER TABLE tracks RENAME COLUMN playback_speed TO previous_playback_speed;
ALTER TABLE tracks ADD COLUMN playback_speed INTEGER NOT NULL DEFAULT 100 CHECK (playback_speed BETWEEN 80 AND 130);
UPDATE tracks SET playback_speed = previous_playback_speed WHERE previous_playback_speed != 100;
ALTER TABLE tracks DROP COLUMN previous_playback_speed;
