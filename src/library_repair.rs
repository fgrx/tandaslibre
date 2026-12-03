use crate::{audio, catalog};
use rusqlite::{params, Connection, TransactionBehavior};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    fs::{self, File},
    io::{self, ErrorKind},
    path::{Path, PathBuf},
};
use unicode_normalization::UnicodeNormalization;
use walkdir::WalkDir;

#[derive(Clone)]
pub(crate) struct Issue {
    pub path: String,
    pub titles: BTreeSet<String>,
    pub unavailable: bool,
    credits: HashSet<(String, String)>,
    filename_credits: HashSet<(String, String)>,
    fingerprint: Option<Fingerprint>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct Fingerprint {
    size: i64,
    hash: [u8; 32],
}

pub(crate) fn migrate(db: &Connection) -> rusqlite::Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS audio_fingerprints (
             path TEXT PRIMARY KEY NOT NULL, size INTEGER NOT NULL, hash BLOB NOT NULL
         );",
    )
}

pub(crate) fn fingerprint(path: &Path) -> Option<Fingerprint> {
    if !path.is_file() {
        return None;
    }
    let mut file = File::open(path).ok()?;
    let before = file.metadata().ok()?;
    if !before.is_file() {
        return None;
    }
    let mut digest = blake3::Hasher::new();
    let size = io::copy(&mut file, &mut digest).ok()?;
    let after = file.metadata().ok()?;
    if size != before.len()
        || size != after.len()
        || before.modified().ok() != after.modified().ok()
    {
        return None;
    }
    Some(Fingerprint {
        size: size.try_into().ok()?,
        hash: *digest.finalize().as_bytes(),
    })
}

pub(crate) fn save_fingerprint(
    db: &Connection,
    path: &str,
    fingerprint: Option<Fingerprint>,
) -> rusqlite::Result<()> {
    if let Some(Fingerprint { size, hash }) = fingerprint {
        db.prepare_cached(
            "INSERT INTO audio_fingerprints VALUES (?1, ?2, ?3)
             ON CONFLICT(path) DO UPDATE SET size = excluded.size, hash = excluded.hash",
        )?
        .execute(params![path, size, hash.as_slice()])?;
    }
    Ok(())
}

pub(crate) fn new_fingerprint(
    db: &Connection,
    path: &Path,
) -> rusqlite::Result<Option<Fingerprint>> {
    let known: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM audio_fingerprints WHERE path = ?1)",
        [path.to_str()],
        |row| row.get(0),
    )?;
    Ok(if known { None } else { fingerprint(path) })
}

const REFERENCES: &str =
    "SELECT file_path AS path, id AS track FROM tracks WHERE trim(file_path) != ''
     UNION
     SELECT pt.broadcast_path, pt.track_id FROM playlist_tracks pt
     JOIN playlists p ON p.id = pt.playlist_id
     WHERE p.name = 'broadcast' AND p.is_system = 1 AND trim(pt.broadcast_path) != ''";

pub(crate) fn backfill(database: &Path) -> rusqlite::Result<()> {
    let db = catalog::connect(database)?;
    let paths = db
        .prepare(&format!(
            "SELECT DISTINCT path FROM ({REFERENCES})
             WHERE path NOT IN (SELECT path FROM audio_fingerprints)"
        ))?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    let mut insert = db.prepare(&format!(
        "INSERT OR IGNORE INTO audio_fingerprints
         SELECT ?1, ?2, ?3 WHERE EXISTS (SELECT 1 FROM ({REFERENCES}) WHERE path = ?1)"
    ))?;
    for path in paths {
        if matches!(presence(Path::new(&path)), Presence::File) {
            if let Some(Fingerprint { size, hash }) = fingerprint(Path::new(&path)) {
                insert.execute(params![path, size, hash.as_slice()])?;
            }
        }
    }
    Ok(())
}

enum Presence {
    File,
    Missing,
    Unavailable,
}

