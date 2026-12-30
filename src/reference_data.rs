use crate::catalog::{key, SHIPPED_DATABASE};
use crate::library::{OTHER_TYPE, UNKNOWN_ORCHESTRA};
use rusqlite::{params, Connection};
use std::collections::HashMap;

pub(crate) fn type_order(name: &str) -> (usize, String) {
    let priority = ["Tango", "Vals", "Milonga"]
        .iter()
        .position(|ty| name.trim().eq_ignore_ascii_case(ty))
        .unwrap_or(3);
    (priority, name.to_lowercase())
}

pub(crate) const ORCHESTRA_ORDER: &str =
    "is_modern, ranking NULLS LAST, name COLLATE NOCASE, id";

// Editors can add several names before saving. Keep their future rank's
// alphabetical insertion range in the list that excludes the placeholder.
pub(crate) fn orchestra_draft_range(
    db: &Connection,
    rank: Option<i64>,
) -> rusqlite::Result<std::ops::Range<usize>> {
    db.query_row(
        "SELECT count(*) FILTER (WHERE ranking < ?1 OR (?1 IS NULL AND ranking IS NOT NULL)),
                count(*) FILTER (WHERE ranking IS ?1)
         FROM orchestras WHERE NOT is_modern AND trim(name) != ?2 COLLATE NOCASE",
        params![rank, UNKNOWN_ORCHESTRA],
        |row| {
            let start: usize = row.get(0)?;
            Ok(start..start + row.get::<_, usize>(1)?)
        },
    )
}

fn name_order(table: &str) -> &'static str {
    if table == "orchestras" {
        ORCHESTRA_ORDER
    } else {
        "name COLLATE NOCASE, id"
    }
}

pub(crate) fn choices(
    db: &Connection,
    table: &str,
    excluded: Option<&str>,
) -> rusqlite::Result<Vec<(i64, String)>> {
    let mut names = crate::library::named_ids(
        db,
        &format!(
            "SELECT id, name FROM {table} WHERE ?1 IS NULL OR trim(name) != ?1 COLLATE NOCASE
             ORDER BY {}",
            name_order(table)
        ),
        [excluded],
    )?;
    if table == "musical_types" {
        names.sort_by_cached_key(|(_, name)| type_order(name));
    }
    Ok(names)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Orchestra,
    Singer,
    Tag,
    MusicalType,
}

#[derive(Clone)]
pub(crate) struct Entry {
    pub id: i64,
    pub name: String,
    pub is_builtin: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Usage {
    pub tracks: i64,
    pub tandas: i64,
}

impl Usage {
    pub fn is_used(self) -> bool {
        self.tracks != 0 || self.tandas != 0
    }
}

impl Kind {
    pub const ALL: [Self; 4] = [Self::Orchestra, Self::Singer, Self::Tag, Self::MusicalType];

    pub fn table(self) -> &'static str {
        match self {
            Self::Orchestra => "orchestras",
            Self::Singer => "singers",
            Self::Tag => "tags",
            Self::MusicalType => "musical_types",
        }
    }

