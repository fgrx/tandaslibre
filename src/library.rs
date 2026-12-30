use crate::{
    audio::{self, CreditName, Name, Tempo, TempoStyle, TrackTags},
    catalog::{self, Catalog, Settings},
    diagnostics::{self, ScanFile},
    i18n::Language,
    library_repair::{self, Fingerprint},
    reference_data,
};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use std::{
    collections::{HashMap, HashSet},
    error::Error,
    path::Path,
    sync::{
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    thread,
};
use walkdir::WalkDir;

mod recording_date;
pub(crate) mod roots;

pub(crate) const UNKNOWN_ORCHESTRA: &str = "Unknown";
pub(crate) const OTHER_TYPE: &str = "Other";
pub(crate) const TANGO_TYPE: &str = "Tango";

pub(crate) fn mark_imported_cortina(db: &Connection, id: i64) -> rusqlite::Result<()> {
    let other = named_id(db, "musical_types", OTHER_TYPE)?;
    db.prepare_cached(
        "UPDATE tracks SET is_local = 1, is_cortina = 1, musical_type_id = ?2
         WHERE id = ?1
           AND (is_local = 0 OR is_cortina = 0 OR musical_type_id IS NOT ?2)",
    )?
    .execute(params![id, other])?;
    Ok(())
}

#[derive(Default)]
pub struct ScanReport {
    pub versions: usize,
    pub review: usize,
    pub added_video: bool,
    pub missing: usize,
    pub added: usize,
    pub existing: usize,
    pub duplicates: usize,
    pub marked_local: usize,
    pub skipped: usize,
}

// Only files linked to a track count. The fingerprint cache can also contain
// deleted tracks and unrelated files discovered during earlier operations.
fn linked_fingerprints(db: &Connection) -> rusqlite::Result<HashMap<String, Option<Fingerprint>>> {
    let restored = if catalog::has_track_column(db, "restored_file_path")? {
        "UNION SELECT restored_file_path FROM tracks UNION SELECT file_path FROM audio_versions UNION SELECT restored_file_path FROM audio_versions"
    } else {
        ""
    };
    let mut statement = db.prepare(&format!(
        "WITH paths(path) AS (SELECT file_path FROM tracks {restored})
         SELECT p.path, f.size, f.hash FROM paths p
         LEFT JOIN audio_fingerprints f ON f.path = p.path WHERE trim(p.path) != ''"
    ))?;
    let rows = statement.query_map([], |row| {
        let key = match row.get::<_, Option<i64>>(1)? {
            Some(size) => Some(Fingerprint { size, hash: row.get(2)? }),
            None => None,
        };
        Ok((row.get(0)?, key))
    })?;
    rows.collect()
}

#[cfg(test)]
pub fn scan(
    database: &Path,
    directory: &Path,
    lang: Language,
) -> Result<ScanReport, Box<dyn Error>> {
    scan_with_progress(database, directory, lang, |_, _| {})
}

pub(crate) fn scan_with_progress(
    database: &Path,
    directory: &Path,
    lang: Language,
    progress: impl FnMut(usize, usize),
) -> Result<ScanReport, Box<dyn Error>> {
    scan_with_tags(database, directory, lang, progress, audio::track_tags)
}

fn scan_with_tags(
    database: &Path,
    directory: &Path,
    lang: Language,
    mut progress: impl FnMut(usize, usize),
    read_tags: impl Fn(&Path) -> TrackTags + std::panic::RefUnwindSafe,
) -> Result<ScanReport, Box<dyn Error>> {
    let directory = directory.canonicalize()?;
    let db = catalog::connect(database)?;
    let root = roots::cortinas(&db)?;
    let dedicated = root.as_ref() == Some(&directory);
    let mut audio_index = if dedicated {
        roots::AudioIndex::load(&db, &directory)?
    } else {
        roots::AudioIndex::default()
    };
    let cache = roots::cache(&db)?;
    drop(db);
    if !directory.is_dir() {
        return Err(lang
            .tr(
                "The music library location is not a folder.",
                "L’emplacement de la bibliothèque n’est pas un dossier.",
                "La ubicación de la biblioteca musical no es una carpeta.",
            )
            .into());
    }

    let mut report = ScanReport::default();
    let mut candidates = Vec::new();
    for entry in WalkDir::new(&directory).min_depth(1).sort_by_file_name().into_iter()
        .filter_entry(|e| dedicated || Some(e.path()) != root.as_deref()) {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) if error.depth() == 0 => return Err(error.into()),
            Err(_) => {
                report.skipped += 1;
                continue;
            }
        };
        if !entry.file_type().is_file() || !audio::is_audio(entry.path()) {
            continue;
        }
        candidates.push(entry.into_path());
    }

    let total = candidates.len();
    let mut files = Vec::new();
    let mut unchanged = Vec::new();
    let mut stamps = HashMap::new();
    for (done, candidate) in candidates.into_iter().enumerate() {
        // Count every previous attempt, including skipped or unreadable files.
        progress(done, total);
        let index = done + 1;
        let path = candidate.as_path();
        let Some(filename) = path.to_str() else {
            report.skipped += 1;
            continue;
        };
        if let Some(stamp) = roots::stamp(path) {
            if cache.get(filename) == Some(&stamp) {
                unchanged.push(filename.to_owned());
                continue;
            }
            stamps.insert(filename.to_owned(), stamp);
        }
        let new_audio = if dedicated && !audio_index.paths.contains(path) {
            let key = audio_index.digest(path);
            if key.is_some_and(|k| audio_index.ids.contains_key(&k)) {
                report.duplicates += 1;
                continue;
            }
            key
        } else { None };
        let Some(key) = library_repair::fingerprint(path).filter(|key| key.size > 0) else {
            report.skipped += 1;
            continue;
        };
        let extension = path.extension().and_then(|s| s.to_str()).unwrap_or_default();
        let file = ScanFile {
            index,
            format: audio::AUDIO_EXTENSIONS
                .iter()
                .copied()
                .find(|ext| ext.eq_ignore_ascii_case(extension))
                .unwrap_or("unknown"),
            bytes: key.size,
        };
        let Ok(tags) = file.try_stage(path, "tags", || read_tags(path)) else {
            report.skipped += 1;
            continue;
        };
        if let Some(k) = new_audio { audio_index.ids.insert(k, 0); }
        files.push((filename.to_owned(), tags, key, file));
    }
    progress(total, total);

    diagnostics::info(
        "library",
        format_args!(
            "Audio analysis complete: candidates={total}, ready={}, skipped={}",
            files.len(), report.skipped
        ),
    );
    let mut db = catalog::connect(database)?;
    library_repair::migrate(&db)?;
    // Include legacy tracks outside the scanned folder without holding a write lock.
    let mut measured: HashMap<_, _> = files.iter()
        .map(|(path, _, key, _)| (path.clone(), *key))
        .collect();
    for (path, known) in linked_fingerprints(&db)? {
        if let Some(root) = &root {
            let file = Path::new(&path);
            if file.starts_with(root) != dedicated || !file.starts_with(&directory) {
                continue;
            }
            if !measured.contains_key(&path) && !file.is_file() {
                report.missing += 1;
                continue;
            }
        }
        if known.is_none() && !measured.contains_key(&path) {
            if let Some(key) = library_repair::fingerprint(Path::new(&path)) {
                measured.insert(path, key);
            }
        }
    }
    // Keep decoding outside the transaction; resolve and write every association atomically.
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    audio_index.save(&tx)?;
    catalog::migrate_track_voice(&tx)?;
    let credits = FileCredits::load(&tx)?;
    let mut writer = TrackWriter::default();
    let mut imported=HashMap::new();
    let existing_files: HashMap<_, _> = named_ids(
        &tx,
        "SELECT min(id), file_path FROM tracks WHERE file_path IS NOT NULL
         GROUP BY file_path",
        [],
    )?
    .into_iter()
    .map(|(id, path)| (path, id))
    .collect();

    // Seed before inserting anything: a copy may sort before the original.
    let linked = linked_fingerprints(&tx)?;
    let mut seen = HashSet::new();
    for (path, stored) in &linked {
        if root.as_ref().is_some_and(|r| Path::new(path).starts_with(r) != dedicated) {
            continue;
        }
        if let Some(key) = measured.get(path).copied().or(*stored) {
            seen.insert(key);
            if Some(key) != *stored {
                library_repair::save_fingerprint(&tx, path, Some(key))?;
            }
        }
    }
    for path in unchanged {
        if let Some(&id) = existing_files.get(&path) {
            if dedicated { roots::classify(&tx, id)?; }
            report.existing += 1;
        }else if linked.contains_key(&path){
            report.existing+=1;
        }
    }
    for (file, tags, fingerprint, context) in files {
        if linked.contains_key(&file) && !existing_files.contains_key(&file) {
            report.existing += 1;
            continue;
        }
        let path = Path::new(&file);
        // A track can be deleted after discovery, while the scan waits for the database lock.
        if !path.is_file() {
            report.skipped += 1;
            continue;
        }
        if !linked.contains_key(&file) && seen.contains(&fingerprint) {
            report.duplicates += 1;
            continue;
        }
        // Only recover around read-only work. A failed write must roll back the transaction.
        let Ok(identified) = context.try_stage(path, "identify", || {
            credits.identify(path, Some(&directory), &[&tags], dedicated)
        }) else {
            report.skipped += 1;
            continue;
        };
        if !linked.contains_key(&file) {
            seen.insert(fingerprint);
        }
        let mut classification = identified.classification;
        if classification.is_cortina {
            classification.orchestra = None;
        }
        if let Some(id) = existing_files.get(&file) {
            if dedicated { roots::classify(&tx, *id)?; }
            tx.prepare_cached("UPDATE tracks SET is_local = 1 WHERE id = ?1")?
                .execute([id])?;
            report.existing += 1;
        } else {
            library_repair::save_fingerprint(&tx, &file, Some(fingerprint))?;
            let title = if dedicated {
                path.file_stem().and_then(|s| s.to_str()).unwrap_or(&identified.title)
            } else { &identified.title };
            let id=writer.insert(&tx, &file, title, classification, None)?;
            if !dedicated { imported.insert(id,path.to_owned()); }
            report.added_video |= crate::audio::is_video(path);
            report.added += 1;
        }
        if let Some((size, modified)) = stamps.get(&file) {
            tx.prepare_cached("INSERT OR REPLACE INTO scan_cache VALUES (?1,?2,?3)")?
                .execute(params![file,size,modified])?;
        }
        if let [recording] = identified.recordings.as_slice() {
            report.marked_local += tx
                .prepare_cached("UPDATE builtin_tracks SET is_local = 1 WHERE id = ?1 AND is_local = 0")?
                .execute([recording.id])?;
        }
    }
    let groups=crate::versions::group(&tx,&imported,false)?;
    report.versions=groups.redirects.len();
    report.review=groups.review;
    tx.commit()?;
    Ok(report)
}

