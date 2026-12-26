use crate::{
    audio, catalog, library,
    library_repair::{self, Fingerprint},
};
use rusqlite::{params, Connection, TransactionBehavior};
use std::{
    collections::{HashMap, HashSet},
    error::Error,
    fs::{self, File},
    io::{self, Write},
    path::{Path, PathBuf},
};
use tempfile::{NamedTempFile, TempDir, TempPath};
use unicode_normalization::UnicodeNormalization;

mod tags;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

#[derive(PartialEq)]
pub(crate) struct Plan {
    pub root: PathBuf,
    pub files: Vec<Move>,
    pub skipped: Vec<(PathBuf, Skip)>,
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Skip {
    Unavailable,
    Outside,
    Incomplete,
    Shared,
    Unsupported,
}

#[derive(PartialEq)]
pub(crate) struct Move {
    pub source: PathBuf,
    pub target: PathBuf,
    pub duplicate_of: Option<i64>,
    pub versioned: bool,
    track: Track,
    fingerprint: Fingerprint,
}

#[derive(PartialEq)]
struct Track {
    id: i64,
    path: String,
    title: String,
    artist: String,
    genre: String,
    singers: String,
    instrumental: bool,
    date: Option<String>,
    bpm: Option<f64>,
    rating: Option<u8>,
    comment: Option<String>,
    cortina: bool,
    user: bool,
}

pub(crate) fn preview(database: &Path, root: &Path) -> Result<Plan> {
    plan(&catalog::connect(database)?, root)
}

fn plan(db: &Connection, root: &Path) -> Result<Plan> {
    let root = root.canonicalize()?;
    if !root.is_dir() {
        return Err(format!("Not a directory: {}", root.display()).into());
    }
    let voice = if catalog::has_track_column(db, "instrumental_override")? {
        "t.instrumental_override"
    } else {
        "NULL"
    };
    let mut statement = db.prepare(&format!(
        "SELECT t.id, t.file_path, coalesce(t.title, ''),
                CASE WHEN t.is_cortina THEN coalesce(nullif(trim(t.artist), ''), o.name)
                     ELSE o.name END,
                CASE WHEN t.is_cortina THEN coalesce(nullif(trim(t.genre), ''), m.name)
                     ELSE m.name END,
                 coalesce((SELECT group_concat(name, char(0)) FROM
                    (SELECT s.name FROM track_singers ts JOIN singers s ON s.id = ts.singer_id
                     WHERE ts.track_id = t.id ORDER BY s.name COLLATE NOCASE, s.id)), ''),
                 t.date, t.bpm, t.rating, t.comments, t.is_cortina, t.is_user_track,
                 {voice}
         FROM all_tracks t JOIN orchestras o ON o.id = t.primary_orchestra_id
         JOIN musical_types m ON m.id = t.musical_type_id
         WHERE trim(t.file_path) != ''
         ORDER BY t.added_at, t.id",
    ))?;
    let tracks = statement
        .query_map([], |row| {
            let names: String = row.get(5)?;
            let mut singers = names
                .split('\0')
                .filter(|name| !name.trim().is_empty() && !catalog::instrumental_label(name))
                .collect::<Vec<_>>()
                .join(" & ");
            let instrumental = row
                .get::<_, Option<bool>>(12)?
                .unwrap_or(singers.is_empty());
            if instrumental {
                singers.clear();
            }
            Ok(Track {
                id: row.get(0)?,
                path: row.get(1)?,
                title: row.get(2)?,
                artist: row.get(3)?,
                genre: row.get(4)?,
                singers,
                instrumental,
                date: row.get(6)?,
                bpm: row.get(7)?,
                rating: row.get(8)?,
                comment: row.get(9)?,
                cortina: row.get(10)?,
                user: row.get(11)?,
            })
        })?
        .map(|track| {
            let track = track?;
            let actual = Path::new(&track.path).canonicalize().ok();
            Ok((track, actual))
        })
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut counts = HashMap::new();
    for path in tracks.iter().filter_map(|(_, path)| path.as_ref()) {
        *counts.entry(path.clone()).or_insert(0_u32) += 1;
    }
    let mut plan = Plan {
        root,
        files: Vec::new(),
        skipped: Vec::new(),
    };
    let mut groups = HashMap::<_, Vec<usize>>::new();
    let mut reserved = HashSet::new();
    let dedicated = crate::library::roots::cortinas(db)?;
    for (track, actual) in tracks.into_iter().filter(|(track, _)| track.user) {
        let saved = PathBuf::from(&track.path);
        if dedicated.as_ref().is_some_and(|p| track.cortina || saved.starts_with(p)) {
            continue;
        }
        let (source, fingerprint) = match candidate(&plan.root, &saved, actual, &track, &counts) {
            Ok(candidate) => candidate,
            Err(reason) => {
                plan.skipped.push((saved, reason));
                continue;
            }
        };
        let (directory, stem) = destination(&plan.root, &track);
        // Never follow a symlink underneath the library, including one in a target directory.
        if !safe_directory(&plan.root, &directory) {
            plan.skipped.push((saved, Skip::Outside));
            continue;
        }
        let extension = source
            .extension()
            .and_then(|ext| ext.to_str())
            .unwrap()
            .to_ascii_lowercase();
        let base = directory.join(format!("{stem}.{extension}"));
        let group = groups.entry(path_key(&directory.join(&stem))).or_default();
        if let Some(first) = group.iter().map(|&index| &plan.files[index]).find(|other| {
            other.fingerprint.size == fingerprint.size
                && other
                    .source
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .is_some_and(|ext| ext.eq_ignore_ascii_case(&extension))
                && same_recording(&other.track, &track)
        }) {
            plan.files.push(Move {
                source,
                fingerprint,
                track,
                target: first.target.clone(),
                duplicate_of: Some(first.track.id),
                versioned: false,
            });
            continue;
        }
        let mut version = if group.is_empty() { 1 } else { 2 };
        let target = loop {
            let target = if version == 1 {
                base.clone()
            } else {
                let year = track
                    .date
                    .as_deref()
                    .and_then(|date| date.get(..4))
                    .map_or_else(String::new, |year| format!(" ({year})"));
                directory.join(format!("{stem}{year} v{version}.{extension}"))
            };
            let key = path_key(&target);
            let available = match target.symlink_metadata() {
                Ok(entry) => {
                    entry.is_file() && target.canonicalize().ok().as_ref() == Some(&source)
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => true,
                Err(error) => return Err(format!("{}: {error}", target.display()).into()),
            };
            if available && reserved.insert(key) {
                break target;
            }
            version += 1;
        };
        group.push(plan.files.len());
        plan.files.push(Move {
            source,
            fingerprint,
            track,
            target,
            duplicate_of: None,
            versioned: version > 1,
        });
    }
    Ok(plan)
}

fn same_recording(left: &Track, right: &Track) -> bool {
    left.cortina == right.cortina
        && [&left.artist, &left.title, &left.genre, &left.singers]
            .into_iter()
            .zip([&right.artist, &right.title, &right.genre, &right.singers])
            .all(|(left, right)| left.to_lowercase().nfc().eq(right.to_lowercase().nfc()))
        && left
            .date
            .as_ref()
            .zip(right.date.as_ref())
            .is_none_or(|(left, right)| left.starts_with(right) || right.starts_with(left))
}

fn candidate(
    root: &Path,
    saved: &Path,
    actual: Option<PathBuf>,
    track: &Track,
    counts: &HashMap<PathBuf, u32>,
) -> std::result::Result<(PathBuf, Fingerprint), Skip> {
    let source = actual.ok_or(Skip::Unavailable)?;
    if !source.starts_with(root)
        || !saved.is_absolute()
        || !safe_directory(root, source.parent().ok_or(Skip::Outside)?)
        || !saved.symlink_metadata().is_ok_and(|entry| entry.is_file())
    {
        return Err(Skip::Outside);
    }
    if counts[&source] > 1 {
        return Err(Skip::Shared);
    }
    if track.title.trim().is_empty()
        || track.artist.trim().is_empty()
        || track
            .artist
            .trim()
            .eq_ignore_ascii_case(library::UNKNOWN_ORCHESTRA)
    {
        return Err(Skip::Incomplete);
    }
    if !audio::is_audio(&source) || !tags::supported(&source) {
        return Err(Skip::Unsupported);
    }
    let fingerprint = library_repair::fingerprint(&source).ok_or(Skip::Unavailable)?;
    Ok((source, fingerprint))
}

fn safe_directory(root: &Path, directory: &Path) -> bool {
    directory.starts_with(root)
        && directory
            .ancestors()
            .take_while(|path| *path != root)
            .all(|path| match path.symlink_metadata() {
                Ok(entry) => entry.is_dir(),
                Err(error) => error.kind() == io::ErrorKind::NotFound,
            })
}

fn destination(root: &Path, track: &Track) -> (PathBuf, String) {
    let artist = component(&track.artist, 68);
    let title = component(&track.title, 80);
    if track.cortina {
        return (root.join("Cortinas"), format!("{artist} - {title}"));
    }
    let singers = if track.instrumental {
        "Instrumental".into()
    } else if track.singers.is_empty() {
        "Unknown singer".into()
    } else {
        component(&track.singers, 68)
    };
    (
        root.join(&artist)
            .join(component(&track.genre, 100))
            .join(&singers),
        format!("{artist} - {title} - {singers}"),
    )
}

fn component(value: &str, max_bytes: usize) -> String {
    let mut name = String::new();
    for ch in value.trim().nfc() {
        if name.len() + ch.len_utf8() > max_bytes {
            break;
        }
        name.push(if ch.is_control() || "/\\:*?\"<>|".contains(ch) {
            '_'
        } else {
            ch
        });
    }
    let name = name.trim_end_matches([' ', '.']);
    let device = name
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    if name.is_empty()
        || matches!(device.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (device.len() == 4
            && (device.starts_with("COM") || device.starts_with("LPT"))
            && device.as_bytes()[3].is_ascii_digit())
    {
        return format!("_{name}");
    }
    name.into()
}

fn path_key(path: &Path) -> String {
    path.to_string_lossy().to_lowercase().nfc().collect()
}

pub(crate) struct Report {
    pub unchanged: Vec<PathBuf>,
    pub renamed: usize,
    pub tagged: usize,
    pub merged: usize,
    pub trashed: usize,
    pub recovery: Option<PathBuf>,
}

pub(crate) fn run(
    database: &Path,
    approved: &Plan,
    backup: Option<&Path>,
    save_backup: impl FnOnce(&Path) -> Result<()>,
    mut progress: impl FnMut(usize),
) -> Result<Report> {
    let mut db = catalog::connect(database)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if plan(&tx, &approved.root)? != *approved {
        return Err("The library changed after the preview. Analyze it again.".into());
    }
    let mut archive = if let Some(path) = backup {
        let parent = path
            .parent()
            .ok_or("Missing backup folder")?
            .canonicalize()?;
        let path = parent.join(path.file_name().ok_or("Missing backup filename")?);
        if path.starts_with(&approved.root) || path.symlink_metadata().is_ok() {
            return Err("Choose a new ZIP file outside the library".into());
        }
        save_backup(&path)?;
        let mut archive = zip::ZipArchive::new(File::open(path)?)?;
        io::copy(
            &mut archive.by_name("tandas-libre.sqlite")?,
            &mut io::sink(),
        )?;
        Some(archive)
    } else {
        None
    };
    let staging = tempfile::Builder::new()
        .prefix(".tandas-rangement-")
        .tempdir_in(&approved.root)?;
    let mut manifest = File::create(staging.path().join("paths.txt"))?;
    if let Some(backup) = backup {
        writeln!(manifest, "ZIP\t{backup:?}")?;
    }
    let mut outputs = Vec::new();
    let mut failed = HashSet::new();
    let mut merged_ratings = HashMap::new();
    for item in &approved.files {
        let rating = merged_ratings
            .entry(item.duplicate_of.unwrap_or(item.track.id))
            .or_insert(None);
        *rating = (*rating).max(item.track.rating);
    }
    for (index, item) in approved.files.iter().enumerate() {
        if let Some(archive) = &mut archive {
            let relative = item.source.strip_prefix(&approved.root)?;
            let entry = format!(
                "library/{}",
                relative
                    .to_str()
                    .ok_or("Non-UTF-8 path")?
                    .replace(std::path::MAIN_SEPARATOR, "/")
            );
            let mut digest = blake3::Hasher::new();
            let size = io::copy(&mut archive.by_name(&entry)?, &mut digest)?;
            if size != item.fingerprint.size as u64
                || digest.finalize().as_bytes() != &item.fingerprint.hash
            {
                return Err(format!("Backup does not match {}", item.source.display()).into());
            }
        }
        if item.duplicate_of.is_none() {
            let staged = tempfile::Builder::new()
                .suffix(&format!(
                    ".{}",
                    item.source.extension().unwrap().to_string_lossy()
                ))
                .tempfile_in(staging.path())?;
            fs::copy(&item.source, staged.path())?;
            if library_repair::fingerprint(staged.path()) != Some(item.fingerprint) {
                return Err(format!("File changed: {}", item.source.display()).into());
            }
            match tags::write(staged.path(), &item.track, merged_ratings[&item.track.id]) {
                Ok(()) => {
                    staged.as_file().sync_all()?;
                    // Keep the cleanup guard, but release the descriptor before the next track.
                    outputs.push((item, staged.into_temp_path()));
                }
                Err(error) => {
                    let mut cause = error.as_ref();
                    while let Some(source) = cause.source() {
                        cause = source;
                    }
                    if let Some(io) = cause.downcast_ref::<io::Error>() {
                        if !matches!(
                            io.kind(),
                            io::ErrorKind::InvalidData
                                | io::ErrorKind::UnexpectedEof
                                | io::ErrorKind::PermissionDenied
                        ) {
                            return Err(format!("{}: {cause}", item.source.display()).into());
                        }
                    }
                    failed.insert(item.track.id);
                }
            }
        }
        progress(index + 1);
    }
    // A duplicate must never be merged into a track whose staged copy was discarded.
    let mut unchanged = Vec::new();
    let mut ready = Vec::new();
    for item in &approved.files {
        if failed.contains(&item.duplicate_of.unwrap_or(item.track.id)) {
            unchanged.push(PathBuf::from(&item.track.path));
        } else {
            writeln!(
                manifest,
                "{}\t{:?}\t{:?}",
                ready.len(),
                item.source,
                item.target
            )?;
            ready.push(item);
        }
    }
    manifest.sync_all()?;
    drop(manifest);
    // Keep originals on disk even if the process quits between filesystem changes and the commit.
    let mut changes = Changes::new(staging);
    let result: Result<()> = (|| {
        for (index, &item) in ready.iter().enumerate() {
            if !item
                .source
                .symlink_metadata()
                .is_ok_and(|entry| entry.is_file())
                || !safe_directory(
                    &approved.root,
                    item.source.parent().ok_or("Missing source parent")?,
                )
                || library_repair::fingerprint(&item.source) != Some(item.fingerprint)
            {
                return Err(format!("File changed: {}", item.source.display()).into());
            }
            changes.stash(item, index)?;
        }
        for (item, staged) in outputs {
            let parent = item.target.parent().ok_or("Missing target parent")?;
            if !safe_directory(&approved.root, parent) {
                return Err(format!("Invalid target folder: {}", parent.display()).into());
            }
            changes.publish(staged, &item.target)?;
        }
        update_database(&tx, &ready)?;
        tx.commit()?;
        Ok(())
    })();
    if let Err(error) = result {
        return match changes.rollback() {
            Ok(()) => Err(error),
            Err(recovery) => Err(format!("{error}\n{recovery}").into()),
        };
    }
    Ok(changes.finish(&approved.root, unchanged))
}

struct Changes<'a> {
    staging: PathBuf,
    originals: Vec<(&'a Move, PathBuf)>,
    published: Vec<PathBuf>,
    directories: Vec<PathBuf>,
}

impl<'a> Changes<'a> {
    fn new(staging: TempDir) -> Self {
        Self {
            staging: staging.keep(),
            originals: Vec::new(),
            published: Vec::new(),
            directories: Vec::new(),
        }
    }

    fn stash(&mut self, item: &'a Move, index: usize) -> io::Result<()> {
        let saved = self.staging.join(index.to_string());
        fs::rename(&item.source, &saved)?;
        self.originals.push((item, saved));
        Ok(())
    }

    fn publish(&mut self, staged: TempPath, target: &Path) -> Result<()> {
        let missing: Vec<_> = target
            .ancestors()
            .skip(1)
            .take_while(|path| !path.exists())
            .collect();
        for folder in missing.into_iter().rev() {
            fs::create_dir(folder)?;
            self.directories.push(folder.into());
        }
        staged.persist_noclobber(target)?;
        self.published.push(target.into());
        Ok(())
    }

    fn rollback(self) -> Result<()> {
        let mut errors = Vec::new();
        for path in self.published.iter().rev() {
            if let Err(error) = fs::remove_file(path) {
                errors.push(format!("{}: {error}", path.display()));
            }
        }
        for (item, saved) in &self.originals {
            if let Err(error) = restore(saved, &item.source) {
                errors.push(format!("{}: {error}", item.source.display()));
            }
        }
        for path in self.directories.iter().rev() {
            let _ = fs::remove_dir(path);
        }
        if errors.is_empty() {
            fs::remove_dir_all(&self.staging)?;
            Ok(())
        } else {
            Err(format!("{}\n{}", self.staging.display(), errors.join("\n")).into())
        }
    }

    fn finish(self, root: &Path, unchanged: Vec<PathBuf>) -> Report {
        let tagged = self.published.len();
        let merged = self.originals.len() - tagged;
        let renamed = self
            .originals
            .iter()
            .filter(|(item, _)| item.duplicate_of.is_none() && item.source != item.target)
            .count();
        let mut trashed = 0;
        let mut recovery = None;
        let mut old_dirs = HashSet::new();
        for (item, saved) in self.originals {
            old_dirs.extend(
                item.source
                    .ancestors()
                    .skip(1)
                    .take_while(|path| *path != root)
                    .map(Path::to_owned),
            );
            let removed = if item.duplicate_of.is_some() {
                let label = item.source.file_name().map(|name| {
                    self.staging
                        .join("duplicates")
                        .join(saved.file_name().unwrap())
                        .join(name)
                });
                if label.as_ref().is_some_and(|label| {
                    fs::create_dir_all(label.parent().unwrap()).is_ok()
                        && fs::rename(&saved, label).is_ok()
                        && trash::delete(label).is_ok()
                }) {
                    trashed += 1;
                    true
                } else {
                    if let Some(label) = label.filter(|label| label.exists()) {
                        let _ = fs::rename(label, &saved);
                    }
                    false
                }
            } else {
                fs::remove_file(saved).is_ok()
            };
            if !removed {
                recovery = Some(self.staging.clone());
            }
        }
        if recovery.is_none() && fs::remove_dir_all(&self.staging).is_err() {
            recovery = Some(self.staging);
        }
        let mut old_dirs: Vec<_> = old_dirs.into_iter().collect();
        old_dirs.sort_by_key(|path| std::cmp::Reverse(path.components().count()));
        for folder in old_dirs {
            let _ = fs::remove_dir(folder);
        }
        Report {
            unchanged,
            renamed,
            tagged,
            merged,
            trashed,
            recovery,
        }
    }
}

fn restore(saved: &Path, source: &Path) -> Result<()> {
    match fs::hard_link(saved, source) {
        Ok(()) => return Ok(()),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => return Err(error.into()),
        Err(_) => {}
    }
    // Not all supported library volumes have hard links (for example, exFAT).
    let restored = NamedTempFile::new_in(source.parent().ok_or("Missing source parent")?)?;
    fs::copy(saved, restored.path())?;
    restored.as_file().sync_all()?;
    restored.persist_noclobber(source)?;
    Ok(())
}

fn update_database(db: &Connection, files: &[&Move]) -> Result<()> {
    db.execute_batch(
        "CREATE TEMP TABLE organized_paths (old TEXT PRIMARY KEY, new TEXT NOT NULL)",
    )?;
    for item in files {
        let target = item.target.to_str().ok_or("Non-UTF-8 target")?;
        db.execute(
            "INSERT INTO organized_paths VALUES (?1, ?2)",
            params![item.track.path, target],
        )?;
        db.execute(
            "DELETE FROM audio_fingerprints WHERE path = ?1",
            [&item.track.path],
        )?;
        if let Some(keeper) = item.duplicate_of {
            let duplicate = item.track.id;
            if db.table_exists(None,"audio_versions")? {
                db.execute("UPDATE audio_versions SET track_id=?1 WHERE track_id=?2",[keeper,duplicate])?;
                db.execute("UPDATE version_state SET compared=0 WHERE track_id=? AND EXISTS(SELECT 1 FROM audio_versions WHERE track_id=version_state.track_id)",[keeper])?;
            }
            db.execute(
                "UPDATE playlist_tracks SET track_id = ?1 WHERE track_id = ?2",
                [keeper, duplicate],
            )?;
            db.execute(
                "UPDATE tanda_tracks SET track_id = ?1 WHERE track_id = ?2",
                [keeper, duplicate],
            )?;
            db.execute(
                "INSERT OR IGNORE INTO track_tags SELECT ?1, tag_id FROM track_tags WHERE track_id = ?2",
                [keeper, duplicate],
            )?;
            db.execute(
                "UPDATE tracks SET
                    rating = coalesce(max(tracks.rating, other.rating), tracks.rating, other.rating),
                    play_count = tracks.play_count + other.play_count,
                    last_played_at = coalesce(max(tracks.last_played_at, other.last_played_at),
                                             tracks.last_played_at, other.last_played_at)
                 FROM tracks other WHERE tracks.id = ?1 AND other.id = ?2",
                [keeper, duplicate],
            )?;
            db.execute("DELETE FROM tracks WHERE id = ?1", [duplicate])?;
        }
    }
    db.execute_batch(
        "UPDATE tracks SET file_path = p.new FROM organized_paths p WHERE file_path = p.old;
         UPDATE playlist_tracks SET broadcast_path = p.new FROM organized_paths p WHERE broadcast_path = p.old;",
    )?;
    for item in files.iter().filter(|item| item.duplicate_of.is_none()) {
        let fingerprint = library_repair::fingerprint(&item.target)
            .ok_or_else(|| format!("Cannot read {}", item.target.display()))?;
        library_repair::save_fingerprint(
            db,
            item.target.to_str().ok_or("Non-UTF-8 target")?,
            Some(fingerprint),
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merge_keeps_references_and_aggregates_track_metadata() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("kept.wav");
        fs::write(&target, b"audio fixture").unwrap();
        let fingerprint = library_repair::fingerprint(&target).unwrap();
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(
            "PRAGMA foreign_keys = ON;
             CREATE TABLE tracks(id INTEGER PRIMARY KEY, file_path TEXT, rating INTEGER,
                 play_count INTEGER, last_played_at TEXT);
             CREATE TABLE playlist_tracks(track_id INTEGER REFERENCES tracks, broadcast_path TEXT);
             CREATE TABLE tanda_tracks(track_id INTEGER REFERENCES tracks);
             CREATE TABLE track_tags(track_id INTEGER REFERENCES tracks ON DELETE CASCADE,
                 tag_id INTEGER, PRIMARY KEY(track_id, tag_id));
             INSERT INTO tracks VALUES (1, 'first.wav', 2, 7, '2024-01-01'),
                                       (2, 'second.wav', 5, 3, '2025-01-01');
             INSERT INTO playlist_tracks VALUES (2, 'second.wav');
             INSERT INTO tanda_tracks VALUES (2);
             INSERT INTO track_tags VALUES (1, 1), (2, 1), (2, 2);",
        )
        .unwrap();
        library_repair::migrate(&db).unwrap();
        let files =
            [(1, "first.wav", None), (2, "second.wav", Some(1))].map(|(id, path, duplicate_of)| {
                Move {
                    source: PathBuf::from(path),
                    target: target.clone(),
                    duplicate_of,
                    versioned: false,
                    fingerprint,
                    track: Track {
                        id,
                        path: path.into(),
                        title: "Title".into(),
                        artist: "Artist".into(),
                        genre: "Tango".into(),
                        singers: String::new(),
                        instrumental: true,
                        date: None,
                        bpm: None,
                        rating: None,
                        comment: None,
                        cortina: false,
                        user: true,
                    },
                }
            });
        let tx = db.unchecked_transaction().unwrap();
        update_database(&tx, &files.each_ref()).unwrap();
        tx.commit().unwrap();
        let state = db.query_row(
            "SELECT t.file_path, t.rating, t.play_count, t.last_played_at, p.broadcast_path,
                    (SELECT count(*) FROM track_tags WHERE track_id = t.id), (SELECT count(*) FROM tracks)
             FROM tracks t JOIN playlist_tracks p ON p.track_id = t.id JOIN tanda_tracks d ON d.track_id = t.id
             WHERE t.id = 1", [], |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?, row.get::<_, i64>(2)?,
                row.get::<_, String>(3)?, row.get::<_, String>(4)?, row.get::<_, i64>(5)?, row.get::<_, i64>(6)?)),
        ).unwrap();
        let target = target.to_str().unwrap().to_owned();
        assert_eq!(
            state,
            (target.clone(), 5, 10, "2025-01-01".into(), target, 2, 1)
        );
    }
}