pub(crate) fn file_name(issue: &Issue) -> Option<String> {
    if issue.unavailable {
        return None;
    }
    // Imported databases may still contain Windows drive paths or UNC paths.
    let path = issue.path.as_str();
    let name = if path.as_bytes().get(1..3) == Some(b":\\") || path.starts_with("\\\\") {
        path.rsplit('\\').next().filter(|name| !name.is_empty())?
    } else {
        Path::new(path).file_name()?.to_str()?
    };
    Some(name.nfc().collect())
}

fn presence(path: &Path) -> Presence {
    if !path.is_absolute() {
        return Presence::Missing;
    }
    match fs::metadata(path) {
        Ok(metadata) if metadata.is_file() => {
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            if let (Some(saved), Ok(actual)) = (path.file_name(), path.canonicalize()) {
                if let Some(actual) = actual.file_name() {
                    let saved: String = saved.to_string_lossy().nfc().collect();
                    let actual: String = actual.to_string_lossy().nfc().collect();
                    if saved != actual
                        && saved.to_lowercase() == actual.to_lowercase()
                        && fs::symlink_metadata(path).is_ok_and(|metadata| !metadata.is_symlink())
                    {
                        return Presence::Missing;
                    }
                }
            }
            Presence::File
        }
        Err(error) if error.kind() == ErrorKind::NotFound => Presence::Missing,
        _ => Presence::Unavailable,
    }
}

pub(crate) fn check(database: &Path) -> rusqlite::Result<Vec<Issue>> {
    let db = catalog::connect(database)?;
    let mut statement = db.prepare(&format!(
        "SELECT r.path, coalesce(t.title, ''), coalesce(t.artist, ''),
                coalesce(o.name, ''), f.size, f.hash
         FROM ({REFERENCES}) r JOIN tracks t ON t.id = r.track
         LEFT JOIN orchestras o ON o.id = t.primary_orchestra_id
         LEFT JOIN audio_fingerprints f ON f.path = r.path"
    ))?;
    let rows = statement.query_map([], |row| {
        let fingerprint = row
            .get::<_, Option<i64>>(4)?
            .zip(
                row.get::<_, Option<Vec<u8>>>(5)?
                    .and_then(|hash| hash.try_into().ok()),
            )
            .map(|(size, hash)| Fingerprint { size, hash });
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            [row.get::<_, String>(2)?, row.get::<_, String>(3)?],
            fingerprint,
        ))
    })?;
    let mut issues = BTreeMap::<_, Issue>::new();
    let mut present = HashSet::new();
    for row in rows {
        let (path, title, artists, fingerprint) = row?;
        if present.contains(&path) {
            continue;
        }
        if !issues.contains_key(&path) {
            let unavailable = match presence(Path::new(&path)) {
                Presence::File => {
                    present.insert(path);
                    continue;
                }
                Presence::Missing => false,
                Presence::Unavailable => true,
            };
            issues.insert(
                path.clone(),
                Issue {
                    path: path.clone(),
                    titles: BTreeSet::new(),
                    unavailable,
                    credits: HashSet::new(),
                    filename_credits: HashSet::new(),
                    fingerprint,
                },
            );
        }
        let issue = issues.get_mut(&path).unwrap();
        let title_key = catalog::key(&title);
        if !title_key.is_empty() {
            if let Some(orchestra) = artists.iter().rev().find(|artist| {
                let key = catalog::key(artist);
                !key.is_empty() && key != catalog::key(crate::library::UNKNOWN_ORCHESTRA)
            }) {
                issue
                    .filename_credits
                    .insert((title.clone(), orchestra.clone()));
            }
            issue.titles.insert(title);
            for artist in artists {
                let artist = catalog::key(&artist);
                if !artist.is_empty() && artist != catalog::key(crate::library::UNKNOWN_ORCHESTRA) {
                    issue.credits.insert((title_key.clone(), artist));
                }
            }
        }
    }
    Ok(issues.into_values().collect())
}

#[derive(Default)]
pub(crate) struct Search {
    pub candidates: HashMap<String, BTreeSet<PathBuf>>,
    probable: HashMap<String, BTreeSet<PathBuf>>,
    pub skipped: usize,
    pub unreadable_roots: Vec<PathBuf>,
}