#[derive(Default)]
pub(crate) struct BpmScanReport {
    pub tagged: usize,
    pub estimated: usize,
    pub skipped: usize,
}

#[derive(Default)]
pub(crate) struct FileBpm {
    tagged: Option<f64>,
    tempo: Option<Tempo>,
}

impl FileBpm {
    pub(crate) fn detect(path: &Path, tagged: Option<f64>, may_be_vals: bool) -> Self {
        // A 126 BPM waltz tag can mean either 63 or 84 bars/min. Only
        // the recording can resolve this. Some imports classify after decoding.
        let analyze = tagged.is_none() || (may_be_vals && tagged.is_some_and(Self::ambiguous_vals));
        Self {
            tagged,
            tempo: analyze.then(|| audio::analyze_tempo(path)).flatten(),
        }
    }

    fn ambiguous_vals(bpm: f64) -> bool {
        (100.0..150.0).contains(&bpm)
    }

    fn tag_for(&self, style: TempoStyle) -> Option<f64> {
        self.tagged
            .filter(|&bpm| style != TempoStyle::Vals || !Self::ambiguous_vals(bpm))
    }

    pub(crate) fn value(&self, style: TempoStyle) -> Option<f64> {
        self.tag_for(style)
            .map(|bpm| style.dance_bpm(bpm))
            .or_else(|| self.tempo.as_ref()?.bpm(style))
    }
}

fn file_bpm(path: &Path, may_be_vals: bool) -> Option<FileBpm> {
    if !path.is_file() {
        return None;
    }
    Some(FileBpm::detect(path, audio::track_tags(path).bpm, may_be_vals))
}

pub(crate) fn reset_bpms(database: &Path) -> rusqlite::Result<()> {
    let db = catalog::connect(database)?;
    db.execute("UPDATE tracks SET bpm = NULL WHERE bpm IS NOT NULL", [])?;
    Ok(())
}

pub(crate) fn guess_track_metadata(
    database: &Path,
    directory: Option<&Path>,
) -> rusqlite::Result<(usize, usize)> {
    let mut db = catalog::connect(database)?;
    let files = named_ids(
        &db,
        "SELECT id, file_path FROM tracks
         WHERE is_local = 1 AND is_cortina = 0
           AND file_path IS NOT NULL AND trim(file_path) != ''",
        [],
    )?;
    let total = files.len();
    // Read file tags before taking the write lock.
    let files = files
        .into_iter()
        .filter_map(|(id, file)| {
            let path = Path::new(&file);
            if !path.is_file() {
                return None;
            }
            let tags = audio::track_tags(path);
            Some((id, file, tags))
        })
        .collect::<Vec<_>>();
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    catalog::migrate_track_voice(&tx)?;
    let credits = FileCredits::load(&tx)?;
    let mut updated = 0;
    for (id, file, tags) in files {
        let current = tx
            .prepare_cached(
                "SELECT title, primary_orchestra_id, date, instrumental, musical_type_id
                 FROM tracks WHERE id = ?1 AND file_path = ?2
                     AND is_local = 1 AND is_cortina = 0",
            )?
            .query_row(params![id, file], |row| {
                Ok((
                    row.get::<_, Option<String>>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, Option<String>>(2)?,
                    row.get::<_, bool>(3)?,
                    row.get::<_, i64>(4)?,
                ))
            })
            .optional()?;
        let Some((old_title, old_orchestra, old_date, saved_voice, old_type)) = current else {
            continue;
        };
        let old_singers = tx
            .prepare_cached(
                "SELECT singer_id FROM track_singers WHERE track_id = ?1 ORDER BY singer_id",
            )?
            .query_map([id], |row| row.get::<_, i64>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let identified = credits.resolve(
            Path::new(&file),
            directory,
            &[&tags],
            false,
            Some(SavedCredits {
                title: old_title.as_deref(),
                orchestra: old_orchestra,
                singers: &old_singers,
                voice: saved_voice,
            }),
        );
        let classification = identified.classification;
        let title = Some(identified.title.as_str());
        let orchestra = classification.orchestra.unwrap_or(old_orchestra);
        let track_type = classification.track_type.unwrap_or(old_type);
        let date = preferred_date(classification.date.as_deref(), old_date.as_deref());
        let mut changed = title != old_title.as_deref()
            || orchestra != old_orchestra
            || track_type != old_type
            || date != old_date.as_deref();
        if changed {
            tx.prepare_cached(
                "UPDATE tracks SET title = ?2, primary_orchestra_id = ?3, date = ?4,
                     musical_type_id = ?5 WHERE id = ?1",
            )?
            .execute(params![id, title, orchestra, date, track_type])?;
            update_orchestra_link(&tx, id, old_orchestra, orchestra)?;
        }
        let found_singers = saved_voice || !classification.singers.is_empty();
        if found_singers && old_singers != classification.singers {
            tx.prepare_cached("DELETE FROM track_singers WHERE track_id = ?1")?
                .execute([id])?;
            let mut insert = tx.prepare_cached(
                "INSERT INTO track_singers (track_id, singer_id) VALUES (?1, ?2)",
            )?;
            for singer in classification.singers {
                insert.execute([id, singer])?;
            }
            changed = true;
        }
        updated += usize::from(changed);
    }
    tx.commit()?;
    Ok((updated, total))
}

pub(crate) fn update_orchestra_link(
    db: &Connection,
    id: i64,
    previous_primary: i64,
    primary: i64,
) -> rusqlite::Result<()> {
    if primary != previous_primary {
        db.execute(
            "DELETE FROM track_orchestras WHERE track_id = ?1 AND orchestra_id = ?2",
            [id, previous_primary],
        )?;
        db.execute(
            "INSERT INTO track_orchestras (track_id, orchestra_id) VALUES (?1, ?2) ON CONFLICT DO NOTHING",
            [id, primary],
        )?;
    }
    Ok(())
}

pub(crate) fn scan_bpms(
    database: &Path,
    missing_only: bool,
    mut progress: impl FnMut(usize, usize),
) -> rusqlite::Result<BpmScanReport> {
    let mut db = catalog::connect(database)?;
    let tracks = db
        .prepare(
            "SELECT t.id, t.file_path, mt.name, t.is_cortina, t.bpm
             FROM tracks t LEFT JOIN musical_types mt ON mt.id = t.musical_type_id
             WHERE t.file_path IS NOT NULL AND trim(t.file_path) != ''
               AND (NOT ?1 OR t.bpm IS NULL) ORDER BY t.id",
        )?
        .query_map([missing_only], |row| {
            let style = TempoStyle::from_type_name(
                &row.get::<_, Option<String>>(2)?.unwrap_or_default(),
                row.get(3)?,
            );
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                style,
                row.get::<_, Option<f64>>(4)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let total = tracks.len();
    progress(0, total);
    let mut uses = HashMap::<&str, usize>::new();
    let mut vals = HashSet::new();
    for (_, path, style, _) in &tracks {
        *uses.entry(path.as_str()).or_default() += 1;
        if *style == TempoStyle::Vals {
            vals.insert(path.as_str());
        }
    }
    let paths: Vec<&str> = uses.keys().copied().collect();

    // Decoding dominates the scan, so analyze several files at once.
    let workers = thread::available_parallelism()
        .map_or(1, |count| count.get().saturating_sub(1))
        .clamp(1, paths.len().max(1));
    let next = AtomicUsize::new(0);
    let mut by_path = HashMap::new();
    thread::scope(|scope| {
        let (sender, receiver) = mpsc::channel();
        for _ in 0..workers {
            let (sender, next, paths, vals) = (sender.clone(), &next, &paths, &vals);
            scope.spawn(move || {
                while let Some(&path) = paths.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let bpm = file_bpm(Path::new(path), vals.contains(path));
                    if sender.send((path, bpm)).is_err() {
                        break;
                    }
                }
            });
        }
        drop(sender);
        let mut done = 0;
        for (path, bpm) in receiver {
            done += uses[path];
            by_path.insert(path, bpm);
            progress(done, total);
        }
    });

    let mut report = BpmScanReport::default();
    let updates: Vec<_> = tracks
        .iter()
        .filter_map(|(id, path, style, original_bpm)| {
            let source = by_path[path.as_str()].as_ref();
            let Some(bpm) = source.and_then(|source| source.value(*style)) else {
                report.skipped += 1;
                return None;
            };
            Some((
                id,
                path,
                original_bpm,
                bpm,
                source.and_then(|source| source.tag_for(*style)).is_some(),
            ))
        })
        .collect();
    if updates.is_empty() {
        return Ok(report);
    }

    // Keep tempo calculations outside the write transaction and preserve edits made during the scan.
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    {
        let mut update = tx.prepare(
            "UPDATE tracks SET bpm = ?3 WHERE id = ?1 AND file_path = ?2 AND bpm IS ?4",
        )?;
        for (id, path, original_bpm, bpm, tagged) in updates {
            if update.execute(params![id, path, bpm, original_bpm])? == 0 {
                report.skipped += 1;
            } else if tagged {
                report.tagged += 1;
            } else {
                report.estimated += 1;
            }
        }
    }
    tx.commit()?;
    Ok(report)
}

pub(crate) fn music_versions(
    settings: &Settings,
    db: &Catalog,
    recording: i64,
) -> rusqlite::Result<Vec<i64>> {
    let mut paths = HashSet::new();
    Ok(matching_music_versions(settings, db)?
        .filter_map(|(matched, track, path)| {
            (matched == recording && paths.insert(path)).then_some(track)
        })
        .collect())
}

pub(crate) fn matching_music_versions<'a>(
    settings: &Settings,
    db: &'a Catalog,
) -> rusqlite::Result<impl Iterator<Item = (i64, i64, &'a Path)>> {
    let with_backup:HashSet<_>=db.music_tracks.iter().filter(|t|!t.alternate_files.is_empty()&&!t.missing_file()).map(|t|t.id).collect();
    Ok(matching_files(&settings.db, settings.music_directory(), &db.music_tracks)?
        .filter(move|(_,id,path)| audio::local_file_available(path)||with_backup.contains(id)))
}

pub(crate) fn matching_files<'a>(
    db: &Connection,
    directory: Option<&Path>,
    tracks: &'a [catalog::Track],
) -> rusqlite::Result<impl Iterator<Item = (i64, i64, &'a Path)>> {
    let credits = FileCredits::load(db)?;
    let directory = directory.and_then(|path| path.canonicalize().ok());
    Ok(tracks
        .iter()
        .filter(|track| !track.is_cortina)
        .filter_map(move |track| {
            let path = track.file_path.as_deref()?;
            let (stem, mut hints) = credits.classify(path, directory.as_deref(), &[], false, None);
            // The library may know the exact recording date even after a file is renamed
            // or moved. Use the saved credits before guessing from its path.
            if !track.primary.eq_ignore_ascii_case(UNKNOWN_ORCHESTRA) {
                hints.orchestra = Some(track.primary_orchestra_id);
            }
            hints.date = date_hint(&track.date).map(str::to_owned);
            let recording = credits
                .recordings
                .find(stem, std::iter::once(track.title.as_str()), &hints)?;
            let playable = track.playback_path()?;
            Some((recording.id, track.id, playable))
        }))
}

