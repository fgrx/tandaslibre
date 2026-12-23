use super::{fingerprint, save_fingerprint, Fingerprint};
use crate::{audio, catalog};
use rusqlite::Connection;
use std::{
    collections::{HashMap, HashSet},
    error::Error,
    path::{Path, PathBuf},
};
use unicode_normalization::UnicodeNormalization;
use walkdir::WalkDir;

type Files = HashMap<String, Option<Fingerprint>>;

// Keep the spelling returned by WalkDir: the scanner compares the full path
// byte for byte, even on filesystems that normalize Unicode.
fn name(path: &Path) -> Option<String> {
    Some(
        path.file_name()?
            .to_str()?
            .nfc()
            .collect::<String>()
            .to_lowercase(),
    )
}

fn best_suffix<'a>(old: &Path, choices: &'a [PathBuf]) -> Option<&'a Path> {
    let mut best = None;
    let mut longest = 1;
    for candidate in choices {
        let score = old
            .ancestors()
            .zip(candidate.ancestors())
            .take_while(|(a, b)| a.file_name().is_some() && name(a) == name(b))
            .count();
        if score > longest {
            longest = score;
            best = Some(candidate.as_path());
        } else if score == longest {
            best = None;
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{i18n::Language, library::scan};
    use std::fs;

    #[test]
    fn reselecting_a_folder_repairs_old_paths_in_multiple_subfolders() {
        let temp = tempfile::tempdir().unwrap();
        let base = temp.path().canonicalize().unwrap();
        let database = base.join("catalog.sqlite");
        fs::write(&database, include_bytes!("../../tandalibredb.sqlite")).unwrap();
        let (_, mut settings) = catalog::open(&database).unwrap();
        let old = base.join("Music");
        let root = old.join("djing");
        fs::create_dir_all(old.join("Cortinas")).unwrap();
        fs::create_dir_all(old.join("Album")).unwrap();
        for folder in ["Cortinas", "Album"] {
            fs::write(old.join(folder).join("A.mp3"), folder).unwrap();
        }
        let run = |path: &Path| scan(&database, path, Language::English).unwrap();
        assert_eq!(run(&old).added, 2);
        fs::write(old.join("Album/restored.wav"), b"restored").unwrap();
        settings
            .db
            .execute(
                "UPDATE tracks SET restored_file_path = ?1 WHERE file_path LIKE '%/Album/A.mp3'",
                [old.join("Album/restored.wav").to_str()],
            )
            .unwrap();
        fs::create_dir_all(root.join("Tangos")).unwrap();
        fs::rename(old.join("Cortinas"), root.join("Cortinas")).unwrap();
        fs::rename(old.join("Album"), root.join("Tangos/Album")).unwrap();
        settings.set_music_directory(root.clone()).unwrap();
        let plan = Plan::prepare(&database, &root, &root).unwrap();
        assert_eq!((plan.count(), plan.missing, plan.conflicts), (3, 0, 0));
        settings.relocate_music(plan).unwrap();
        assert_eq!(run(&root).added, 0);
        assert_eq!(Plan::prepare(&database, &root, &root).unwrap().count(), 0);
    }

    #[test]
    fn moved_library_keeps_ids_across_repeated_scans() {
        let temp = tempfile::tempdir().unwrap();
        let base = temp.path().canonicalize().unwrap();
        let database = base.join("catalog.sqlite");
        fs::write(&database, include_bytes!("../../tandalibredb.sqlite")).unwrap();
        let (_, mut settings) = catalog::open(&database).unwrap();
        let old = base.join("Music");
        let new = base.join("Disque externe");
        fs::create_dir_all(old.join("Vals")).unwrap();
        fs::write(old.join("Vals/A.mp3"), b"one").unwrap();
        fs::write(old.join("B.flac"), b"two").unwrap();
        fs::write(old.join("C.mp3"), b"three").unwrap();
        settings.set_music_directory(old.clone()).unwrap();
        let run = |root: &Path| scan(&database, root, Language::English).unwrap();
        assert_eq!(run(&old).added, 3);
        let db = catalog::connect(&database).unwrap();
        db.execute(
            "UPDATE tracks SET title = 'Edited', bpm = 122, restored_file_path = ?1
                    WHERE file_path LIKE '%/Vals/A.mp3'",
            [old.join("restored.wav").to_str()],
        )
        .unwrap();
        let edited = || {
            db.query_row(
                "SELECT id, file_path, restored_file_path FROM tracks
            WHERE title = 'Edited' AND bpm = 122",
                [],
                |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                    ))
                },
            )
            .unwrap()
        };
        let before = edited();
        db.execute(
            "INSERT INTO playlist_tracks (playlist_id, position, track_id, broadcast_path)
            SELECT id, 1, ?1, ?2 FROM playlists WHERE is_system = 1 AND name = 'broadcast'",
            rusqlite::params![before.0, before.1],
        )
        .unwrap();
        fs::write(old.join("restored.wav"), b"restored").unwrap();
        fs::rename(&old, &new).unwrap();
        fs::rename(new.join("B.flac"), new.join("Renamed.flac")).unwrap();
        fs::remove_file(new.join("C.mp3")).unwrap();
        fs::write(new.join("New.mp3"), b"new").unwrap();
        fs::copy(new.join("Renamed.flac"), new.join("Duplicate.flac")).unwrap();
        let prepare = || Plan::prepare(&database, &old, &new).unwrap();
        let ambiguous = prepare();
        assert_eq!(ambiguous.conflicts, 1);
        assert!(settings.relocate_music(ambiguous).is_err());
        fs::remove_file(new.join("Duplicate.flac")).unwrap();
        fs::write(new.join("C.mp3"), b"unrelated").unwrap();
        assert_eq!(prepare().conflicts, 1);
        fs::remove_file(new.join("C.mp3")).unwrap();
        let plan = prepare();
        assert_eq!((plan.count(), plan.missing, plan.conflicts), (3, 1, 0));
        db.execute_batch(
            "CREATE TRIGGER fail BEFORE UPDATE ON settings BEGIN SELECT RAISE(ABORT, 'fail'); END;",
        )
        .unwrap();
        assert!(settings.relocate_music(plan).is_err());
        assert_eq!(edited(), before);
        assert_eq!(settings.music_directory(), Some(old.as_path()));
        db.execute_batch("DROP TRIGGER fail").unwrap();
        settings.relocate_music(prepare()).unwrap();
        let broadcast: String = db
            .query_row(
                "SELECT broadcast_path FROM playlist_tracks WHERE track_id = ?1",
                [before.0],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(broadcast, edited().1);
        assert_eq!(run(&new).added, 1);
        assert_eq!(run(&new).added, 0);
        assert_eq!(
            edited(),
            (
                before.0,
                new.join("Vals/A.mp3").display().to_string(),
                new.join("restored.wav").display().to_string()
            )
        );
        let (_, reopened) = catalog::open(&database).unwrap();
        assert_eq!(reopened.music_directory(), Some(new.as_path()));
        let next = base.join("Other");
        fs::rename(&new, &next).unwrap();
        settings
            .relocate_music(Plan::prepare(&database, &new, &next).unwrap())
            .unwrap();
        assert_eq!(run(&next).added, 0);
        assert_eq!(edited().0, before.0);
    }
}

