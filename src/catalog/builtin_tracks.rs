use super::SHIPPED_DATABASE;
use rusqlite::{params, Connection, OptionalExtension, MAIN_DB};
use std::collections::HashMap;

const REVISION_KEY: &str = "builtin_tracks_revision";
const REVISION: u32 = 13;
const CLASSIC_OFFSET: i64 = -2_000_000;
pub(super) const TRACK_ID_OFFSET: i64 = -1_000_000;

pub(super) fn insert(
    db: &Connection,
    id: i64,
    title: &str,
    date: &str,
    style: &str,
    orchestra: &str,
) -> rusqlite::Result<()> {
    let orchestra_id: i64 = db.query_row(
        "SELECT id FROM orchestras WHERE is_builtin AND name = ?1",
        [orchestra],
        |row| row.get(0),
    )?;
    db.execute(
        "INSERT INTO builtin_tracks (id, title, date, musical_type_id, primary_orchestra_id)
         VALUES (?1, ?2, NULLIF(?3, ''), (SELECT id FROM musical_types WHERE is_builtin AND name = ?4), ?5)",
        params![id, title, date, style, orchestra_id],
    )?;
    db.execute(
        "INSERT INTO track_orchestras (track_id, orchestra_id) VALUES (?1, ?2)",
        params![id, orchestra_id],
    )?;
    Ok(())
}

pub(super) fn link_singer(db: &Connection, id: i64, singer: &str) -> rusqlite::Result<()> {
    db.execute(
        "INSERT INTO track_singers (track_id, singer_id)
         VALUES (?1, (SELECT id FROM singers WHERE is_builtin AND trim(name) = ?2 COLLATE NOCASE))",
        params![id, singer],
    )?;
    Ok(())
}

#[derive(Hash, Eq, PartialEq)]
struct Recording {
    orchestra: String,
    title: String,
    date: String,
    singers: Vec<String>,
}

impl Recording {
    fn new(orchestra: &str, title: &str, date: &str, singers: &[String]) -> Self {
        let mut singers: Vec<_> = singers.iter().map(|s| super::key(s)).collect();
        singers.sort();
        Self {
            orchestra: super::key(orchestra),
            title: super::key(title),
            date: date.to_owned(),
            singers,
        }
    }
}

fn retire_classics(db: &Connection) -> rusqlite::Result<HashMap<Recording, usize>> {
    // Only the published ranges from revisions 1–10. Leave manually classified
    // recordings and any track with personal state or external links in place.
    let unclassified = if super::has_track_column(db, "instrumental")? {
        "1"
    } else {
        "instrumental_override IS NULL"
    };
    db.execute_batch(&format!(
        "DELETE FROM builtin_tracks AS t
         WHERE (t.id BETWEEN 1 AND 19132
             OR t.id BETWEEN -1051094 AND -1051001
             OR t.id BETWEEN -1052070 AND -1052001
             OR t.id BETWEEN -1053216 AND -1053001
             OR t.id BETWEEN -1054023 AND -1054001
             OR t.id BETWEEN -1057190 AND -1057001
             OR t.id BETWEEN -1057206 AND -1057203
             OR (t.id BETWEEN -1058039 AND -1058001 AND t.id != -1058005))
           AND primary_orchestra_id IN (SELECT id FROM orchestras WHERE is_builtin AND NOT is_modern)
           AND NOT is_local AND NOT is_cortina AND file_path IS NULL AND restored_file_path IS NULL
           AND rating IS NULL AND bpm IS NULL AND play_count = 0 AND last_played_at IS NULL
           AND artist IS NULL AND genre IS NULL AND comments IS NULL AND display_color IS NULL
           AND eq_bass = 0 AND eq_mid = 0 AND eq_treble = 0 AND playback_speed = 100
           AND playback_start_ms = 0 AND playback_end_ms IS NULL AND playback_gain_db = 0
           AND NOT prefer_restored AND NOT original_restored AND {unclassified}
           AND NOT EXISTS (SELECT 1 FROM track_tags WHERE track_id = t.id)
           AND t.id NOT IN (SELECT track_id FROM tanda_tracks)
           AND t.id NOT IN (SELECT track_id FROM playlist_tracks);",
    ))?;
    let mut retained = HashMap::new();
    let mut tracks = db.prepare(
        "SELECT t.id, o.name, t.title, t.date FROM builtin_tracks t
         JOIN orchestras o ON o.id = t.primary_orchestra_id
         WHERE t.id > ?1 AND o.is_builtin AND NOT o.is_modern AND NOT t.is_cortina
           AND t.title IS NOT NULL AND t.date IS NOT NULL",
    )?;
    let mut voices = db.prepare(
        "SELECT s.name FROM track_singers l JOIN singers s ON s.id = l.singer_id WHERE l.track_id = ?1",
    )?;
    let mut rows = tracks.query([CLASSIC_OFFSET])?;
    while let Some(row) = rows.next()? {
        let singers = voices
            .query_map([row.get::<_, i64>(0)?], |r| r.get(0))?
            .collect::<Result<Vec<String>, _>>()?;
        let recording = Recording::new(
            &row.get::<_, String>(1)?,
            &row.get::<_, String>(2)?,
            &row.get::<_, String>(3)?,
            &singers,
        );
        *retained.entry(recording).or_default() += 1;
    }
    Ok(retained)
}