pub(crate) struct FileCredits {
    orchestras: Vec<(i64, CreditName)>,
    orchestra_aliases: HashMap<i64, Vec<String>>,
    singers: Vec<(i64, CreditName)>,
    types: Vec<(i64, String)>,
    tango: Option<i64>,
    vals: Option<i64>,
    milonga: Option<i64>,
    recordings: CatalogMatches,
}

struct SavedCredits<'a> {
    title: Option<&'a str>,
    orchestra: i64,
    singers: &'a [i64],
    voice: bool,
}

pub(crate) struct Identification {
    pub title: String,
    pub classification: TrackClassification,
    pub recordings: Vec<Recording>,
}

pub(crate) struct TrackClassification {
    pub(crate) orchestra: Option<i64>,
    pub(crate) singers: Vec<i64>,
    pub(crate) track_type: Option<i64>,
    pub(crate) date: Option<String>,
    pub(crate) is_cortina: bool,
    pub(crate) instrumental_override: Option<bool>,
}

impl FileCredits {
    pub(crate) fn load(db: &Connection) -> rusqlite::Result<Self> {
        let orchestras = named_ids(
            db,
            "SELECT id, name FROM orchestras WHERE trim(name) != ?1 COLLATE NOCASE",
            [UNKNOWN_ORCHESTRA],
        )?;
        let types = named_ids(db, "SELECT id, name FROM musical_types", [])?;
        let type_id = |key| {
            unique(
                types
                    .iter()
                    .filter_map(|(id, name)| (catalog::key(name) == key).then_some(*id)),
            )
        };
        Ok(Self {
            orchestra_aliases: orchestras
                .iter()
                .map(|(id, name)| {
                    let mut aliases = reference_data::orchestra_credit_aliases(name);
                    aliases.push(catalog::key(name));
                    (*id, aliases)
                })
                .collect(),
            orchestras: orchestras
                .into_iter()
                .map(|(id, name)| (id, CreditName::new(&name)))
                .collect(),
            singers: named_ids(db, "SELECT id, name FROM singers", [])?
                .into_iter()
                .filter(|(_, name)| !catalog::instrumental_label(name))
                .map(|(id, name)| (id, CreditName::new(&name)))
                .collect(),
            tango: type_id("tango"),
            vals: type_id("vals"),
            milonga: type_id("milonga"),
            types,
            recordings: CatalogMatches::load(db)?,
        })
    }

    // Unclassified tracks are saved as tangos unless they are cortinas.
    pub(crate) fn tempo_style(&self, classification: &TrackClassification) -> TempoStyle {
        match classification.track_type {
            _ if classification.is_cortina => TempoStyle::Other,
            None => TempoStyle::Tango,
            Some(id) if Some(id) == self.tango => TempoStyle::Tango,
            Some(id) if Some(id) == self.vals => TempoStyle::Vals,
            Some(id) if Some(id) == self.milonga => TempoStyle::Milonga,
            Some(_) => TempoStyle::Other,
        }
    }

    fn dance_type(&self, text: &str) -> Option<i64> {
        let name = Name::new(text);
        let vals = ["vals", "valse", "valses"]
            .iter()
            .any(|word| contains_word(&name, word));
        let milonga = ["milonga", "milongas"]
            .iter()
            .any(|word| contains_word(&name, word));
        match (vals, milonga) {
            (true, false) => self.vals,
            (false, true) => self.milonga,
            _ => None,
        }
    }

    pub(crate) fn identify(
        &self,
        path: &Path,
        directory: Option<&Path>,
        tags: &[&TrackTags],
        force_cortina: bool,
    ) -> Identification {
        self.resolve(path, directory, tags, force_cortina, None)
    }