    pub fn fallback(self) -> Option<&'static str> {
        match self {
            Self::Orchestra => Some(UNKNOWN_ORCHESTRA),
            Self::Singer | Self::Tag => None,
            Self::MusicalType => Some(OTHER_TYPE),
        }
    }

    pub fn has_origin(self, db: &Connection) -> rusqlite::Result<bool> {
        db.query_row(
            "SELECT EXISTS (SELECT 1 FROM pragma_table_info(?1) WHERE name = 'is_builtin')",
            [self.table()],
            |row| row.get(0),
        )
    }

    pub fn entries(self, db: &Connection) -> rusqlite::Result<Vec<Entry>> {
        let mut entries = db.prepare(&format!(
            "SELECT id, name, is_builtin FROM {} ORDER BY {}",
            self.table(),
            name_order(self.table())
        ))?
        .query_map([], |row| {
            Ok(Entry {
                id: row.get(0)?,
                name: row.get(1)?,
                is_builtin: row.get(2)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
        if self == Self::MusicalType {
            entries.sort_by_cached_key(|entry| type_order(&entry.name));
        }
        Ok(entries)
    }

    pub fn save_name(
        self,
        db: &Connection,
        entry: Option<&Entry>,
        name: &str,
    ) -> rusqlite::Result<()> {
        let table = self.table();
        let changed = if let Some(entry) = entry {
            db.execute(
                &format!(
                    "UPDATE {table} SET name = ?1 WHERE id = ?2 AND name = ?3 AND NOT is_builtin"
                ),
                params![name, entry.id, entry.name],
            )?
        } else {
            db.execute(&format!("INSERT INTO {table} (name) VALUES (?1)"), [name])?
        };
        if changed == 0 {
            return Err(rusqlite::Error::QueryReturnedNoRows);
        }
        Ok(())
    }

    pub fn name_taken(
        self,
        db: &Connection,
        entry: Option<&Entry>,
        name: &str,
    ) -> rusqlite::Result<bool> {
        db.query_row(
            &format!(
                "SELECT EXISTS (SELECT 1 FROM {} WHERE trim(name) = ?1 COLLATE NOCASE
                 AND id IS NOT ?2)",
                self.table()
            ),
            params![name, entry.map(|entry| entry.id)],
            |row| row.get(0),
        )
    }

    pub fn usage(self, db: &Connection, id: i64) -> rusqlite::Result<Usage> {
        let (tracks, tandas) = match self {
            Self::Orchestra => (
                "track_orchestras WHERE orchestra_id = ?1",
                "tandas WHERE primary_orchestra_id = ?1",
            ),
            Self::Singer => (
                "track_singers WHERE singer_id = ?1",
                "tandas WHERE id IN (
                    SELECT tt.tanda_id FROM tanda_tracks tt
                    JOIN track_singers ts USING (track_id) WHERE ts.singer_id = ?1
                )",
            ),
            Self::Tag => (
                "track_tags WHERE tag_id = ?1",
                "tanda_tags WHERE tag_id = ?1",
            ),
            Self::MusicalType => (
                "all_tracks WHERE musical_type_id = ?1",
                "tandas WHERE musical_type_id = ?1",
            ),
        };
        db.query_row(
            &format!("SELECT (SELECT count(*) FROM {tracks}), (SELECT count(*) FROM {tandas})"),
            [id],
            |row| {
                Ok(Usage {
                    tracks: row.get(0)?,
                    tandas: row.get(1)?,
                })
            },
        )
    }

    pub fn remove(
        self,
        tx: &rusqlite::Transaction<'_>,
        entry: &Entry,
        replacement: Option<&Entry>,
    ) -> rusqlite::Result<()> {
        let table = self.table();
        if let Some(replacement) = replacement {
            let exists = tx.query_row(
                &format!("SELECT EXISTS (SELECT 1 FROM {table} WHERE id = ?1 AND name = ?2)"),
                params![replacement.id, replacement.name],
                |row| row.get::<_, bool>(0),
            )?;
            if !exists || replacement.id == entry.id {
                return Err(rusqlite::Error::QueryReturnedNoRows);
            }
            let statements: &[&str] = match self {
                Self::Orchestra => &[
                    "INSERT INTO track_orchestras (track_id, orchestra_id)
                     SELECT track_id, ?2 FROM track_orchestras WHERE orchestra_id = ?1
                     ON CONFLICT DO NOTHING",
                    "UPDATE tracks SET primary_orchestra_id = ?2 WHERE primary_orchestra_id = ?1",
                    "UPDATE builtin_tracks SET primary_orchestra_id = ?2 WHERE primary_orchestra_id = ?1",
                    "UPDATE tandas SET primary_orchestra_id = ?2 WHERE primary_orchestra_id = ?1",
                ],
                Self::Singer => &[
                    "INSERT INTO track_singers (track_id, singer_id)
                     SELECT track_id, ?2 FROM track_singers WHERE singer_id = ?1
                     ON CONFLICT DO NOTHING",
                ],
                Self::Tag => &[
                    "INSERT INTO track_tags (track_id, tag_id)
                     SELECT track_id, ?2 FROM track_tags WHERE tag_id = ?1 ON CONFLICT DO NOTHING",
                    "INSERT INTO tanda_tags (tanda_id, tag_id)
                     SELECT tanda_id, ?2 FROM tanda_tags WHERE tag_id = ?1 ON CONFLICT DO NOTHING",
                ],
                Self::MusicalType => &[
                    "UPDATE tracks SET musical_type_id = ?2 WHERE musical_type_id = ?1",
                    "UPDATE builtin_tracks SET musical_type_id = ?2 WHERE musical_type_id = ?1",
                    "UPDATE tandas SET musical_type_id = ?2 WHERE musical_type_id = ?1",
                ],
            };
            for sql in statements {
                tx.execute(sql, [entry.id, replacement.id])?;
            }
            let delete_links = match self {
                Self::Orchestra => Some("DELETE FROM track_orchestras WHERE orchestra_id = ?1"),
                Self::Singer => Some("DELETE FROM track_singers WHERE singer_id = ?1"),
                Self::Tag | Self::MusicalType => None,
            };
            if let Some(sql) = delete_links {
                tx.execute(sql, [entry.id])?;
            }
        } else if self.usage(tx, entry.id)?.is_used() {
            // Some foreign keys cascade; never let a removal silently discard associations.
            return Err(rusqlite::Error::InvalidQuery);
        }
        let changed = tx.execute(
            &format!("DELETE FROM {table} WHERE id = ?1 AND name = ?2 AND NOT is_builtin"),
            params![entry.id, entry.name],
        )?;
        if changed == 0 {
            return Err(rusqlite::Error::QueryReturnedNoRows);
        }
        Ok(())
    }
}

// Names from the shipped database, independent of the IDs used by older copies.
const ORCHESTRAS: &[&str] = &[
    "José BASSO",
    "Rodolfo BIAGI",
    "Miguel CALÓ",
    "Francisco CANARO",
    "Adolfo CARABELLI",
    "Ángel D'AGOSTINO",
    "Juan D'ARIENZO",
    "Alfredo DE ANGELIS",
    "Julio DE CARO",
    "Lucio DEMARE",
    "Carlos DI SARLI",
    "Edgardo DONATO",
    "Domingo FEDERICO",
    "Roberto FIRPO",
    "Enrique FRANCINI",
    "FRANCINI-PONTIER",
    "Osvaldo FRESEDO",
    "José GARCIA",
    "Carlos GARDEL",
    "Alfredo GOBBI",
    "Pedro LAURENZ",
    "Francisco LOMUTO",
    "Osmar MADERNA",
    "Ricardo MALERBA",
    "Orquesta TÍPICA VICTOR",
    "Astor PIAZZOLLA",
    "Armando PONTIER",
    "Osvaldo PUGLIESE",
    "Enrique RODRÍGUEZ",
    "Francisco ROTUNDO",
    "Horacio SALGÁN",
    "Florindo SASSONE",
    "Ricardo TANTURI",
    "Aníbal TROILO",
    "Héctor VARELA",
    "Donato RACCIATTI",
    "Orquesta TÍPICA BRUNSWICK",
    "Juan MAGLIO",
    "Adolfo BERÓN",
    UNKNOWN_ORCHESTRA,
];
pub(crate) const MODERN_ORCHESTRAS: &[(&str, &[&str])] = &[
    ("Astillero", &[]),
    ("Bandonegro", &[]),
    ("Color Tango", &[]),
    ("Conjunto Berretín", &["Tango Berretín"]),
    ("Cuarteto SolTango", &["Sol Tango"]),
    ("DeLeones Tango Orquesta", &[]),
    ("El Cachivache Quinteto", &["El Cachivache"]),
    ("Hyperion Ensemble", &[]),
    ("La Chicana", &[]),
    ("La Juan D'Arienzo", &[]),
    ("Los Herederos del Compás", &[]),
    ("Los Mancifesta", &[]),
    ("Los Reyes del Tango", &[]),
    ("Los Solistas de D'Arienzo", &[]),
    (
        "Orquesta Escuela de Tango Emilio Balcarce",
        &["Orquesta Escuela de Tango"],
    ),
    (
        "Orquesta Gente de Tango",
        &["Orquesta Gente de Tango Dir. Guillermo Durante"],
    ),
    ("Orquesta Rascasuelos", &[]),
    ("Orquesta Típica Andariega", &[]),
    ("Orquesta Típica Fernández Fierro", &[]),
    ("Orquesta Típica Julián Peralta", &[]),
    ("Orquesta Típica La Vidú", &["La Vidú", "Típica La Vidú"]),
    (
        "Orquesta Típica Misteriosa Buenos Aires",
        &[
            "Típica Misterios Buenos Aires",
            "Típica Misteriosa Buenos Aires",
            "Misteriosa Buenos Aires",
            "La Típica Misteriosa",
            "Típica Misteriosa",
            "Orquesta Típica Misteriosa",
        ],
    ),
    ("Orquesta Típica Sans Souci", &["Sans Souci"]),
    ("Otros Aires", &[]),
    (
        "Pablo Valle Sexteto",
        &["Pablo Valle", "Sexteto Pablo Valle"],
    ),
    ("Quinteto Negro La Boca", &[]),
    ("Romántica Milonguera", &["Orquesta Romántica Milonguera"]),
    (
        "Roulotte Tango",
        &["Collectif Roulotte Tango", "Típica Roulotte Tango"],
    ),
    ("Sexteto Fantasma", &[]),
    ("Sexteto Milonguero", &[]),
    ("Sexteto Visceral", &[]),
    ("Solo Tango Orquesta", &["Solo Tango"]),
    ("Sonder Tango", &[]),
    ("Tango Bardo", &[]),
    ("Tango Lorca", &[]),
    ("Tango Spleen", &["Tango Spleen Orquesta"]),
    ("Típica Messiez", &["Orquesta Típica Messiez"]),
    ("Bajofondo", &["Bajofondo Tango Club"]),
    ("Cuarteto Mulenga", &[]),
    ("Fabio Hager Sexteto", &["Sexteto Fabio Hager"]),
    ("Gotan Project", &[]),
    ("La Auténtica Milonguera", &["Orquesta La Auténtica Milonguera"]),
    ("La Máquina Invisible", &[]),
    ("La Martino Orquesta Típica", &["La Martino"]),
    ("Narcotango", &[]),
    ("Orquesta El Arranque", &["El Arranque"]),
    ("Orquesta Silbando", &["Silbando"]),
    ("Orquesta Típica Ciudad Baigón", &["Ciudad Baigón"]),
    ("Orquesta Típica Pichuco", &["Típica Pichuco"]),
    (
        "Orquesta Típica Sentimental y Canyengue",
        &["Sentimental y Canyengue"],
    ),
    ("Orquesta Típica Villa Urquiza", &["Típica Villa Urquiza"]),
    ("Orquesta Victoria", &["Orquesta Típica Victoria", "Típica Victoria"]),
    ("Sexteto Cristal", &[]),
    ("Tanghetto", &[]),
    ("Tosca Tango Orchestra", &["Tosca Tango"]),
];
const ADDITIONAL_CLASSIC_ORCHESTRAS: &[(&str, &[&str], Option<i64>)] = &[
    ("Manuel Pizarro", &[], Some(4)),
    ("Quintin Verdu", &[], Some(4)),
    ("Julio Pollero", &[], None),
    ("Juan Cambareri", &[], None),
    ("Hugo Díaz", &[], None),
    ("Rafael Canaro", &[], None),
    ("Miguel Villasboas", &[], None),
    ("Fulvio Salamanca", &["Fluvio Salamanca"], Some(3)),
];

pub(crate) fn orchestra_credit_aliases(name: &str) -> Vec<String> {
    let name_key = key(name);
    if let Some((_, aliases)) = MODERN_ORCHESTRAS
        .iter()
        .find(|(canonical, _)| key(canonical) == name_key)
    {
        return aliases.iter().map(|alias| key(alias)).collect();
    }
    // Historical bandleaders commonly appear under their surname alone.
    // A word in an ensemble's name is not an alias (e.g. "Aires").
    let classic = ADDITIONAL_CLASSIC_ORCHESTRAS
        .iter()
        .find(|(canonical, _, _)| key(canonical) == name_key);
    let canonical = ORCHESTRAS
        .iter()
        .copied()
        .find(|canonical| key(canonical) == name_key)
        .or_else(|| classic.map(|&(canonical, _, _)| canonical));
    let aliases = classic.map_or(&[][..], |&(_, aliases, _)| aliases);
    canonical
        .and_then(|canonical| canonical.split_once(char::is_whitespace))
        .map(|(_, short)| key(short))
        .into_iter()
        .chain(aliases.iter().map(|alias| key(alias)))
        .collect()
}

const TAGS: &[&str] = &[
    "romantic",
    "energetic",
    "funny",
    "dramatic",
    "sad",
    "joyful",
    "fast tempo",
    "medium tempo",
    "slow tempo",
    "complex",
    "easy",
    "good sound quality",
    "poor sound quality",
];
const TYPES: &[&str] = &["Tango", "Vals", "Milonga", "Neo", "Foxtrot", OTHER_TYPE];

pub(crate) fn migrate(db: &Connection) -> rusqlite::Result<()> {
    for (kind, names) in [
        (Kind::Orchestra, ORCHESTRAS),
        (Kind::Singer, &[]),
        (Kind::Tag, TAGS),
        (Kind::MusicalType, TYPES),
    ] {
        let table = kind.table();
        if kind.has_origin(db)?
            || !db.query_row(
                "SELECT EXISTS (SELECT 1 FROM sqlite_schema WHERE type = 'table' AND name = ?1)",
                [table],
                |row| row.get::<_, bool>(0),
            )?
        {
            continue;
        }
        db.execute_batch(&format!(
            "ALTER TABLE {table} ADD COLUMN is_builtin INTEGER NOT NULL DEFAULT 0
             CHECK (is_builtin IN (0, 1));"
        ))?;
        if let Some(fallback) = kind.fallback() {
            db.execute(
                &format!("INSERT INTO {table} (name) VALUES (?1) ON CONFLICT DO NOTHING"),
                [fallback],
            )?;
        }
        let mut mark = db.prepare(&format!(
            "UPDATE {table} SET is_builtin = 1 WHERE trim(name) = ?1 COLLATE NOCASE"
        ))?;
        if kind == Kind::Singer {
            let mut shipped = Connection::open_in_memory()?;
            shipped.deserialize_bytes("main", SHIPPED_DATABASE)?;
            let mut singers = shipped.prepare("SELECT name FROM singers")?;
            for name in singers.query_map([], |row| row.get::<_, String>(0))? {
                mark.execute([name?])?;
            }
        } else {
            for name in names {
                mark.execute([name])?;
            }
        }
        install_lock_triggers(db, table)?;
    }
    if Kind::Orchestra.has_origin(db)? {
        migrate_builtin_orchestras(db)?;
    }
    Ok(())
}

fn migrate_builtin_orchestras(db: &Connection) -> rusqlite::Result<()> {
    let has_modern = db.query_row(
        "SELECT EXISTS (SELECT 1 FROM pragma_table_info('orchestras') WHERE name = 'is_modern')",
        [],
        |row| row.get::<_, bool>(0),
    )?;
    if !has_modern {
        db.execute_batch(
            "ALTER TABLE orchestras ADD COLUMN is_modern INTEGER NOT NULL DEFAULT 0
             CHECK (is_modern IN (0, 1));",
        )?;
    }
    let builtins = db
        .prepare("SELECT name, is_modern, ranking FROM orchestras WHERE is_builtin")?
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, (row.get::<_, bool>(1)?, row.get::<_, Option<i64>>(2)?)))
        })?
        .collect::<Result<HashMap<_, _>, _>>()?;
    let mut seeds = MODERN_ORCHESTRAS
        .iter()
        .map(|&(name, aliases)| (name, aliases, true, None))
        .chain(
            ADDITIONAL_CLASSIC_ORCHESTRAS
                .iter()
                .map(|&(name, aliases, ranking)| (name, aliases, false, ranking)),
        )
        .filter(|&(name, _, modern, ranking)| match builtins.get(name) {
            Some(&(current, rank)) => current != modern || (rank.is_none() && ranking.is_some()),
            None => true,
        })
        .peekable();
    if seeds.peek().is_none() {
        return Ok(());
    }
    // The catalogue migration runs in a transaction, including replacement of the locks.
    db.execute_batch(
        "DROP TRIGGER orchestras_lock_insert;
         DROP TRIGGER orchestras_lock_update;
         DROP TRIGGER orchestras_lock_delete;",
    )?;
    let existing = Kind::Orchestra.entries(db)?;
    for (name, aliases, modern, ranking) in seeds {
        let name_key = key(name);
        let alias_keys: Vec<_> = aliases.iter().map(|alias| key(alias)).collect();
        let matched = existing
            .iter()
            .find(|entry| entry.name == name)
            .or_else(|| existing.iter().find(|entry| key(&entry.name) == name_key))
            .or_else(|| {
                existing
                    .iter()
                    .find(|entry| alias_keys.contains(&key(&entry.name)))
            });
        if let Some(entry) = matched {
            db.execute(
                "UPDATE orchestras SET name = ?1, is_builtin = 1, is_modern = ?2,
                 ranking = coalesce(?3, ranking) WHERE id = ?4",
                params![name, modern, ranking, entry.id],
            )?;
        } else {
            db.execute(
                "INSERT INTO orchestras (name, is_builtin, is_modern, ranking) VALUES (?1, 1, ?2, ?3)",
                params![name, modern, ranking],
            )?;
        }
    }
    install_lock_triggers(db, Kind::Orchestra.table())
}