pub(super) fn migrate(db: &Connection) -> rusqlite::Result<()> {
    if !crate::reference_data::Kind::Orchestra.has_origin(db)? {
        return Ok(());
    }
    let revision: Option<String> = db
        .query_row(
            "SELECT value FROM settings WHERE key = ?1",
            [REVISION_KEY],
            |row| row.get(0),
        )
        .optional()?;
    let revision = revision
        .and_then(|value| value.parse::<u32>().ok())
        .unwrap_or_default();
    if revision >= REVISION {
        return Ok(());
    }

    let mut shipped = Connection::open_in_memory()?;
    shipped.deserialize_bytes(MAIN_DB, SHIPPED_DATABASE)?;
    let singer_names = shipped
        .prepare(
            "SELECT DISTINCT s.name FROM track_singers link
             JOIN singers s ON s.id = link.singer_id WHERE link.track_id < ?1",
        )?
        .query_map([TRACK_ID_OFFSET], |row| row.get(0))?
        .collect::<Result<Vec<String>, _>>()?;
    crate::reference_data::add_builtin_singers(db, &singer_names)?;
    let mut retained = if revision < 11 {
        retire_classics(db)?
    } else {
        HashMap::new()
    };

    // Reserve a range for shipped recordings so their IDs stay stable across installations.
    let mut tracks = shipped.prepare(
        "SELECT t.id, t.title, coalesce(t.date, ''), m.name, o.name, t.genre, t.instrumental_override
         FROM builtin_tracks t
         JOIN musical_types m ON m.id = t.musical_type_id
         JOIN orchestras o ON o.id = t.primary_orchestra_id WHERE t.id < ?1",
    )?;
    let mut tracks = tracks.query([TRACK_ID_OFFSET])?;
    let mut singers = shipped.prepare(
        "SELECT s.name FROM track_singers link JOIN singers s ON s.id = link.singer_id
         WHERE link.track_id = ?1",
    )?;
    let mut existing = db.prepare("SELECT 1 FROM track_ids WHERE id = ?1")?;
    let explicit = super::has_track_column(db, "instrumental")?;
    while let Some(row) = tracks.next()? {
        let id: i64 = row.get(0)?;
        if existing.exists([id])? {
            continue;
        }
        let title: String = row.get(1)?;
        let date: String = row.get(2)?;
        let style: String = row.get(3)?;
        let orchestra: String = row.get(4)?;
        let credits = singers
            .query_map([id], |row| row.get(0))?
            .collect::<Result<Vec<String>, _>>()?;
        if id < CLASSIC_OFFSET && !retained.is_empty() {
            let recording = Recording::new(&orchestra, &title, &date, &credits);
            if let Some(count) = retained.get_mut(&recording) {
                if *count > 0 {
                    *count -= 1;
                    continue;
                }
            }
        }
        insert(db, id, &title, &date, &style, &orchestra)?;
        if explicit {
            db.prepare_cached("UPDATE builtin_tracks SET genre=?2, instrumental=?3 WHERE id=?1")?
                .execute(params![id, row.get::<_, Option<String>>(5)?,
                    row.get::<_, Option<bool>>(6)?.unwrap_or(credits.is_empty())])?;
        } else if id < CLASSIC_OFFSET {
            db.prepare_cached(
                "UPDATE builtin_tracks SET genre=?2, instrumental_override=?3 WHERE id=?1",
            )?
            .execute(params![
                id,
                row.get::<_, Option<String>>(5)?,
                row.get::<_, Option<bool>>(6)?
            ])?;
        }
        for singer in credits {
            link_singer(db, id, &singer)?;
        }
    }
    db.execute(
        "UPDATE builtin_tracks
         SET musical_type_id = (SELECT id FROM musical_types WHERE is_builtin AND name = 'Neo')
         WHERE ?1 < 10 AND NOT is_cortina
           AND primary_orchestra_id IN (
               SELECT id FROM orchestras WHERE is_builtin
                 AND (name IN ('Bajofondo', 'Tanghetto', 'Narcotango')
                      OR (?1 < 4 AND name IN ('Gotan Project', 'Otros Aires')))
           )
           AND musical_type_id != (SELECT id FROM musical_types WHERE is_builtin AND name = 'Neo')",
        [revision],
    )?;
    db.execute(
        "INSERT INTO settings (key, value) VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![REVISION_KEY, REVISION.to_string()],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog;

    #[test]
    fn revision_eleven_preserves_linked_classics_without_duplicating_the_take() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("revision10.sqlite");
        std::fs::write(&path, SHIPPED_DATABASE).unwrap();
        let mut db = catalog::connect(&path).unwrap();
        catalog::migrate(&mut db).unwrap();
        db.execute_batch(
            "BEGIN;
             UPDATE settings SET value='10' WHERE key='builtin_tracks_revision';
             DELETE FROM builtin_tracks WHERE id < -2000000;
             INSERT INTO builtin_tracks(id,title,date,musical_type_id,primary_orchestra_id)
             VALUES (1,'Recuerdos de bohemia','1946-03-12',1,34),
                    (2,'Archived favorite','1948',1,34),
                    (3,'Tagged','1948',1,34),
                    (4,'Local','1948',1,34),
                    (-1053001,'Retired','1948',1,93);
             INSERT INTO track_orchestras SELECT id,primary_orchestra_id FROM builtin_tracks
             WHERE id>0 OR id=-1053001;
             INSERT INTO playlists(id,name) VALUES (10,'Personal playlist');
             INSERT INTO playlist_tracks(playlist_id,position,track_id) VALUES (10,1,1);
             INSERT INTO tandas(id,musical_type_id) VALUES (10,1);
             INSERT INTO tanda_tracks VALUES (10,1,2);
             INSERT INTO track_tags SELECT 3,min(id) FROM tags;
             UPDATE builtin_tracks SET file_path='local.flac' WHERE id=4;
             COMMIT;",
        )
        .unwrap();
        for _ in 0..2 {
            catalog::migrate(&mut db).unwrap();
            assert!(db.query_row(
                "SELECT (SELECT count(*) FROM builtin_tracks WHERE id>0)=4
                   AND NOT EXISTS (SELECT 1 FROM track_ids WHERE id=-1053001)
                   AND EXISTS (SELECT 1 FROM playlist_tracks WHERE track_id=1)
                   AND EXISTS (SELECT 1 FROM tanda_tracks WHERE track_id=2)
                   AND EXISTS (SELECT 1 FROM track_tags WHERE track_id=3)
                   AND EXISTS (SELECT 1 FROM builtin_tracks WHERE id=4 AND file_path='local.flac')
                   AND 2=(SELECT count(*) FROM builtin_tracks WHERE title='Recuerdos de Bohemia'
                          COLLATE NOCASE AND date='1946-03-12' AND primary_orchestra_id=34)
                   AND EXISTS (SELECT 1 FROM builtin_tracks t JOIN track_singers l ON t.id=l.track_id
                               JOIN singers s ON s.id=l.singer_id WHERE t.title='Recuerdos de Bohemia'
                               AND t.date='1946-03-12' AND s.name='Alberto Marino'
                               AND t.instrumental=0 AND t.genre='Tango')
                   AND NOT EXISTS (SELECT 1 FROM pragma_foreign_key_check)",
                [], |row| row.get::<_, bool>(0),
            ).unwrap());
        }
    }

    #[test]
    fn upgrades_an_existing_catalogue_and_preserves_personal_data() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("catalogue.sqlite");
        std::fs::write(&path, SHIPPED_DATABASE).unwrap();
        let mut db = catalog::connect(&path).unwrap();
        // Simulate an installation with the first release of modern recordings.
        catalog::migrate(&mut db).unwrap();
        db.execute_batch(
            "DELETE FROM builtin_tracks WHERE id < -1000054 AND id NOT IN (-1021001, -1036002, -1033018);
             BEGIN;
             INSERT INTO builtin_tracks (id,title,date,musical_type_id,primary_orchestra_id)
             VALUES (1,'Personal favorite','1941',1,2), (2,'Obsolete','1942',1,2);
             INSERT INTO track_orchestras VALUES (1,2),(2,2);
             COMMIT;
             DROP TRIGGER singers_lock_update;
               UPDATE singers SET is_builtin = 0 WHERE name = 'Leonel Capitano';
               UPDATE settings SET value = '1' WHERE key = 'builtin_tracks_revision';
               UPDATE builtin_tracks SET rating = 5 WHERE id IN (1, -1000003);
               UPDATE builtin_tracks
               SET musical_type_id = (SELECT id FROM musical_types WHERE is_builtin AND name = 'Tango'),
                   rating = 4
               WHERE id IN (-1021001, -1036002, -1033018);",
         )
         .unwrap();
        let singer_id: i64 = db
            .query_row(
                "SELECT id FROM singers WHERE name = 'Leonel Capitano'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        db.execute_batch(
            "CREATE TRIGGER singers_lock_update BEFORE UPDATE ON singers
             WHEN OLD.is_builtin OR NEW.is_builtin
             BEGIN SELECT RAISE(ABORT, 'Catalogue entry is locked'); END;",
        )
        .unwrap();

        catalog::migrate(&mut db).unwrap();
        catalog::migrate(&mut db).unwrap();
        let track: (String, String, String, bool) = db
            .query_row(
                "SELECT o.name, t.date, m.name, s.is_builtin
                 FROM builtin_tracks t JOIN musical_types m ON m.id = t.musical_type_id
                 JOIN orchestras o ON o.id = t.primary_orchestra_id
                 JOIN track_singers link ON link.track_id = t.id
                 JOIN singers s ON s.id = link.singer_id
                 WHERE t.title = 'Flor de Lino (Vals)' AND o.name = 'Cuarteto SolTango'
                   AND NOT t.is_local AND s.id = ?1",
                [singer_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .unwrap();
        assert_eq!(
            track,
            (
                "Cuarteto SolTango".into(),
                "2023-08-18".into(),
                "Vals".into(),
                true
            )
        );
        assert!(db
            .query_row(
                "SELECT NOT EXISTS (SELECT 1 FROM builtin_tracks WHERE id IN (?1, ?2))
                          AND EXISTS (SELECT 1 FROM builtin_tracks WHERE id = 1 AND rating = 5)
                          AND NOT EXISTS (SELECT 1 FROM track_ids WHERE id = 2)
                         AND EXISTS (SELECT 1 FROM builtin_tracks WHERE id = ?3 AND rating = 5)
                         AND 3 = (
                             SELECT count(*) FROM builtin_tracks t JOIN musical_types m ON m.id = t.musical_type_id
                             WHERE t.id IN (-1021001, -1036002, -1033018) AND t.rating = 4 AND m.name = 'Neo'
                         )
                         AND NOT EXISTS (SELECT 1 FROM pragma_foreign_key_check)",
                params![TRACK_ID_OFFSET - 22, TRACK_ID_OFFSET - 54, TRACK_ID_OFFSET - 3],
                |row| row.get::<_, bool>(0),
            )
            .unwrap());
        let count = |db: &Connection| {
            db.query_row(
                "SELECT count(*) FROM builtin_tracks WHERE id < ?1",
                [TRACK_ID_OFFSET],
                |row| row.get::<_, usize>(0),
            )
            .unwrap()
        };
        let mut shipped = Connection::open_in_memory().unwrap();
        shipped
            .deserialize_bytes(MAIN_DB, SHIPPED_DATABASE)
            .unwrap();
        assert_eq!(count(&db), count(&shipped));
        for (name, expected) in [
            ("Conjunto Berretín", 40),
            ("DeLeones Tango Orquesta", 12),
            ("Roulotte Tango", 74),
        ] {
            let count: usize = db.query_row(
                "SELECT count(*) FROM builtin_tracks t
                 JOIN orchestras o ON o.id = t.primary_orchestra_id
                 WHERE o.name = ?1 AND o.is_builtin AND o.is_modern
                   AND NOT t.is_local",
                [name],
                |row| row.get(0),
            )
            .unwrap();
            assert_eq!(count, expected, "{name}");
        }
        let classic_counts = db
            .prepare(
                "SELECT o.name, count(*) FROM orchestras o
                 JOIN builtin_tracks t ON t.primary_orchestra_id = o.id
                 WHERE o.name IN ('Fulvio Salamanca', 'Horacio SALGÁN', 'Rafael Canaro', 'Juan Cambareri',
                                  'Miguel Villasboas', 'Julio Pollero', 'Manuel Pizarro', 'Quintin Verdu')
                   AND o.is_builtin AND NOT o.is_modern AND NOT t.is_local
                 GROUP BY o.name ORDER BY o.name",
            )
            .unwrap()
            .query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, usize>(1)?)))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(
            classic_counts,
            [
                ("Fulvio Salamanca".into(), 133),
                ("Horacio SALGÁN".into(), 393),
                ("Juan Cambareri".into(), 92),
                ("Julio Pollero".into(), 47),
                ("Manuel Pizarro".into(), 241),
                ("Miguel Villasboas".into(), 46),
                ("Quintin Verdu".into(), 80),
                ("Rafael Canaro".into(), 92),
            ]
        );
        assert!(db
            .prepare("SELECT 1 FROM builtin_tracks WHERE title = 'Recuerdos de Bohemia'
                      AND date = '1946-03-12' AND genre = 'Tango'
                      GROUP BY primary_orchestra_id HAVING count(*) = 2 AND sum(instrumental) = 1")
            .unwrap()
            .exists([])
            .unwrap());
    }
}