    fn resolve(
        &self,
        path: &Path,
        directory: Option<&Path>,
        tags: &[&TrackTags],
        force_cortina: bool,
        saved: Option<SavedCredits<'_>>,
    ) -> Identification {
        let saved_title = saved.as_ref().and_then(|s| s.title);
        let (stem, mut classification) =
            self.classify(path, directory, tags, force_cortina, saved_title);
        let titles = || {
            tags.iter()
                .filter_map(|tag| tag.title.as_deref())
                .filter(|title| !title.trim().is_empty())
        };
        let saved_voice = saved.as_ref().map(|s| s.voice);
        if let Some(saved) = &saved {
            classification.instrumental_override = Some(saved.voice);
            if saved.voice {
                classification.singers.clear();
            }
            if classification.orchestra.is_none()
                && self.orchestras.iter().any(|(id, _)| *id == saved.orchestra)
            {
                classification.orchestra = Some(saved.orchestra);
                if classification.singers.is_empty() && !saved.voice {
                    classification.singers.extend_from_slice(saved.singers);
                }
            }
        }
        let tagged_date = tags
            .iter()
            .filter_map(|tag| tag.date.as_deref())
            .find_map(recording_date::from_tag);
        let recordings = if force_cortina {
            classification.track_type = None;
            Vec::new()
        } else {
            self.recordings
                .find_candidates(
                    stem,
                    titles().chain(saved_title),
                    &classification,
                    tagged_date.as_deref(),
                )
                .into_iter()
                .cloned()
                .collect()
        };
        let fields = Recording::consensus(&recordings, classification.instrumental_override);
        classification.orchestra = fields.orchestra.or(classification.orchestra);
        classification.track_type = fields.track_type.or(classification.track_type);
        classification.instrumental_override = saved_voice
            .or(fields.voice)
            .or(classification.instrumental_override);
        if classification.instrumental_override == Some(true) {
            classification.singers.clear();
        } else if let Some(singers) = fields.singers {
            classification.singers = singers.to_vec();
        }
        classification.date = preferred_date(fields.date, classification.date.as_deref())
            .map(str::to_owned)
            .or(tagged_date);
        let aliases = classification
            .orchestra
            .and_then(|id| self.orchestra_aliases.get(&id))
            .map_or(&[][..], Vec::as_slice);
        let title = if let Some(title) = fields.title {
            title.to_owned()
        } else if let Some(title) = titles().next() {
            without_orchestra(title, aliases).to_owned()
        } else if let Some(title) = saved_title.filter(|title| !title.trim().is_empty()) {
            title.to_owned()
        } else {
            filename_title(stem, aliases)
        };
        Identification {
            title,
            classification,
            recordings,
        }
    }

    fn classify<'a>(
        &self,
        path: &'a Path,
        directory: Option<&Path>,
        tags: &[&TrackTags],
        force_cortina: bool,
        saved_title: Option<&str>,
    ) -> (&'a str, TrackClassification) {
        let stem = if path.is_absolute() {
            path.file_stem().and_then(|stem| stem.to_str())
        } else {
            path.to_str().and_then(stored_file_stem)
        }
        .unwrap_or("");
        let folders = || {
            path.ancestors()
                .skip(1)
                .take_while(|folder| directory.is_some_and(|root| folder.starts_with(root)))
                .filter_map(|folder| folder.file_name()?.to_str())
        };
        let titles = || tags.iter().filter_map(|tags| tags.title.as_deref());
        let genres = || tags.iter().filter_map(|tags| tags.genre.as_deref());
        let artists = || tags.iter().filter_map(|tags| tags.artist.as_deref());
        let album_artists = || tags.iter().filter_map(|tags| tags.album_artist.as_deref());
        let is_cortina = std::iter::once(stem).chain(folders()).any(|text| {
            let name = Name::new(text);
            contains_word(&name, "cortina") || name.key == "cortinas"
        });
        let orchestra = artists()
            .find_map(|text| self.match_orchestra(text, false))
            .or_else(|| self.match_orchestra(stem, false))
            .or_else(|| {
                // A compilation can credit an unrelated album artist or folder. A known
                // vocalist alone in the artist tag still leaves room for an orchestra.
                if artists().any(|text| match_credit(self.singers.iter(), text).is_none()) {
                    return None;
                }
                album_artists()
                    .find_map(|text| self.match_orchestra(text, false))
                    .or_else(|| folders().find_map(|text| self.match_orchestra(text, true)))
            });
        let track_type = genres()
            .find_map(|text| {
                self.types
                    .iter()
                    .find(|(_, name)| name.eq_ignore_ascii_case(text.trim()))
                    .map(|(id, _)| *id)
                    .or_else(|| self.dance_type(text))
            })
            .or_else(|| {
                // A separate genre label is stronger evidence than a word inside a title.
                unique(
                    credit_parts(stem)
                        .map(str::trim)
                        .filter(|part| part.chars().all(char::is_alphabetic))
                        .filter_map(|part| self.dance_type(part)),
                )
            })
            .or_else(|| self.dance_type(stem))
            .or_else(|| titles().find_map(|text| self.dance_type(text)))
            .or_else(|| folders().find_map(|text| self.dance_type(text)));
        let is_instrumental = |text: &str| contains_word(&Name::new(text), "instrumental");
        let marked_instrumental = std::iter::once(stem)
            .chain(titles())
            .chain(genres())
            .chain(album_artists())
            .chain(artists())
            .chain(tags.iter().filter_map(|tags| tags.comment.as_deref()))
            .any(is_instrumental);
        let singer = if marked_instrumental {
            None
        } else {
            let orchestra_name = orchestra
                .and_then(|id| self.orchestras.iter().find(|(candidate, _)| *candidate == id))
                .map(|(_, name)| name);
            let sources = || {
                std::iter::once(stem)
                    .chain(titles())
                    .chain(saved_title)
                    .chain(artists())
            };
            sources().find_map(|text| self.explicit_singer_credit(text)).or_else(|| {
                sources().find_map(|text| {
                    // Names such as Troilo and Canaro also appear in the singer reference.
                    let names = self
                        .singers
                        .iter()
                        .filter(|(_, name)| Some(name) != orchestra_name);
                    match_credit(names, text)
                })
            })
        };
        // A folder label is only a fallback when the track gives no vocal credit.
        let instrumental = marked_instrumental || (singer.is_none() && folders().any(is_instrumental));
        let classification = TrackClassification {
            orchestra,
            singers: singer.into_iter().collect(),
            track_type,
            date: std::iter::once(stem)
                .chain(titles())
                .chain(saved_title)
                .find_map(recording_date::in_text),
            is_cortina: force_cortina || is_cortina,
            instrumental_override: instrumental.then_some(true),
        };
        (stem, classification)
    }

    fn match_orchestra(&self, text: &str, folder: bool) -> Option<i64> {
        let name = Name::new(text);
        let mut full = self
            .orchestras
            .iter()
            .filter(|(_, artist)| artist.matches(&name, None, &[]));
        if let Some((id, _)) = full.next() {
            return full.next().is_none().then_some(*id);
        }
        let parts = credit_alias_candidates(text, name.key.clone());
        unique(self.orchestra_aliases.iter().filter_map(|(id, aliases)| {
            aliases
                .iter()
                .any(|alias| parts.contains(alias) || (folder && contains_word(&name, alias)))
                .then_some(*id)
        }))
    }

    fn explicit_singer_credit(&self, text: &str) -> Option<i64> {
        // An explicit vocalist credit can name the bandleader too.
        let normalized = text.to_lowercase().replace(['_', '.'], " ");
        let singer = credit_parts(&normalized).find_map(|part| {
            let offset = part
                .split_inclusive(char::is_whitespace)
                .scan(0, |offset, word| {
                    *offset += word.len();
                    Some((word.trim_end(), *offset))
                })
                .find_map(|(word, offset)| {
                    matches!(word, "canta" | "con" | "avec" | "feat" | "ft").then_some(offset)
                })?;
            match_credit(self.singers.iter(), part[offset..].trim())
        });
        singer
    }
}

// A year or month should not erase a more precise date it agrees with.
pub(crate) fn preferred_date<'a>(
    detected: Option<&'a str>,
    current: Option<&'a str>,
) -> Option<&'a str> {
    match (detected, current) {
        (Some(date), Some(saved)) if saved.starts_with(date) => Some(saved),
        (date, saved) => date.or(saved),
    }
}

fn without_orchestra<'a>(title: &'a str, aliases: &[String]) -> &'a str {
    let separator = |ch: char| matches!(ch, '-' | '_' | '–' | '—' | '·');
    let trim = |ch: char| separator(ch) || ch.is_whitespace();
    let is_credit = |part: &str| !part.is_empty() && aliases.contains(&catalog::key(part));
    for (index, mark) in title.match_indices(separator) {
        let before = title[..index].trim_matches(trim);
        let after = title[index + mark.len()..].trim_matches(trim);
        if !after.is_empty() && is_credit(before) {
            return after;
        }
        if !before.is_empty() && is_credit(after) {
            return before;
        }
    }
    title
}

fn filename_title(stem: &str, aliases: &[String]) -> String {
    let stem = stem.trim();
    let digits = stem.bytes().take_while(u8::is_ascii_digit).count();
    let stem = if digits > 0 {
        stem[digits..]
            .trim_start()
            .strip_prefix(['-', '–', '—', '.', '_'])
            .map(str::trim_start)
            .filter(|s| !s.is_empty())
            .unwrap_or(stem)
    } else {
        stem
    };
    let stem = without_orchestra(stem, aliases);
    let mut cleaned = String::with_capacity(stem.len());
    let mut depth = 0;
    let mut group_start = 0;
    for ch in stem.chars() {
        match ch {
            '(' => {
                if depth == 0 {
                    group_start = cleaned.len();
                }
                depth += 1;
            }
            ')' if depth > 0 => {
                depth -= 1;
                if depth == 0 {
                    cleaned.truncate(group_start);
                    continue;
                }
            }
            _ => {}
        }
        cleaned.push(if ch == '_' { ' ' } else { ch });
    }
    let cleaned = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    if cleaned.is_empty() {
        return "Audio".to_owned();
    }
    cleaned
}