pub(crate) fn add_builtin_singers(db: &Connection, names: &[String]) -> rusqlite::Result<()> {
    let mut is_builtin = db.prepare(
        "SELECT 1 FROM singers WHERE is_builtin AND trim(name) = ?1 COLLATE NOCASE",
    )?;
    let mut missing = Vec::new();
    for name in names {
        if !is_builtin.exists([name])? {
            missing.push(name);
        }
    }
    if missing.is_empty() {
        return Ok(());
    }
    // Called inside the catalogue migration transaction.
    db.execute_batch(
        "DROP TRIGGER singers_lock_insert;
         DROP TRIGGER singers_lock_update;
         DROP TRIGGER singers_lock_delete;",
    )?;
    for name in missing {
        // Keep the existing ID if a user had already added the singer.
        if db.execute(
            "UPDATE singers SET is_builtin = 1 WHERE trim(name) = ?1 COLLATE NOCASE",
            [name],
        )? == 0
        {
            db.execute("INSERT INTO singers (name, is_builtin) VALUES (?1, 1)", [name])?;
        }
    }
    install_lock_triggers(db, Kind::Singer.table())
}

pub(crate) fn install_lock_triggers(db: &Connection, table: &str) -> rusqlite::Result<()> {
    // Include key collisions so SQLite's REPLACE cannot implicitly delete a locked row.
    let collision = format!(
        "EXISTS (SELECT 1 FROM {table} WHERE is_builtin
                 AND (id = NEW.id OR trim(name) = trim(NEW.name) COLLATE NOCASE))"
    );
    db.execute_batch(&format!(
        "CREATE TRIGGER {table}_lock_insert BEFORE INSERT ON {table}
         WHEN NEW.is_builtin OR {collision}
         BEGIN SELECT RAISE(ABORT, 'Catalogue entry is locked'); END;
         CREATE TRIGGER {table}_lock_update BEFORE UPDATE ON {table}
         WHEN OLD.is_builtin OR NEW.is_builtin OR {collision}
         BEGIN SELECT RAISE(ABORT, 'Catalogue entry is locked'); END;
         CREATE TRIGGER {table}_lock_delete BEFORE DELETE ON {table}
         WHEN OLD.is_builtin
         BEGIN SELECT RAISE(ABORT, 'Catalogue entry is locked'); END;"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog;

    #[test]
    fn picker_order_keeps_modern_orchestras_last_and_dance_types_first() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(
            "CREATE TABLE orchestras(id INTEGER PRIMARY KEY, name TEXT, ranking INTEGER, is_modern INTEGER);
             INSERT INTO orchestras(name, ranking, is_modern) VALUES
                ('Alpha', NULL, 1), ('Bravo', NULL, 0), ('Zulu', 1, 0),
                ('Delta', 2, 0), ('charlie', 2, 0), ('Echo', 1, 1), ('Unknown', NULL, 0);
             CREATE TABLE musical_types(id INTEGER PRIMARY KEY, name TEXT);
             INSERT INTO musical_types(name) VALUES
                ('Neo'), ('Milonga'), ('Foxtrot'), ('Vals'), ('Tango');",
        )
        .unwrap();
        let names = |table, excluded| {
            choices(&db, table, excluded)
                .unwrap()
                .into_iter()
                .map(|(_, name)| name)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            names("orchestras", Some("Unknown")),
            ["Zulu", "charlie", "Delta", "Bravo", "Echo", "Alpha"]
        );
        assert_eq!(orchestra_draft_range(&db, Some(2)).unwrap(), 1..3);
        assert_eq!(orchestra_draft_range(&db, None).unwrap(), 3..4);
        assert_eq!(
            names("musical_types", None),
            ["Tango", "Vals", "Milonga", "Foxtrot", "Neo"]
        );
    }

    #[test]
    fn migration_locks_the_shipped_entries_and_keeps_existing_additions_personal() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("catalog.sqlite");
        std::fs::write(&path, include_bytes!("../tandalibredb.sqlite")).unwrap();
        let original = catalog::connect(&path).unwrap();
        let shipped_singers: usize = original
            .query_row("SELECT count(*) FROM singers", [], |row| row.get(0))
            .unwrap();
        for kind in Kind::ALL {
            original
                .execute(
                    &format!(
                        "INSERT INTO {} (id, name) VALUES (9000, 'Imported')",
                        kind.table()
                    ),
                    [],
                )
                .unwrap();
        }
        drop(original);
        let (_, settings) = catalog::open(&path).unwrap();
        for (kind, builtin_count) in [
            (
                Kind::Orchestra,
                40 + MODERN_ORCHESTRAS.len() + ADDITIONAL_CLASSIC_ORCHESTRAS.len(),
            ),
            (Kind::Singer, shipped_singers),
            (Kind::Tag, 13),
            (Kind::MusicalType, 6),
        ] {
            let table = kind.table();
            let entries = kind.entries(&settings.db).unwrap();
            assert_eq!(
                entries.iter().filter(|entry| entry.is_builtin).count(),
                builtin_count
            );
            let personal = entries.iter().find(|entry| !entry.is_builtin).unwrap();
            assert_eq!(personal.name, "Imported");
            let builtin = entries.iter().find(|entry| entry.is_builtin).unwrap();
            for sql in [
                format!("UPDATE {table} SET name = 'Changed' WHERE id = ?1"),
                format!("UPDATE {table} SET is_builtin = 0 WHERE id = ?1"),
                format!("DELETE FROM {table} WHERE id = ?1"),
                format!("INSERT OR REPLACE INTO {table} (id, name) VALUES (?1, 'Changed')"),
            ] {
                assert!(settings.db.execute(&sql, [builtin.id]).is_err(), "{sql}");
            }
            kind.save_name(&settings.db, Some(personal), "Renamed")
                .unwrap();
        }
        drop(settings);
        let (_, settings) = catalog::open(&path).unwrap();
        for kind in Kind::ALL {
            assert!(kind
                .entries(&settings.db)
                .unwrap()
                .iter()
                .any(|entry| { entry.id == 9000 && entry.name == "Renamed" && !entry.is_builtin }));
        }
    }

    #[test]
    fn modern_orchestras_upgrade_a_locked_catalogue_without_losing_track_links() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("catalog.sqlite");
        crate::catalog::seed_user_tracks(&path, &[]).unwrap();
        let db = catalog::connect(&path).unwrap();
        db.execute_batch(
            "ALTER TABLE orchestras ADD COLUMN is_builtin INTEGER NOT NULL DEFAULT 0;
             UPDATE orchestras SET is_builtin = 1;
             UPDATE orchestras SET name = 'Tipica Misterios Buenos AIres', is_builtin = 0
             WHERE name = 'Orquesta Típica Misteriosa Buenos Aires';
             INSERT INTO track_orchestras (track_id, orchestra_id)
             SELECT 1, id FROM orchestras WHERE name = 'Tipica Misterios Buenos AIres';",
        )
        .unwrap();
        let orchestra_id: i64 = db
            .query_row(
                "SELECT id FROM orchestras WHERE name = 'Tipica Misterios Buenos AIres'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        install_lock_triggers(&db, Kind::Orchestra.table()).unwrap();
        drop(db);

        for _ in 0..2 {
            let (_, settings) = catalog::open(&path).unwrap();
            let db = &settings.db;
            let modern = db
                .prepare("SELECT name FROM orchestras WHERE is_builtin AND is_modern ORDER BY name")
                .unwrap()
                .query_map([], |row| row.get::<_, String>(0))
                .unwrap()
                .collect::<Result<Vec<_>, _>>()
                .unwrap();
            let mut expected: Vec<_> = MODERN_ORCHESTRAS.iter().map(|(name, _)| *name).collect();
            expected.sort_unstable();
            assert_eq!(modern, expected);

            let (name, tracks) = db
                .query_row(
                    "SELECT name, EXISTS (SELECT 1 FROM track_orchestras
                         WHERE orchestra_id = o.id AND track_id = 1)
                     FROM orchestras o WHERE id = ?1",
                    [orchestra_id],
                    |row| Ok((row.get::<_, String>(0)?, row.get::<_, bool>(1)?)),
                )
                .unwrap();
            assert_eq!(name, "Orquesta Típica Misteriosa Buenos Aires");
            assert!(tracks);
            assert!(db
                .execute(
                    "UPDATE orchestras SET is_modern = 0 WHERE id = ?1",
                    [orchestra_id],
                )
                .is_err());
            assert!(!db
                .query_row("SELECT is_modern FROM orchestras WHERE id = 1", [], |row| {
                    row.get::<_, bool>(0)
                })
                .unwrap());
        }
    }

    #[test]
    fn adds_new_builtin_orchestras_to_an_already_migrated_catalogue() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("catalogue.sqlite");
        crate::catalog::seed_user_tracks(&path, &[]).unwrap();
        let db = catalog::connect(&path).unwrap();
        db.execute_batch(
            "ALTER TABLE orchestras ADD COLUMN is_builtin INTEGER NOT NULL DEFAULT 0;
             ALTER TABLE orchestras ADD COLUMN is_modern INTEGER NOT NULL DEFAULT 0;
             DELETE FROM builtin_tracks WHERE primary_orchestra_id IN (
                 SELECT id FROM orchestras WHERE name IN
                    ('Fulvio Salamanca', 'Rafael Canaro', 'Juan Cambareri', 'Miguel Villasboas', 'Julio Pollero')
             );
             DELETE FROM orchestras WHERE name IN
                 ('Fulvio Salamanca', 'Rafael Canaro', 'Juan Cambareri', 'Miguel Villasboas', 'Julio Pollero');
             INSERT INTO orchestras (id, name) VALUES (9000, 'juan cambareri');
             INSERT INTO orchestras (id, name, ranking) VALUES (9001, 'Fluvio Salamanca', 4);
              UPDATE orchestras SET is_builtin = 1, is_modern = 1 WHERE name = 'Bandonegro';
              UPDATE orchestras SET is_builtin = 1, ranking = NULL WHERE name = 'Quintin Verdu';
             UPDATE orchestras SET name = 'El Arranque' WHERE name = 'Orquesta El Arranque';
             INSERT INTO track_orchestras (track_id, orchestra_id)
             SELECT 1, id FROM orchestras WHERE name IN ('El Arranque', 'juan cambareri', 'Fluvio Salamanca');",
        )
        .unwrap();
        let id_for = |name| {
            db.query_row("SELECT id FROM orchestras WHERE name = ?1", [name], |row| {
                row.get::<_, i64>(0)
            })
            .unwrap()
        };
        let bandonegro = id_for("Bandonegro");
        let arranque = id_for("El Arranque");
        install_lock_triggers(&db, Kind::Orchestra.table()).unwrap();
        drop(db);

        for _ in 0..2 {
            let (_, settings) = catalog::open(&path).unwrap();
            let db = &settings.db;
            let flags = |name| {
                db.query_row(
                    "SELECT id, is_builtin, is_modern FROM orchestras WHERE name = ?1",
                    [name],
                    |row| {
                        Ok((
                            row.get::<_, i64>(0)?,
                            row.get::<_, bool>(1)?,
                            row.get::<_, bool>(2)?,
                        ))
                    },
                )
                .unwrap()
            };
            assert_eq!(flags("Juan Cambareri"), (9000, true, false));
            for name in ["Manuel Pizarro", "Quintin Verdu"] {
                assert!(db.query_row(
                    "SELECT is_builtin AND NOT is_modern AND ranking = 4 FROM orchestras WHERE name = ?1",
                    [name],
                    |row| row.get::<_, bool>(0),
                ).unwrap());
            }
            assert_eq!(flags("Fulvio Salamanca"), (9001, true, false));
            assert_eq!(
                db.query_row("SELECT ranking FROM orchestras WHERE id = 9001", [], |row| {
                    row.get::<_, i64>(0)
                })
                .unwrap(),
                3
            );
            let (_, builtin, modern) = flags("Julio Pollero");
            assert!(builtin && !modern);
            assert_eq!(flags("Bandonegro"), (bandonegro, true, true));
            assert_eq!(flags("Orquesta El Arranque"), (arranque, true, true));
            let (_, builtin, modern) = flags("Sexteto Cristal");
            assert!(builtin && modern);
            assert!(db
                .query_row(
                    "SELECT count(*) = 3 FROM track_orchestras
                     WHERE track_id = 1 AND orchestra_id IN (?1, 9000, 9001)",
                    [arranque],
                    |row| row.get::<_, bool>(0),
                )
                .unwrap());
        }
    }

    #[test]
    fn removing_a_used_singer_preserves_track_credits_with_the_replacement() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("catalog.sqlite");
        crate::catalog::seed_user_tracks(&path, &[]).unwrap();
        let (_, mut settings) = catalog::open(&path).unwrap();
        let tx = settings.db.transaction().unwrap();
        let kind = Kind::Singer;
        kind.save_name(&tx, None, "Personal singer").unwrap();
        let entries = kind.entries(&tx).unwrap();
        let personal = entries.iter().find(|entry| !entry.is_builtin).unwrap();
        let builtin = entries.iter().find(|entry| entry.is_builtin).unwrap();
        tx.execute(
            "INSERT INTO track_singers (track_id, singer_id)
             VALUES (1, ?1), (2, ?1), (1, ?2) ON CONFLICT DO NOTHING",
            [personal.id, builtin.id],
        )
        .unwrap();
        assert_eq!(kind.usage(&tx, personal.id).unwrap().tracks, 2);
        assert!(kind.remove(&tx, personal, None).is_err());

        kind.remove(&tx, personal, Some(builtin)).unwrap();
        tx.commit().unwrap();

        assert!(!kind
            .entries(&settings.db)
            .unwrap()
            .iter()
            .any(|entry| entry.id == personal.id));
        let credited_tracks = settings
            .db
            .query_row(
                "SELECT count(*) FROM track_singers WHERE singer_id = ?1 AND track_id IN (1, 2)",
                [builtin.id],
                |row| row.get::<_, i64>(0),
            )
            .unwrap();
        assert_eq!(credited_tracks, 2);
    }
}