// A single edit can affect at most one edge of a title of six or more characters.
// The edges keep the approximate lookup independent of the total number of tracks.
fn title_edges(title: &str) -> Option<[&str; 2]> {
    let prefix_end = title.char_indices().nth(2)?.0;
    let suffix_start = title.char_indices().rev().nth(1)?.0;
    Some([&title[..prefix_end], &title[suffix_start..]])
}

fn filename_titles(title: &str, orchestra: &audio::CreditName) -> HashSet<String> {
    let mut titles = HashSet::from([catalog::key(title)]);
    let parts: Vec<_> = title
        .split(" - ")
        .flat_map(|part| part.split(['–', '—']))
        .collect();
    let names_orchestra = |part: &str| {
        audio::Name::new(part)
            .phrases()
            .any(|phrase| orchestra.similar_phrase(phrase))
    };
    let bases: Vec<_> = if parts.len() > 1 && parts.iter().copied().any(names_orchestra) {
        parts
            .into_iter()
            .filter(|part| !names_orchestra(part))
            .collect()
    } else {
        vec![title]
    };
    for base in bases {
        let base = base.split(['(', '[']).next().unwrap_or(base);
        let key = catalog::key(base);
        if key.chars().any(char::is_alphabetic) {
            titles.insert(key);
        }
    }
    titles
}

fn suggest_from_filename(
    stem: &str,
    path: &Path,
    titles: &HashMap<String, Vec<(&String, audio::CreditName)>>,
    edges: &HashMap<(usize, &str), Vec<&str>>,
    probable: &mut HashMap<String, BTreeSet<PathBuf>>,
) {
    let filename = audio::Name::new(stem);
    let phrases: Vec<_> = filename
        .phrase_ranges()
        .map(|range| (&filename.key[range.clone()], range))
        .collect();
    let mut matched = HashSet::new();
    for (phrase, title_range) in &phrases {
        let similar = title_edges(phrase)
            .filter(|_| phrase.chars().count() >= 6)
            .into_iter()
            .flatten()
            .enumerate()
            .filter_map(|(side, edge)| edges.get(&(side, edge)))
            .flatten()
            .copied()
            .filter(|title| catalog::one_edit_apart(phrase, title));
        for title in std::iter::once(*phrase).chain(similar) {
            let Some(credits) = titles.get(title) else {
                continue;
            };
            for (old, orchestra) in credits {
                if !matched.contains(old)
                    && phrases.iter().any(|(phrase, range)| {
                        (range.end <= title_range.start || range.start >= title_range.end)
                            && orchestra.similar_phrase(phrase)
                    })
                {
                    matched.insert(old);
                    probable
                        .entry((*old).clone())
                        .or_default()
                        .insert(path.to_owned());
                }
            }
        }
    }
}