fn contains_word(name: &Name, word: &str) -> bool {
    name.occurrences(word).next().is_some()
}

fn credit_parts(text: &str) -> impl Iterator<Item = &str> {
    text.split(['-', '–', '—', '_', '(', ')', '[', ']', '+', '&', '/'])
}

fn match_credit<'a>(
    names: impl Iterator<Item = &'a (i64, CreditName)> + Clone,
    text: &str,
) -> Option<i64> {
    let name = Name::new(text);
    let mut full = names
        .clone()
        .filter(|(_, artist)| artist.matches(&name, None, &[]));
    if let Some((id, _)) = full.next() {
        return full.next().is_none().then_some(*id);
    }
    let aliases = credit_alias_candidates(text, name.key.clone());
    unique(
        names.filter_map(|(id, artist)| artist.matches(&name, None, &aliases).then_some(*id)),
    )
}

fn credit_alias_candidates(text: &str, full: String) -> Vec<String> {
    let separated = text
        .to_lowercase()
        .replace(" con ", " - ")
        .replace(" canta ", " - ")
        .replace(" avec ", " - ");
    // Include the entire credit for hyphenated surnames.
    std::iter::once(full)
        .chain(credit_parts(&separated).map(catalog::key))
        .collect()
}

#[derive(Default)]
pub(crate) struct TrackWriter {
    unknown_type: Option<i64>,
    tango_type: Option<i64>,
    unknown_orchestra: Option<i64>,
}

impl TrackWriter {
    pub(crate) fn insert(
        &mut self,
        db: &Connection,
        file: &str,
        stem: &str,
        classification: TrackClassification,
        bpm: Option<f64>,
    ) -> rusqlite::Result<i64> {
        let TrackClassification {
            orchestra,
            singers,
            track_type,
            date,
            is_cortina,
            instrumental_override,
        } = classification;
        let orchestra = match orchestra {
            Some(id) => id,
            None => fallback(
                db,
                &mut self.unknown_orchestra,
                "SELECT id FROM orchestras WHERE trim(name) = ?1 COLLATE NOCASE",
                "INSERT INTO orchestras (name) VALUES (?1)",
                UNKNOWN_ORCHESTRA,
            )?,
        };
        let track_type = match track_type {
            Some(id) => id,
            None => fallback(
                db,
                if is_cortina {
                    &mut self.unknown_type
                } else {
                    &mut self.tango_type
                },
                "SELECT id FROM musical_types WHERE trim(name) = ?1 COLLATE NOCASE",
                "INSERT INTO musical_types (name) VALUES (?1)",
                if is_cortina { OTHER_TYPE } else { TANGO_TYPE },
            )?,
        };
        let title = Some(stem.trim()).filter(|title| !title.is_empty());
        // Unattended scans have no review step. Preserve their historical default.
        let instrumental = instrumental_override.unwrap_or(singers.is_empty());
        db.prepare_cached(
            "INSERT INTO tracks (title, musical_type_id, primary_orchestra_id, bpm, file_path, date,
                                  is_local, is_cortina, instrumental)
             VALUES (?1, ?2, ?3, ?4, ?5, CASE
                 WHEN ?6 GLOB '[0-9][0-9][0-9][0-9]'
                   OR (length(?6) = 7 AND date(?6 || '-01', '+0 days') IS (?6 || '-01'))
                   OR (length(?6) = 10 AND date(?6, '+0 days') IS ?6)
                  THEN ?6 END, 1, ?7, ?8)",
        )?
        .execute(params![
            title, track_type, orchestra, bpm, file, date, is_cortina, instrumental,
        ])?;
        let track = db.last_insert_rowid();
        db.prepare_cached("INSERT INTO track_orchestras (track_id, orchestra_id) VALUES (?1, ?2)")?
            .execute(params![track, orchestra])?;
        if !instrumental && !singers.is_empty() {
            let mut insert = db.prepare_cached(
                "INSERT INTO track_singers (track_id, singer_id) VALUES (?1, ?2)",
            )?;
            for singer in singers {
                insert.execute([track, singer])?;
            }
        }
        Ok(track)
    }
}

pub(crate) fn named_ids(
    db: &Connection,
    sql: &str,
    params: impl rusqlite::Params,
) -> rusqlite::Result<Vec<(i64, String)>> {
    db.prepare(sql)?
        .query_map(params, |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect()
}

pub(crate) fn named_id(db: &Connection, table: &str, name: &str) -> rusqlite::Result<i64> {
    // Callers supply a fixed table name; the name being looked up is a parameter.
    let find = format!("SELECT id FROM {table} WHERE trim(name) = ?1 COLLATE NOCASE");
    if let Some(id) = db
        .prepare_cached(&find)?
        .query_row([name], |row| row.get(0))
        .optional()?
    {
        return Ok(id);
    }
    db.prepare_cached(&format!("INSERT INTO {table} (name) VALUES (?1)"))?
        .execute([name])?;
    Ok(db.last_insert_rowid())
}

fn fallback(
    db: &Connection,
    cached: &mut Option<i64>,
    select: &str,
    insert: &str,
    name: &str,
) -> rusqlite::Result<i64> {
    if let Some(id) = *cached {
        return Ok(id);
    }
    let id = match db.query_row(select, [name], |row| row.get(0)).optional()? {
        Some(id) => id,
        None => {
            db.execute(insert, [name])?;
            db.last_insert_rowid()
        }
    };
    *cached = Some(id);
    Ok(id)
}

fn unique<T>(mut values: impl Iterator<Item = T>) -> Option<T> {
    let first = values.next()?;
    values.next().is_none().then_some(first)
}

#[derive(Clone)]
pub(crate) struct Recording {
    id: i64,
    title: Option<String>,
    orchestra: i64,
    track_type: i64,
    pub date: Option<String>,
    singers: Vec<i64>,
    instrumental: bool,
}

pub(crate) struct CatalogFields<'a> {
    pub title: Option<&'a str>,
    pub orchestra: Option<i64>,
    pub track_type: Option<i64>,
    pub date: Option<&'a str>,
    pub singers: Option<&'a [i64]>,
    pub voice: Option<bool>,
}

impl Recording {
    fn instrumental(&self) -> bool {
        self.instrumental
    }

    // Audio analysis can distinguish versions, but never override a unique match.
    pub(crate) fn consensus(records: &[Self], voice: Option<bool>) -> CatalogFields<'_> {
        fn common<T: PartialEq>(mut values: impl Iterator<Item = T>) -> Option<T> {
            let first = values.next()?;
            values.all(|value| value == first).then_some(first)
        }
        let filter = voice.filter(|&v| records.iter().any(|r| r.instrumental() == v));
        let candidates = || records.iter().filter(|r| filter.is_none_or(|v| r.instrumental() == v));
        CatalogFields {
            title: common(candidates().map(|r| r.title.as_deref())).flatten(),
            orchestra: common(candidates().map(|r| r.orchestra)),
            track_type: common(candidates().map(|r| r.track_type)),
            date: common(candidates().map(|r| r.date.as_deref())).flatten(),
            singers: common(candidates().map(|r| r.singers.as_slice())),
            voice: common(candidates().map(Self::instrumental)),
        }
    }
}

#[derive(Default)]
struct CatalogMatches {
    recordings: HashMap<i64, Recording>,
    filenames: HashMap<String, Vec<i64>>,
    titles: HashMap<String, Vec<i64>>,
}

