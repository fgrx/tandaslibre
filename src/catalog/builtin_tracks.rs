use super::SHIPPED_DATABASE;
use rusqlite::{params, Connection, OptionalExtension, MAIN_DB};

const REVISION_KEY: &str = "builtin_tracks_revision";
const REVISION: u32 = 10;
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
        "INSERT INTO tracks (id, title, date, musical_type_id, primary_orchestra_id, is_user_track, is_local)
         VALUES (?1, ?2, NULLIF(?3, ''), (SELECT id FROM musical_types WHERE is_builtin AND name = ?4), ?5, 0, 0)",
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

    // Reserve a range for shipped recordings so their IDs stay stable across installations.
    let mut tracks = shipped.prepare(
        "SELECT t.id, t.title, coalesce(t.date, ''), m.name, o.name FROM tracks t
         JOIN musical_types m ON m.id = t.musical_type_id
         JOIN orchestras o ON o.id = t.primary_orchestra_id WHERE t.id < ?1",
    )?;
    let mut tracks = tracks.query([TRACK_ID_OFFSET])?;
    let mut singers = shipped.prepare(
        "SELECT s.name FROM track_singers link JOIN singers s ON s.id = link.singer_id
         WHERE link.track_id = ?1",
    )?;
    while let Some(row) = tracks.next()? {
        let id: i64 = row.get(0)?;
        let existing: Option<bool> = db
            .query_row(
                "SELECT is_user_track FROM tracks WHERE id = ?1",
                [id],
                |row| row.get(0),
            )
            .optional()?;
        if existing == Some(false) {
            continue;
        }
        let title: String = row.get(1)?;
        let date: String = row.get(2)?;
        let style: String = row.get(3)?;
        let orchestra: String = row.get(4)?;
        insert(db, id, &title, &date, &style, &orchestra)?;
        for singer in singers.query_map([id], |row| row.get::<_, String>(0))? {
            link_singer(db, id, &singer?)?;
        }
    }
    db.execute(
        "UPDATE tracks
         SET musical_type_id = (SELECT id FROM musical_types WHERE is_builtin AND name = 'Neo')
         WHERE NOT is_user_track AND NOT is_cortina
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
    fn upgrades_an_existing_catalogue_and_preserves_personal_data() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("catalogue.sqlite");
        std::fs::write(&path, SHIPPED_DATABASE).unwrap();
        let mut db = catalog::connect(&path).unwrap();
        // Simulate an installation with the first release of modern recordings.
        catalog::migrate(&mut db).unwrap();
        db.execute_batch(
            "DELETE FROM tracks WHERE id < -1000054 AND id NOT IN (-1021001, -1036002, -1033018);
             DROP TRIGGER singers_lock_update;
               UPDATE singers SET is_builtin = 0 WHERE name = 'Leonel Capitano';
               UPDATE settings SET value = '1' WHERE key = 'builtin_tracks_revision';
               UPDATE tracks SET rating = 5 WHERE id IN (1, -1000003);
               UPDATE tracks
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
                 FROM tracks t JOIN musical_types m ON m.id = t.musical_type_id
                 JOIN orchestras o ON o.id = t.primary_orchestra_id
                 JOIN track_singers link ON link.track_id = t.id
                 JOIN singers s ON s.id = link.singer_id
                 WHERE t.title = 'Flor de Lino (Vals)' AND o.name = 'Cuarteto SolTango'
                   AND NOT t.is_user_track AND NOT t.is_local AND s.id = ?1",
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
                "SELECT NOT EXISTS (SELECT 1 FROM tracks WHERE id IN (?1, ?2))
                         AND EXISTS (SELECT 1 FROM tracks WHERE id = 1 AND rating = 5)
                         AND EXISTS (SELECT 1 FROM tracks WHERE id = ?3 AND rating = 5)
                         AND 3 = (
                             SELECT count(*) FROM tracks t JOIN musical_types m ON m.id = t.musical_type_id
                             WHERE t.id IN (-1021001, -1036002, -1033018) AND t.rating = 4 AND m.name = 'Neo'
                         )
                         AND NOT EXISTS (SELECT 1 FROM pragma_foreign_key_check)",
                params![TRACK_ID_OFFSET - 22, TRACK_ID_OFFSET - 54, TRACK_ID_OFFSET - 3],
                |row| row.get::<_, bool>(0),
            )
            .unwrap());
        let count = |db: &Connection| {
            db.query_row(
                "SELECT count(*) FROM tracks WHERE id < ?1",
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
        let berretin_count: usize = db
            .query_row(
                "SELECT count(*) FROM tracks t
                 JOIN orchestras o ON o.id = t.primary_orchestra_id
                 WHERE o.name = 'Conjunto Berretín' AND o.is_builtin AND o.is_modern
                   AND NOT t.is_user_track AND NOT t.is_local",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(berretin_count, 40);
        let classic_counts = db
            .prepare(
                "SELECT o.name, count(*) FROM orchestras o
                 JOIN tracks t ON t.primary_orchestra_id = o.id
                 WHERE o.name IN ('Fulvio Salamanca', 'Horacio SALGÁN', 'Rafael Canaro', 'Juan Cambareri',
                                  'Miguel Villasboas', 'Julio Pollero')
                   AND o.is_builtin AND NOT o.is_modern AND NOT t.is_user_track AND NOT t.is_local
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
                ("Fulvio Salamanca".into(), 194),
                ("Horacio SALGÁN".into(), 225),
                ("Juan Cambareri".into(), 70),
                ("Julio Pollero".into(), 23),
                ("Miguel Villasboas".into(), 216),
                ("Rafael Canaro".into(), 94),
            ]
        );
        assert!(db
            .prepare("SELECT 1 FROM tracks WHERE id = -1053001 AND date IS NULL")
            .unwrap()
            .exists([])
            .unwrap());
    }
}