pub(crate) fn search(roots: Vec<PathBuf>, issues: &[Issue]) -> Search {
    let mut report = Search::default();
    let mut names = HashMap::<_, Vec<_>>::new();
    let mut credits = HashMap::<_, Vec<_>>::new();
    let mut hashes = HashMap::<_, Vec<_>>::new();
    let mut titles = HashMap::<_, Vec<_>>::new();
    let mut sizes = HashSet::new();
    let mut directories = BTreeSet::new();
    for issue in issues.iter().filter(|issue| !issue.unavailable) {
        for (title, orchestra) in &issue.filename_credits {
            for title in filename_titles(title, &audio::CreditName::new(orchestra)) {
                titles
                    .entry(title)
                    .or_default()
                    .push((&issue.path, audio::CreditName::new(orchestra)));
            }
        }
        if let Some(parent) = Path::new(&issue.path)
            .parent()
            .filter(|path| path.is_absolute())
        {
            if let Ok(parent) = parent.canonicalize() {
                directories.insert((parent, false));
            }
        }
        if let Some(fingerprint) = issue.fingerprint {
            sizes.insert(fingerprint.size as u64);
            hashes.entry(fingerprint).or_default().push(&issue.path);
        } else {
            if let Some(name) = file_name(issue) {
                names
                    .entry(name.to_lowercase())
                    .or_default()
                    .push(&issue.path);
            }
            for credit in &issue.credits {
                credits.entry(credit.clone()).or_default().push(&issue.path);
            }
        }
    }
    if names.is_empty() && credits.is_empty() && hashes.is_empty() && titles.is_empty() {
        return report;
    }
    let mut title_index = HashMap::<_, Vec<_>>::new();
    for title in titles.keys().filter(|title| title.chars().count() >= 6) {
        if let Some(edges) = title_edges(title) {
            for (side, edge) in edges.into_iter().enumerate() {
                title_index
                    .entry((side, edge))
                    .or_default()
                    .push(title.as_str());
            }
        }
    }
    let mut roots_to_walk = Vec::new();
    for root in roots {
        match root.canonicalize() {
            Ok(path) if path.is_dir() => roots_to_walk.push(path),
            _ => report.unreadable_roots.push(root),
        }
    }
    roots_to_walk.sort_by_key(|path| path.components().count());
    let mut recursive_roots: Vec<PathBuf> = Vec::new();
    for root in roots_to_walk {
        if !recursive_roots
            .iter()
            .any(|parent| root.starts_with(parent))
        {
            recursive_roots.push(root);
        }
    }
    directories.retain(|(path, _)| !recursive_roots.iter().any(|root| path.starts_with(root)));
    directories.extend(recursive_roots.into_iter().map(|root| (root, true)));
    let mut seen = HashSet::new();
    for (directory, recursive) in directories {
        let depth = if recursive { usize::MAX } else { 1 };
        for entry in WalkDir::new(&directory).min_depth(1).max_depth(depth) {
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) => {
                    if error.path() == Some(directory.as_path()) {
                        report.unreadable_roots.push(directory.clone());
                    } else {
                        report.skipped += 1;
                    }
                    continue;
                }
            };
            if !(entry.file_type().is_file() || entry.file_type().is_symlink())
                || !audio::is_audio(entry.path())
            {
                continue;
            }
            let mut matching = HashSet::new();
            if let Some(paths) = entry
                .file_name()
                .to_str()
                .and_then(|name| names.get(&name.nfc().collect::<String>().to_lowercase()))
            {
                matching.extend(paths.iter().copied());
            }
            let Ok(path) = entry.path().canonicalize() else {
                report.skipped += 1;
                continue;
            };
            if path.to_str().is_none() || !audio::is_audio(&path) || !path.is_file() {
                report.skipped += 1;
                continue;
            }
            if !titles.is_empty() {
                if let Some(stem) = entry.path().file_stem().and_then(|stem| stem.to_str()) {
                    suggest_from_filename(stem, &path, &titles, &title_index, &mut report.probable);
                }
            }
            if seen.insert(path.clone()) {
                if fs::metadata(&path).is_ok_and(|metadata| sizes.contains(&metadata.len())) {
                    if let Some(paths) = fingerprint(&path).and_then(|hash| hashes.get(&hash)) {
                        matching.extend(paths.iter().copied());
                    }
                }
                if !credits.is_empty() {
                    let tags = audio::track_tags(&path);
                    if let Some(title) = tags.title {
                        let title = catalog::key(&title);
                        for artist in [tags.artist, tags.album_artist].into_iter().flatten() {
                            if let Some(paths) =
                                credits.get(&(title.clone(), catalog::key(&artist)))
                            {
                                matching.extend(paths.iter().copied());
                            }
                        }
                    }
                }
            }
            for old in matching {
                report
                    .candidates
                    .entry(old.clone())
                    .or_default()
                    .insert(path.clone());
            }
        }
    }
    report
}

impl Search {
    pub(crate) fn suggestions(&self, old: &str) -> Option<&BTreeSet<PathBuf>> {
        self.candidates.get(old).or_else(|| self.probable.get(old))
    }

    pub(crate) fn has_probable_match(&self, old: &str) -> bool {
        !self.candidates.contains_key(old) && self.probable.contains_key(old)
    }

    pub(crate) fn unique(&self) -> impl Iterator<Item = (&String, &PathBuf)> {
        let mut counts = HashMap::new();
        for path in self.candidates.values().flatten() {
            *counts.entry(path).or_insert(0) += 1;
        }
        self.candidates.iter().filter_map(move |(old, paths)| {
            paths
                .first()
                .filter(|path| paths.len() == 1 && counts.get(path) == Some(&1))
                .map(|path| (old, path))
        })
    }
}