impl CatalogMatches {
    fn load(db: &Connection) -> rusqlite::Result<Self> {
        let mut matches = Self::default();
        let mut statement = db.prepare(
            "SELECT id, title, primary_orchestra_id, musical_type_id, date, file_path,
                    instrumental
             FROM builtin_tracks WHERE is_cortina = 0",
        )?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            let recording = Recording {
                id: row.get(0)?,
                title: row.get(1)?,
                orchestra: row.get(2)?,
                track_type: row.get(3)?,
                date: row.get(4)?,
                singers: Vec::new(),
                instrumental: row.get(6)?,
            };
            let file: Option<String> = row.get(5)?;
            // A file can use the main title alone, without the catalog's parenthetical suffix.
            let short_title = recording.title.as_deref().and_then(|title| {
                let (main, suffix) = title.trim_end().strip_suffix(')')?.rsplit_once(" (")?;
                (!suffix.contains(['(', ')'])).then_some(main)
            });
            for (index, text) in [
                (&mut matches.filenames, file.as_deref().and_then(stored_file_stem)),
                (&mut matches.titles, recording.title.as_deref()),
            ] {
                let key = catalog::key(text.unwrap_or_default());
                if !key.is_empty() {
                    index.entry(key).or_default().push(recording.id);
                }
            }
            if let Some(key) = short_title.map(catalog::key).filter(|key| !key.is_empty()) {
                matches.titles.entry(key).or_default().push(recording.id);
            }
            matches.recordings.insert(recording.id, recording);
        }
        let mut statement = db.prepare(
            "SELECT ts.track_id, ts.singer_id, s.name FROM track_singers ts
             JOIN builtin_tracks t ON t.id = ts.track_id JOIN singers s ON s.id = ts.singer_id
             WHERE t.is_cortina = 0
             ORDER BY ts.track_id, ts.singer_id",
        )?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            if let Some(recording) = matches.recordings.get_mut(&row.get::<_, i64>(0)?) {
                let name: String = row.get(2)?;
                if !recording.instrumental
                    && !catalog::instrumental_label(&name)
                {
                    recording.singers.push(row.get(1)?);
                }
            }
        }
        Ok(matches)
    }

    fn find<'a>(
        &self,
        stem: &str,
        titles: impl Iterator<Item = &'a str>,
        hints: &TrackClassification,
    ) -> Option<&Recording> {
        match self.find_candidates(stem, titles, hints, None).as_slice() {
            [recording] => Some(*recording),
            _ => None,
        }
    }

    fn find_candidates<'a>(
        &self,
        stem: &str,
        titles: impl Iterator<Item = &'a str>,
        hints: &TrackClassification,
        tagged_date: Option<&str>,
    ) -> Vec<&Recording> {
        // A unique reference filename takes precedence over conflicting file tags.
        if let Some([id]) = self.filenames.get(&catalog::key(stem)).map(Vec::as_slice) {
            return vec![&self.recordings[id]];
        }
        let date = hints.date.as_deref().and_then(date_hint).or_else(|| {
            unique(
                stem.split(|c: char| !c.is_ascii_digit() && c != '-')
                    .filter_map(|part| date_hint(part.trim_matches('-'))),
            )
            .or_else(|| {
                unique(
                    stem.split(|c: char| !c.is_alphanumeric())
                        .filter(|word| word.len() == 4)
                        .filter_map(date_hint),
                )
            })
        });
        let name = Name::new(stem);
        let stem = stem.trim_start();
        let number_len = stem.bytes().take_while(u8::is_ascii_digit).count();
        let title_start = &stem[number_len..];
        let numbered_title = if (1..=3).contains(&number_len)
            && title_start.starts_with(|c: char| c.is_whitespace() || "-_.".contains(c))
        {
            Some(catalog::key(title_start.trim_start_matches(|c: char| {
                c.is_whitespace() || "-_.".contains(c)
            })))
        } else {
            None
        };
        let mut best: Vec<&Recording> = Vec::new();
        let mut best_rank = None;
        let mut consider = |key: &str, candidates: &[i64], exact: bool, filename: bool| {
            for id in candidates {
                let recording = &self.recordings[id];
                let singer_matches = hints
                    .singers
                    .iter()
                    .any(|id| recording.singers.contains(id));
                if hints.orchestra.is_some_and(|id| id != recording.orchestra)
                    || hints.instrumental_override.is_some_and(|instrumental| {
                        instrumental != recording.instrumental()
                    })
                    || (!hints.singers.is_empty() && !singer_matches)
                {
                    continue;
                }
                // A tag may describe the release or file creation. It can break a
                // tie, but only a date in the name or saved hints can rule out a take.
                let date_precision = match date.or(tagged_date).zip(recording.date.as_deref()) {
                    Some((hint, known)) if hint.starts_with(known) || known.starts_with(hint) => {
                        hint.len().min(known.len())
                    }
                    Some(_) if date.is_some() => continue,
                    _ => 0,
                };
                let rank = (
                    filename,
                    exact,
                    key.len(),
                    date_precision,
                    singer_matches,
                    hints.track_type == Some(recording.track_type),
                );
                if best_rank.is_none_or(|current| rank > current) {
                    best_rank = Some(rank);
                    best.clear();
                    best.push(recording);
                } else if best_rank == Some(rank)
                    && !best.iter().any(|other| other.id == recording.id)
                {
                    best.push(recording);
                }
            }
        };
        if let Some(candidates) = self.filenames.get(&name.key) {
            consider(&name.key, candidates, true, true);
        }
        // A catalog filename can identify a recording. A title alone can also belong
        // to an interpretation that the catalog does not list.
        if hints.orchestra.is_none() {
            return best;
        }
        for title in titles {
            let key = catalog::key(title);
            if let Some(candidates) = self.titles.get(&key) {
                consider(&key, candidates, true, false);
            }
        }
        // Allow extra text such as an artist, a recording year, or a track number.
        for title in name.phrases() {
            let exact = title == name.key || Some(title) == numbered_title.as_deref();
            if let Some(candidates) = self.titles.get(title) {
                consider(title, candidates, exact, false);
            }
        }
        best
    }
}

fn date_hint(text: &str) -> Option<&str> {
    let mut parts = text.split('-');
    let year = parts.next()?;
    let in_range = |part: &str, length, range: std::ops::RangeInclusive<u16>| {
        part.len() == length
            && part.bytes().all(|c| c.is_ascii_digit())
            && part.parse().is_ok_and(|value| range.contains(&value))
    };
    (in_range(year, 4, 1900..=2099)
        && parts.next().is_none_or(|month| in_range(month, 2, 1..=12))
        && parts.next().is_none_or(|day| in_range(day, 2, 1..=31))
        && parts.next().is_none())
    .then_some(text)
}