fn references(db: &Connection) -> rusqlite::Result<Files> {
    let mut statement = db.prepare(
        "WITH paths(path) AS (
            SELECT file_path FROM tracks UNION SELECT restored_file_path FROM tracks
            UNION SELECT broadcast_path FROM playlist_tracks
         ) SELECT p.path, f.size, f.hash FROM paths p
           LEFT JOIN audio_fingerprints f ON f.path = p.path WHERE trim(p.path) != ''",
    )?;
    let rows = statement.query_map([], |row| {
        let known = match row.get::<_, Option<i64>>(1)? {
            Some(size) => Some(Fingerprint {
                size,
                hash: row.get(2)?,
            }),
            None => None,
        };
        Ok((row.get(0)?, known))
    })?;
    rows.collect()
}

pub(crate) struct Plan {
    pub(crate) nested_cortinas: Option<PathBuf>,
    pub previous: PathBuf,
    pub directory: PathBuf,
    pub missing: usize,
    pub conflicts: usize,
    pub by_path_only: usize,
    pub example: Option<String>,
    original: Files,
    moves: Vec<(String, String, Fingerprint)>,
}

impl Plan {
    pub fn count(&self) -> usize {
        self.moves.len()
    }

    pub fn prepare(database: &Path, old: &Path, new: &Path) -> Result<Self, Box<dyn Error>> {
        let directory = new.canonicalize()?;
        std::fs::read_dir(&directory)?;
        // The original directory may already have disappeared.
        let root = old.canonicalize().unwrap_or_else(|_| old.to_owned());
        let db = catalog::connect(database)?;
        let other = crate::library::roots::cortinas(&db)?;
        let dedicated = other.as_deref() == Some(old);
        // A moved parent can carry the cortina library with it. Match each
        // subtree separately so identical recordings cannot swap identities.
        let nested_cortinas = other.as_ref()
            .filter(|p| !dedicated && !p.exists())
            .and_then(|p| p.strip_prefix(old).ok())
            .map(|suffix| directory.join(suffix))
            .filter(|p| p.is_dir() && p.canonicalize().is_ok_and(|actual| actual == *p));
        let original = references(&db)?;
        let mut moves = Vec::new();
        let mut pending = HashMap::<Fingerprint, Vec<String>>::new();
        let mut missing = 0;
        let mut conflicts = 0;
        let mut by_path_only = 0;
        let mut example = None;
        let mut mismatched = HashSet::new();
        let mut occupied: HashSet<_> = original.keys().cloned().collect();
        let mut candidates = HashMap::<Fingerprint, Vec<String>>::new();
        let mut names = HashMap::<String, Vec<PathBuf>>::new();
        for entry in WalkDir::new(&directory) {
            let entry = entry?;
            if !dedicated && nested_cortinas.as_ref().or(other.as_ref()).is_some_and(|p| entry.path().starts_with(p)) {
                continue;
            }
            if entry.file_type().is_file() && audio::is_audio(entry.path()) {
                if let Some(key) = name(entry.path()) {
                    names.entry(key).or_default().push(entry.into_path());
                }
            }
        }
        for (path, known) in &original {
            let source = Path::new(path);
            if other.as_ref().is_some_and(|p| source.starts_with(p) != dedicated) {
                continue;
            }
            let relative = source.strip_prefix(&root).ok();
            if (source.starts_with(&directory) || relative.is_none()) && source.is_file() {
                continue;
            }
            let choices = name(source)
                .and_then(|key| names.get(&key))
                .map(Vec::as_slice)
                .unwrap_or_default();
            let direct = relative.map(|suffix| directory.join(suffix));
            let target = choices
                .iter()
                .find(|p| Some(*p) == direct.as_ref())
                .map(PathBuf::as_path)
                .or_else(|| best_suffix(source, choices));
            let expected = known.or_else(|| fingerprint(source));
            if let Some((target, actual)) = target.and_then(|p| fingerprint(p).map(|key| (p, key)))
            {
                if expected.is_none_or(|value| value == actual) {
                    let name = target.to_str().ok_or("Invalid UTF-8 path")?.to_owned();
                    if occupied.insert(name.clone()) {
                        if expected.is_none() {
                            by_path_only += 1;
                        }
                        moves.push((path.clone(), name, actual));
                    } else {
                        conflicts += 1;
                        example.get_or_insert_with(|| path.clone());
                    }
                    continue;
                }
                mismatched.insert(path.clone());
            }
            if let Some(key) = expected {
                pending.entry(key).or_default().push(path.clone());
            } else if !choices.is_empty() {
                conflicts += 1;
                example.get_or_insert_with(|| path.clone());
            } else {
                missing += 1;
            }
        }
        // Only search the rest of the folder if a relative path failed.
        if !pending.is_empty() {
            let sizes: HashSet<_> = pending.keys().map(|key| key.size).collect();
            for path in names.values().flatten() {
                let Some(name) = path.to_str() else { continue };
                if occupied.contains(name) || !sizes.contains(&(path.metadata()?.len() as i64)) {
                    continue;
                }
                if let Some(key) = fingerprint(path).filter(|key| pending.contains_key(key)) {
                    candidates.entry(key).or_default().push(name.to_owned());
                }
            }
        }
        for (key, paths) in pending {
            let targets = candidates.remove(&key).unwrap_or_default();
            match (paths.as_slice(), targets.as_slice()) {
                ([from], [to]) => moves.push((from.clone(), to.clone(), key)),
                (_, []) => {
                    for path in paths {
                        if mismatched.contains(&path) {
                            conflicts += 1;
                            example.get_or_insert(path);
                        } else {
                            missing += 1;
                        }
                    }
                }
                _ => {
                    conflicts += paths.len();
                    example.get_or_insert_with(|| paths[0].clone());
                }
            }
        }
        if let (Some(from), Some(to)) = (&other, &nested_cortinas) {
            let nested = Self::prepare(database, from, to)?;
            moves.extend(nested.moves);
            missing += nested.missing;
            conflicts += nested.conflicts;
            by_path_only += nested.by_path_only;
            example = example.or(nested.example);
        }
        Ok(Self {
            nested_cortinas,
            previous: old.to_owned(),
            directory,
            original,
            moves,
            missing,
            conflicts,
            by_path_only,
            example,
        })
    }

    pub(crate) fn current(&self, db: &Connection) -> rusqlite::Result<bool> {
        Ok(self.conflicts == 0 && references(db)? == self.original)
    }

    pub(crate) fn write(&self, db: &rusqlite::Transaction<'_>) -> rusqlite::Result<()> {
        db.execute_batch("CREATE TEMP TABLE relocated(old TEXT PRIMARY KEY, new TEXT UNIQUE)")?;
        {
            let mut insert = db.prepare("INSERT INTO relocated VALUES (?1, ?2)")?;
            for (old, new, key) in &self.moves {
                insert.execute([old, new])?;
                save_fingerprint(db, new, Some(*key))?;
            }
        }
        db.execute_batch(
            "UPDATE tracks SET file_path = r.new FROM relocated r WHERE file_path = r.old;
             UPDATE tracks SET restored_file_path = r.new FROM relocated r WHERE restored_file_path = r.old;
             UPDATE playlist_tracks SET broadcast_path = r.new FROM relocated r WHERE broadcast_path = r.old;
             DELETE FROM audio_fingerprints WHERE path IN (SELECT old FROM relocated);
             DROP TABLE relocated;",
        )
    }
}