pub(crate) fn automatic(
    database: &Path,
    roots: Vec<PathBuf>,
) -> rusqlite::Result<(Vec<Issue>, Search, Applied)> {
    let mut issues = check(database)?;
    let mut matches = search(roots, &issues);
    let fingerprints: HashMap<_, _> = issues
        .iter()
        .map(|issue| (&issue.path, issue.fingerprint))
        .collect();
    let replacements = matches
        .unique()
        .map(|(old, new)| (old.clone(), new.clone(), fingerprints[old]))
        .collect();
    let applied = apply_replacements(database, replacements)?;
    issues.retain(|issue| !applied.repaired.contains(&issue.path));
    matches
        .candidates
        .retain(|path, _| !applied.repaired.contains(path));
    matches
        .probable
        .retain(|path, _| !applied.repaired.contains(path));
    Ok((issues, matches, applied))
}

#[derive(Default)]
pub(crate) struct Applied {
    pub repaired: HashSet<String>,
    pub skipped: usize,
}

pub(crate) fn apply(
    database: &Path,
    replacements: Vec<(String, PathBuf)>,
) -> rusqlite::Result<Applied> {
    apply_replacements(
        database,
        replacements
            .into_iter()
            .map(|(old, new)| (old, new, None))
            .collect(),
    )
}