fn stored_file_stem(file: &str) -> Option<&str> {
    // A catalog can have paths recorded on a different platform.
    let name = file.rsplit(['/', '\\']).next()?;
    Path::new(name).file_stem()?.to_str()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::{fs, io::Write};

    #[test]
    fn cortina_scan_keeps_names_and_ignores_different_tags() {
        let temp = tempfile::tempdir().unwrap();
        let database = temp.path().join("catalog.sqlite");
        catalog::seed_user_tracks(&database,&[]).unwrap();
        let (_, settings) = catalog::open(&database).unwrap();
        let root = temp.path().canonicalize().unwrap();
        settings.write("cortina_directory",root.to_str().unwrap()).unwrap();
        let original = root.join("Z - Mon titre.mp3");
        let mut data = include_bytes!("test_audio/tone.mp3").to_vec();
        fs::write(&original,&data).unwrap();
        let run = || scan(&database,&root,Language::French).unwrap();
        assert_eq!(run().added,1);
        let copy = root.join("A - Autre titre.mp3");
        data.extend_from_slice(b"TAG");
        data.extend_from_slice(&[0;125]);
        fs::write(&copy,&data).unwrap();
        for _ in 0..2 {
            let r = run();
            assert_eq!((r.added,r.existing,r.duplicates),(0,1,1));
        }
        let (catalog,_) = catalog::open(&database).unwrap();
        assert_eq!(catalog.music_tracks[0].title,"Z - Mon titre");
        assert!(original.exists() && copy.exists());
    }

    #[test]
    fn scan_continues_after_a_tag_reader_panics() {
        let temp = tempfile::tempdir().unwrap();
        let database = temp.path().join("catalog.sqlite");
        fs::write(&database, catalog::SHIPPED_DATABASE).unwrap();
        catalog::open(&database).unwrap();
        let music = temp.path().join("music");
        fs::create_dir(&music).unwrap();
        for name in ["A.mp3", "B.mp3"] {
            fs::write(music.join(name), include_bytes!("test_audio/tone.mp3")).unwrap();
        }
        fs::write(music.join("notes.txt"), "ignored").unwrap();
        let mut updates = Vec::new();
        let progress = |done, total| updates.push((done, total));
        let report = scan_with_tags(&database, &music, Language::English, progress, |path| {
            if path.ends_with("A.mp3") {
                panic!("simulated decoder error");
            }
            audio::track_tags(path)
        }).unwrap();
        assert_eq!(updates, [(0, 2), (1, 2), (2, 2)]);
        assert_eq!((report.skipped, report.added), (1, 1));
        let db = catalog::connect(&database).unwrap();
        let file: String = db.query_row(
            "SELECT file_path FROM tracks WHERE file_path IS NOT NULL", [], |row| row.get(0)
        ).unwrap();
        assert!(Path::new(&file).ends_with("B.mp3"));
    }

    #[test]
    fn catalog_date_precedes_file_tags_when_matching_by_title_and_orchestra() {
        let temp = tempfile::tempdir().unwrap();
        let database = temp.path().join("catalog.sqlite");
        fs::write(&database, catalog::SHIPPED_DATABASE).unwrap();
        let (_, settings) = catalog::open(&database).unwrap();
        let credits = FileCredits::load(&settings.db).unwrap();
        let identify = |title: &str, date: &str| {
            let tags = TrackTags {
                title: Some(title.into()),
                artist: Some("Rodolfo Biagi".into()),
                date: Some(date.into()),
                ..Default::default()
            };
            credits.identify(Path::new("Piste 01.wav"), None, &[&tags], false)
        };
        let matched = identify("Tu Melodía", "2024-01-02");
        assert_eq!(matched.classification.date.as_deref(), Some("1945-05-25"));
        let unknown = identify("Titre inédit", "2024-01-02");
        assert_eq!(unknown.classification.date.as_deref(), Some("2024-01-02"));
    }

    #[test]
    fn identifies_vocal_credits_in_embedded_titles() {
        let temp = tempfile::tempdir().unwrap();
        let database = temp.path().join("catalog.sqlite");
        fs::write(&database, catalog::SHIPPED_DATABASE).unwrap();
        let (_, settings) = catalog::open(&database).unwrap();
        let credits = FileCredits::load(&settings.db).unwrap();
        let tags = TrackTags {
            title: Some("Titre inédit (feat. Fiorentino)".into()),
            artist: Some("Aníbal Troilo".into()),
            ..TrackTags::default()
        };
        let classified = credits.identify(Path::new("Piste 01.wav"), None, &[&tags], false).classification;
        assert_eq!(
            classified.singers,
            [named_id(&settings.db, "singers", "Francisco Fiorentino").unwrap()],
        );
        let classified = credits.identify(Path::new("Instrumental.wav"), None, &[&tags], false).classification;
        assert!(classified.singers.is_empty());
        let root = temp.path();
        let path = root.join("instrumental").join("Piste 01.wav");
        let classified = credits.identify(&path, Some(root), &[&tags], false).classification;
        assert_eq!(classified.instrumental_override, None);
        assert!(!classified.singers.is_empty());
        let classified = credits.identify(&path, Some(root), &[], false).classification;
        assert_eq!(classified.instrumental_override, Some(true));
        assert!(classified.singers.is_empty());
    }

    #[test]
    fn guessing_repairs_orchestra_credits_without_attributing_titles_or_city_names() {
        use lofty::tag::{ItemKey, Tag, TagExt, TagType};

        let temp = tempfile::tempdir().unwrap();
        let database = temp.path().join("catalog.sqlite");
        fs::write(&database, catalog::SHIPPED_DATABASE).unwrap();
        catalog::open(&database).unwrap();
        let mut db = catalog::connect(&database).unwrap();
        let orchestra = |name| {
            db.query_row("SELECT id FROM orchestras WHERE name = ?1", [name], |row| {
                row.get::<_, i64>(0)
            })
            .unwrap()
        };
        let otros = orchestra("Otros Aires");
        let unknown = orchestra(UNKNOWN_ORCHESTRA);
        let folder = temp.path().join("Tangos de Buenos Aires");
        fs::create_dir_all(folder.join("La Típica Misteriosa")).unwrap();
        let mut writer = TrackWriter::default();
        let mut tracks = Vec::new();
        let cases = [
            (
                "La Típica Misteriosa/Una grabación.mp3",
                None,
                None,
                otros,
                orchestra("Orquesta Típica Misteriosa Buenos Aires"),
            ),
            (
                "Otra grabación.mp3",
                Some("Donato Racciatti"),
                Some("Otros Aires"),
                otros,
                orchestra("Donato RACCIATTI"),
            ),
            (
                "Hugo Diaz - grabación.mp3",
                None,
                None,
                otros,
                orchestra("Hugo Díaz"),
            ),
            ("Todo Era Liebe.mp3", None, None, unknown, unknown),
            (
                "Compilación.mp3",
                Some("Artista fuera del catálogo"),
                Some("Otros Aires"),
                unknown,
                unknown,
            ),
            (
                "Otro tango.mp3",
                Some("Otros Aires"),
                None,
                unknown,
                otros,
            ),
        ];
        let tx = db.transaction().unwrap();
        for (filename, artist, album_artist, before, expected) in cases {
            let path = folder.join(filename);
            fs::write(&path, include_bytes!("test_audio/tone.mp3")).unwrap();
            if let Some(artist) = artist {
                let mut tag = Tag::new(TagType::Id3v2);
                tag.insert_text(ItemKey::TrackArtist, artist.into());
                if let Some(album_artist) = album_artist {
                    tag.insert_text(ItemKey::AlbumArtist, album_artist.into());
                }
                tag.save_to_path(&path, Default::default()).unwrap();
                let tags = audio::track_tags(&path);
                assert_eq!(tags.artist.as_deref(), Some(artist));
                assert_eq!(tags.album_artist.as_deref(), album_artist);
            }
            let id = writer
                .insert(
                    &tx,
                    path.to_str().unwrap(),
                    path.file_stem().unwrap().to_str().unwrap(),
                    TrackClassification {
                        orchestra: Some(before),
                        singers: Vec::new(),
                        track_type: None,
                        date: None,
                        is_cortina: false,
                        instrumental_override: None,
                    },
                    None,
                )
                .unwrap();
            tracks.push((id, filename, expected));
        }
        tx.commit().unwrap();
        assert_eq!(
            guess_track_metadata(&database, Some(temp.path())).unwrap(),
            (4, 6)
        );
        for (id, filename, expected) in tracks {
            let saved = db
                .query_row(
                    "SELECT t.primary_orchestra_id, o.orchestra_id FROM tracks t
                     JOIN track_orchestras o ON o.track_id = t.id WHERE t.id = ?1",
                    [id],
                    |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)),
                )
                .unwrap();
            assert_eq!(saved, (expected, expected), "{filename}");
        }
        assert_eq!(
            guess_track_metadata(&database, Some(temp.path())).unwrap(),
            (0, 6)
        );
    }

    pub(crate) fn write_click_track(mut wave: impl Write) {
        // Ten seconds of 8 kHz mono PCM with a click every half-second.
        wave.write_all(b"RIFF").unwrap();
        wave.write_all(&160_036_u32.to_le_bytes()).unwrap();
        wave.write_all(b"WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1f\0\0\x80\x3e\0\0\x02\0\x10\0data")
            .unwrap();
        wave.write_all(&160_000_u32.to_le_bytes()).unwrap();
        let mut beat = [0; 8000];
        for sample in beat[..160].chunks_exact_mut(2) {
            sample.copy_from_slice(&16_000_i16.to_le_bytes());
        }
        wave.write_all(&beat.repeat(20)).unwrap();
    }

    #[test]
    fn ambiguous_waltz_tag_uses_audio_only_for_the_waltz() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("click.wav");
        write_click_track(fs::File::create(&path).unwrap());
        let bpm = FileBpm::detect(&path, Some(126.0), true);
        assert_eq!(bpm.value(TempoStyle::Tango), Some(126.0));
        assert!((bpm.value(TempoStyle::Vals).unwrap() - 60.0).abs() < 1.0);
    }

    #[test]
    fn bpm_scan_prefers_tags_and_preserves_values_when_no_bpm_can_be_found() {
        let temp = tempfile::tempdir().unwrap();
        let database = temp.path().join("catalog.sqlite");
        let db = Connection::open(&database).unwrap();
        db.execute_batch(
            "CREATE TABLE musical_types (id INTEGER PRIMARY KEY, name TEXT);
             CREATE TABLE tracks (id INTEGER PRIMARY KEY, file_path TEXT, bpm REAL,
                                  musical_type_id INTEGER, is_cortina INTEGER NOT NULL DEFAULT 0);",
        )
        .unwrap();
        let tagged = temp.path().join("tagged.wav");
        let invalid_tag = temp.path().join("invalid-tag.wav");
        for (path, value) in [(&tagged, b"93.5"), (&invalid_tag, b"oops")] {
            let mut file = fs::File::create(path).unwrap();
            file.write_all(b"ID3\x03\0\0\0\0\0\x0fTBPM\0\0\0\x05\0\0\0").unwrap();
            file.write_all(value).unwrap();
            write_click_track(file);
        }
        let untagged = temp.path().join("untagged.wav");
        write_click_track(fs::File::create(&untagged).unwrap());
        let unreadable = temp.path().join("unreadable.wav");
        fs::write(&unreadable, b"not audio").unwrap();
        let missing = temp.path().join("missing.wav");
        for (id, path, bpm) in [
            (1, Some(&tagged), Some(88.0)),
            (2, Some(&invalid_tag), None),
            (3, Some(&untagged), Some(91.0)),
            (4, Some(&missing), Some(92.0)),
            (5, Some(&unreadable), Some(94.0)),
            (6, None, Some(99.0)),
            (7, Some(&tagged), Some(77.0)),
            (8, Some(&tagged), Some(80.0)),
        ] {
            db.execute(
                "INSERT INTO tracks (id, file_path, bpm) VALUES (?1, ?2, ?3)",
                params![id, path.and_then(|path| path.to_str()), bpm],
            )
            .unwrap();
        }

        let mut steps = Vec::new();
        let report = scan_bpms(&database, false, |done, total| {
            steps.push((done, total));
            if done == total {
                db.execute_batch(
                    "UPDATE tracks SET file_path = NULL WHERE id = 7;
                     UPDATE tracks SET bpm = 81 WHERE id = 8;",
                )
                .unwrap();
            }
        })
        .unwrap();
        assert_eq!((report.tagged, report.estimated, report.skipped), (1, 2, 4));
        // Files are analyzed in parallel, and a shared file completes all its tracks at once.
        assert_eq!((steps[0], *steps.last().unwrap()), ((0, 7), (7, 7)));
        assert!(steps.windows(2).all(|pair| pair[0].0 < pair[1].0 && pair[1].1 == 7));
        let bpms: Vec<f64> = db
            .prepare("SELECT bpm FROM tracks ORDER BY id")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(bpms[0], 93.5);
        assert!((bpms[1] - 120.0).abs() < 1.0);
        assert!((bpms[2] - 120.0).abs() < 1.0);
        assert_eq!(bpms[3..], [92.0, 94.0, 99.0, 77.0, 81.0]);
    }

    #[test]
    fn discovery_uses_the_library_recording_date_to_match_numbered_files() {
        let temp = tempfile::tempdir().unwrap();
        let database = temp.path().join("catalog.sqlite");
        fs::write(&database, catalog::SHIPPED_DATABASE).unwrap();
        catalog::open(&database).unwrap();
        let mut db = catalog::connect(&database).unwrap();
        let tx = db.transaction().unwrap();
        let (orchestra, track_type): (i64, i64) = tx
            .query_row(
                "SELECT primary_orchestra_id, musical_type_id FROM builtin_tracks WHERE id = -2021857",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        let mut writer = TrackWriter::default();
        let mut insert = |name, date: Option<&str>, exists| {
            let path = temp.path().join(name);
            if exists {
                fs::write(&path, []).unwrap();
            }
            writer
                .insert(
                    &tx,
                    path.to_str().unwrap(),
                    path.file_stem().unwrap().to_str().unwrap(),
                    TrackClassification {
                        orchestra: Some(orchestra),
                        singers: Vec::new(),
                        track_type: Some(track_type),
                        date: date.map(str::to_owned),
                        is_cortina: false,
                        instrumental_override: Some(true),
                    },
                    None,
                )
                .unwrap()
        };
        let available = insert("02 - Mala Junta.mp3", Some("1943-08-27"), true);
        insert("03 Mala Junta.mp3", None, true);
        insert("04 Mala Junta.mp3", Some("1952-11-29"), false);
        insert("05 Mala Junta.mp3", Some("2012"), true);
        tx.commit().unwrap();

        let (catalog, settings) = catalog::open(&database).unwrap();
        let matches: Vec<_> = matching_music_versions(&settings, &catalog)
            .unwrap()
            .map(|(recording, track, _)| (recording, track))
            .collect();
        assert_eq!(matches, [(-2021857, available)]);
    }

    #[test]
    fn scan_ignores_identical_copies_even_when_the_original_is_missing() {
        let temp = tempfile::tempdir().unwrap();
        let database = temp.path().join("catalog.sqlite");
        fs::write(&database, catalog::SHIPPED_DATABASE).unwrap();
        let (_, settings) = catalog::open(&database).unwrap();
        let music = temp.path().join("Music");
        fs::create_dir_all(music.join("Z")).unwrap();
        let original = music.join("Z/Tango.mp3");
        let copy = music.join("Z/Version.mp3");
        fs::write(&original, b"recording A").unwrap();
        fs::copy(&original, &copy).unwrap();
        let run = || scan(&database, &music, Language::English).unwrap();
        let first = run();
        assert_eq!((first.added, first.duplicates), (1, 1));
        let db = &settings.db;
        let track = || db.query_row("SELECT id, file_path FROM tracks ORDER BY id LIMIT 1", [],
            |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))).unwrap();
        let before = track();
        assert_eq!(Path::new(&before.1), original.canonicalize().unwrap());
        db.execute_batch("DELETE FROM audio_fingerprints").unwrap();
        fs::copy(&original, music.join("A.mp3")).unwrap();
        let restored = temp.path().join("restored.wav");
        fs::write(&restored, b"restoration").unwrap();
        db.execute("UPDATE tracks SET restored_file_path = ?1", [restored.to_str()]).unwrap();
        fs::copy(&restored, music.join("B.wav")).unwrap();
        // Same name and size as the original, but a different recording.
        fs::write(music.join("Tango.mp3"), b"recording B").unwrap();
        fs::write(music.join("Empty.mp3"), []).unwrap();
        let second = run();
        assert_eq!((second.added, second.existing, second.duplicates, second.skipped), (1, 1, 3, 1));
        fs::remove_file(original).unwrap();
        let again = run();
        assert_eq!((again.added, again.existing, again.duplicates), (0, 1, 3));
        assert_eq!(track(), before);
        assert_eq!(db.query_row("SELECT count(*) FROM tracks", [], |row| row.get::<_, i64>(0)).unwrap(), 2);
    }

    #[test]
    fn imports_a_library_and_only_marks_unambiguous_catalog_recordings() {
        let temp = tempfile::tempdir().unwrap();
        let database = temp.path().join("catalog.sqlite");
        fs::write(&database, include_bytes!("../tandalibredb.sqlite")).unwrap();
        let (mut before, settings) = catalog::open(&database).unwrap();
        let db = catalog::connect(&database).unwrap();
        db.execute(
            "UPDATE builtin_tracks SET file_path = ?1 WHERE id = -2015203",
            [r"Z:\Catalog\Référence disque.flac"],
        )
        .unwrap();

        let music = temp.path().join("Music");
        let album = music.join("Vals/D’Arienzo Collection");
        fs::create_dir_all(&album).unwrap();
        for path in [
            album.join("La Cumparsita.mp3"),
            music.join("Biagi - Tu melodia - Vals.ogg"),
            music.join("reference_disque.M4A"),
            music.join("Inconnu.aiff"),
            music.join("cover.png"),
        ] {
            fs::write(&path, path.file_name().unwrap().as_encoded_bytes()).unwrap();
        }
        write_click_track(fs::File::create(album.join("01 - La Cumparsita (1943).wav")).unwrap());

        let report = scan(&database, &music, Language::English).unwrap();
        assert_eq!(
            (report.added, report.existing, report.marked_local),
            (5, 0, 3)
        );
        let marked: Vec<i64> = db
            .prepare("SELECT id FROM builtin_tracks WHERE is_local = 1 ORDER BY id")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(marked, [-2024145, -2015203, -2015037]);
        settings.refresh_local_tracks(&mut before).unwrap();
        assert!(before
            .tracks
            .iter()
            .all(|track| track.is_local == marked.contains(&track.id)));
        assert_eq!(before.music_tracks.len(), report.added);
        assert!(before.music_tracks.iter().all(|track| {
            track.is_local && track.file_path.as_ref().is_some_and(|path| path.is_file())
        }));
        let (orchestra, track_type, bpm): (i64, String, Option<f64>) = db
            .query_row(
                "SELECT primary_orchestra_id, ty.name, bpm FROM tracks t
                  JOIN musical_types ty ON ty.id = t.musical_type_id
                  WHERE t.title = 'La Cumparsita' AND t.date = '1943-11-23'
                    AND t.file_path LIKE '%01 - La Cumparsita (1943).wav'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!((orchestra, track_type.as_str()), (7, "Tango"));
        assert_eq!(bpm, None);
        let unclassified: (String, String, bool) = db
            .query_row(
                "SELECT o.name, ty.name, bpm IS NULL
                 FROM tracks t JOIN orchestras o ON o.id = t.primary_orchestra_id
                  JOIN musical_types ty ON ty.id = t.musical_type_id
                 WHERE t.title = 'Inconnu' AND t.is_local = 1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!(unclassified, ("Unknown".into(), "Tango".into(), true));
        db.execute("UPDATE tracks SET bpm = 81 WHERE title = 'Inconnu'", []).unwrap();
        scan_bpms(&database, true, |_, total| assert_eq!(total, 4)).unwrap();

        let again = scan_with_tags(&database, &music, Language::English, |_, _| {}, |_| {
            panic!("unchanged files should be cached even without a cortina folder")
        }).unwrap();
        assert_eq!(again.skipped, 0);
        assert_eq!(db.query_row("SELECT bpm FROM tracks WHERE title = 'Inconnu'", [],
            |row| row.get::<_, f64>(0)).unwrap(), 81.0);
        let bpm: f64 = db.query_row(
            "SELECT bpm FROM tracks WHERE file_path LIKE '%.wav'", [], |row| row.get(0)
        ).unwrap();
        assert!((bpm - 120.0).abs() < 1.0);
        assert_eq!((again.added, again.existing, again.marked_local), (0, 5, 0));
        let (after, _) = catalog::open(&database).unwrap();
        assert_eq!(before.orchestras.len(), after.orchestras.len());
        assert_eq!(before.tracks.len(), after.tracks.len());
    }
}