fn apply_replacements(
    database: &Path,
    replacements: Vec<(String, PathBuf, Option<Fingerprint>)>,
) -> rusqlite::Result<Applied> {
    // Check paths before taking the write lock; a disconnected drive can make stat slow.
    let mut report = Applied::default();
    let mut ready = Vec::new();
    for (old, new, expected) in replacements {
        if matches!(presence(Path::new(&old)), Presence::Missing) && audio::is_audio(&new) {
            if let (Some(new_path), Some(actual)) = (new.to_str(), fingerprint(&new)) {
                if expected.is_some_and(|expected| actual != expected)
                    || !matches!(presence(Path::new(&old)), Presence::Missing)
                {
                    report.skipped += 1;
                    continue;
                }
                ready.push((old, new_path.to_owned(), actual));
                continue;
            }
        }
        report.skipped += 1;
    }
    if ready.is_empty() {
        return Ok(report);
    }
    let mut db = catalog::connect(database)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    // Join against the approved paths so even a large repair scans each source table once per query.
    tx.execute_batch(
        "CREATE TEMP TABLE repairs (old_path TEXT PRIMARY KEY, new_path TEXT NOT NULL);",
    )?;
    {
        let mut insert = tx.prepare("INSERT INTO repairs VALUES (?1, ?2)")?;
        for (old, new, _) in &ready {
            insert.execute(params![old, new])?;
        }
    }
    report.repaired = tx
        .prepare(
            "SELECT r.old_path FROM tracks t JOIN repairs r ON r.old_path = t.file_path
         UNION
         SELECT r.old_path FROM playlist_tracks pt JOIN repairs r ON r.old_path = pt.broadcast_path
         JOIN playlists p ON p.id = pt.playlist_id WHERE p.name = 'broadcast' AND p.is_system = 1",
        )?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<_, _>>()?;
    report.skipped += ready.len() - report.repaired.len();
    tx.execute_batch(
        "UPDATE tracks SET file_path = r.new_path FROM repairs r WHERE file_path = r.old_path;
         UPDATE playlist_tracks SET broadcast_path = r.new_path FROM repairs r
         WHERE broadcast_path = r.old_path AND playlist_id IN (
             SELECT id FROM playlists WHERE name = 'broadcast' AND is_system = 1
         );",
    )?;
    for (old, new, fingerprint) in ready {
        if report.repaired.contains(&old) {
            tx.execute("DELETE FROM audio_fingerprints WHERE path = ?1", [&old])?;
            save_fingerprint(&tx, &new, Some(fingerprint))?;
        }
    }
    tx.commit()?;
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_database(database: &Path) -> Connection {
        let db = Connection::open(database).unwrap();
        db.execute_batch(
            "CREATE TABLE tracks (id INTEGER PRIMARY KEY, title TEXT, file_path TEXT,
                                  artist TEXT, primary_orchestra_id INTEGER);
             CREATE TABLE orchestras (id INTEGER PRIMARY KEY, name TEXT);
             CREATE TABLE playlists (id INTEGER PRIMARY KEY, name TEXT, is_system INTEGER);
             CREATE TABLE playlist_tracks (playlist_id INTEGER, track_id INTEGER, broadcast_path TEXT);
             INSERT INTO playlists VALUES (1, 'broadcast', 1), (2, 'Personal', 0);",
        ).unwrap();
        migrate(&db).unwrap();
        db
    }

    #[test]
    fn repairs_library_and_broadcast_paths_without_overwriting_restored_or_changed_paths() {
        let temp = tempfile::tempdir().unwrap();
        let database = temp.path().join("library.sqlite");
        let db = test_database(&database);
        let missing = temp
            .path()
            .join("old/tango.flac")
            .to_str()
            .unwrap()
            .to_owned();
        let restored = temp
            .path()
            .join("restored.flac")
            .to_str()
            .unwrap()
            .to_owned();
        let stale = temp.path().join("stale.flac").to_str().unwrap().to_owned();
        let unavailable = temp.path().to_str().unwrap().to_owned();
        db.execute(
            "INSERT INTO tracks (id, title, file_path) VALUES (1, 'First', ?1), (2, 'Second', ?2),
                     (3, 'Third', ?3), (4, 'Reference only', NULL), (5, 'Directory', ?4)",
            params![missing, restored, stale, unavailable],
        )
        .unwrap();
        db.execute(
            "INSERT INTO playlist_tracks VALUES (1, 1, ?1), (2, 1, NULL)",
            [&missing],
        )
        .unwrap();
        let issues = check(&database).unwrap();
        assert_eq!(issues.len(), 4);
        assert!(issues
            .iter()
            .any(|issue| issue.path == unavailable && issue.unavailable));
        let library = temp.path().join("music");
        fs::create_dir(&library).unwrap();
        let found = library.join("tango.flac");
        fs::write(&found, []).unwrap();
        fs::write(&restored, []).unwrap();
        db.execute("UPDATE tracks SET file_path = NULL WHERE id = 3", [])
            .unwrap();

        let search = search(vec![library.clone()], &issues);
        assert_eq!(
            search.candidates[&missing],
            BTreeSet::from([found.canonicalize().unwrap()])
        );
        let outcome = apply(
            &database,
            vec![
                (missing.clone(), found.clone()),
                (restored.clone(), found.clone()),
                (stale, found.clone()),
            ],
        )
        .unwrap();
        assert_eq!(outcome.repaired, HashSet::from([missing]));
        assert_eq!(outcome.skipped, 2);
        let paths = db
            .prepare("SELECT file_path FROM tracks WHERE id <= 3 ORDER BY id")
            .unwrap()
            .query_map([], |row| row.get::<_, Option<String>>(0))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(
            paths,
            [found.to_str().map(str::to_owned), Some(restored), None]
        );
        let queue = db
            .query_row(
                "SELECT track_id, broadcast_path FROM playlist_tracks WHERE playlist_id = 1",
                [],
                |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)),
            )
            .unwrap();
        assert_eq!(queue, (1, found.to_str().unwrap().to_owned()));
        assert_eq!(check(&database).unwrap().len(), 1);
    }

    #[test]
    fn repairs_renamed_files_in_bulk_and_leaves_duplicate_matches_for_manual_selection() {
        let temp = tempfile::tempdir().unwrap();
        let database = temp.path().join("library.sqlite");
        let db = test_database(&database);
        let library = temp.path().join("music");
        fs::create_dir(&library).unwrap();
        let moved_to = library.join("new folder");
        fs::create_dir(&moved_to).unwrap();

        let paths = [
            (library.join("first.flac"), library.join("renamed.flac")),
            (library.join("second.flac"), moved_to.join("new name.flac")),
            (library.join("third.flac"), moved_to.join("third.flac")),
            (
                library.join("ambiguous.flac"),
                library.join("copy one.flac"),
            ),
        ];
        for (index, (old, _)) in paths.iter().enumerate() {
            fs::write(old, [index as u8; 12]).unwrap();
            db.execute(
                "INSERT INTO tracks (id, title, file_path) VALUES (?1, 'Tango', ?2)",
                params![index as i64 + 1, old.to_str()],
            )
            .unwrap();
        }
        db.execute(
            "INSERT INTO playlist_tracks VALUES (1, 1, ?1)",
            [paths[0].0.to_str()],
        )
        .unwrap();
        assert!(check(&database).unwrap().is_empty());
        backfill(&database).unwrap();
        // Simulate an existing record for which no fingerprint could be saved.
        db.execute(
            "DELETE FROM audio_fingerprints WHERE path = ?1",
            [paths[2].0.to_str()],
        )
        .unwrap();
        for (old, new) in &paths {
            fs::rename(old, new).unwrap();
        }
        fs::copy(&paths[3].1, library.join("copy two.flac")).unwrap();
        assert_eq!(check(&database).unwrap().len(), 4);

        let (remaining, matches, applied) = automatic(&database, vec![library.clone()]).unwrap();
        assert_eq!(applied.repaired.len(), 3);
        let old = paths[3].0.to_str().unwrap();
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].path, old);
        assert_eq!(matches.candidates[old].len(), 2);
        for (index, (_, new)) in paths.iter().take(3).enumerate() {
            let saved: String = db
                .query_row(
                    "SELECT file_path FROM tracks WHERE id = ?1",
                    [index as i64 + 1],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(Path::new(&saved), new.canonicalize().unwrap());
        }
        let queued: String = db
            .query_row("SELECT broadcast_path FROM playlist_tracks", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(Path::new(&queued), paths[0].1.canonicalize().unwrap());
        let manual = apply(&database, vec![(old.to_owned(), paths[3].1.clone())]).unwrap();
        assert_eq!(manual.repaired.len(), 1);
        assert!(check(&database).unwrap().is_empty());
    }

    #[test]
    fn suggests_similar_filenames_only_when_both_orchestra_and_title_match() {
        let temp = tempfile::tempdir().unwrap();
        let database = temp.path().join("library.sqlite");
        let db = test_database(&database);
        let old = temp.path().join("recording.flac");
        db.execute("INSERT INTO orchestras VALUES (1, 'Julio De Caro')", [])
            .unwrap();
        db.execute(
            "INSERT INTO tracks (title, file_path, primary_orchestra_id)
             VALUES ('Julio De Caro - Quejas de bandoneón (1928)', ?1, 1)",
            [old.to_str()],
        )
        .unwrap();
        fs::write(&old, b"recording with fingerprint").unwrap();
        backfill(&database).unwrap();
        fs::remove_file(&old).unwrap();
        let typo = temp.path().join("Juilo De Caro - Quejas de badnoneon.flac");
        let surname = temp
            .path()
            .join("Quejas de bandoneon — DE CARO (remaster).flac");
        for path in [
            typo.clone(),
            surname.clone(),
            temp.path()
                .join("Francisco Canaro - Quejas de bandoneon.flac"),
            temp.path().join("Julio De Caro - La cumparsita.flac"),
        ] {
            fs::write(path, b"another version").unwrap();
        }

        let (remaining, matches, applied) = automatic(&database, Vec::new()).unwrap();
        let old = old.to_str().unwrap();
        assert_eq!(remaining.len(), 1);
        assert!(applied.repaired.is_empty());
        assert!(matches.has_probable_match(old));
        assert_eq!(
            matches.suggestions(old).unwrap(),
            &BTreeSet::from([
                typo.canonicalize().unwrap(),
                surname.canonicalize().unwrap()
            ])
        );

        let verified = temp.path().join("verified.flac");
        fs::write(&verified, b"recording with fingerprint").unwrap();
        let (remaining, _, applied) = automatic(&database, Vec::new()).unwrap();
        assert!(remaining.is_empty());
        assert!(applied.repaired.contains(old));
    }
}
