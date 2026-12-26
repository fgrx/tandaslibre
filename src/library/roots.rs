use super::*;
use std::{fs, path::PathBuf};

pub(crate) fn cortinas(db: &Connection) -> rusqlite::Result<Option<PathBuf>> {
    if !db.table_exists(None, "settings")? {
        return Ok(None);
    }
    db.query_row(
        "SELECT value FROM settings WHERE key='cortina_directory'",
        [],
        |r| r.get::<_, String>(0).map(PathBuf::from),
    )
    .optional()
}

type Stamp = (i64, String);
pub(super) fn stamp(path: &Path) -> Option<Stamp> {
    let m = path.metadata().ok()?;
    Some((
        m.len().try_into().ok()?,
        m.modified()
            .ok()?
            .duration_since(std::time::UNIX_EPOCH)
            .ok()?
            .as_nanos()
            .to_string(),
    ))
}

pub(super) fn cache(db: &Connection) -> rusqlite::Result<HashMap<String, Stamp>> {
    db.prepare(
        "SELECT c.path,c.size,c.modified FROM scan_cache c
        JOIN version_files v ON v.file_path=c.path
        JOIN tracks t ON t.id=v.track_id AND t.is_local=1
        JOIN audio_fingerprints f ON f.path=c.path AND f.size=c.size",
    )?
    .query_map([], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?))))?
    .collect()
}

pub(crate) fn classify(db: &Connection, id: i64) -> rusqlite::Result<()> {
    db.prepare_cached(
        "UPDATE tracks SET is_cortina=1 WHERE id=?1 AND is_cortina=0
        AND NOT EXISTS(SELECT 1 FROM manual_classification WHERE track_id=?1)",
    )?
    .execute([id])?;
    Ok(())
}

#[derive(Default)]
pub(crate) struct AudioIndex {
    pub ids: HashMap<[u8; 32], i64>,
    pub paths: HashSet<PathBuf>,
    cached: HashMap<PathBuf, (Stamp, [u8; 32])>,
    updates: Vec<(PathBuf, Stamp, [u8; 32])>,
}

impl AudioIndex {
    pub fn load(db: &Connection, root: &Path) -> rusqlite::Result<Self> {
        let mut index = Self::default();
        index.cached = db
            .prepare("SELECT path,size,modified,digest FROM cortina_audio")?
            .query_map([], |r| {
                Ok((
                    PathBuf::from(r.get::<_, String>(0)?),
                    ((r.get(1)?, r.get(2)?), r.get(3)?),
                ))
            })?
            .collect::<rusqlite::Result<_>>()?;
        let rows = db
            .prepare(
                "SELECT id,file_path,is_cortina FROM tracks
            WHERE is_local AND file_path IS NOT NULL ORDER BY id",
            )?
            .query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    PathBuf::from(r.get::<_, String>(1)?),
                    r.get::<_, bool>(2)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for (id, path, cortina) in rows {
            if !cortina && !path.starts_with(root) {
                continue;
            }
            if let Some(key) = index.digest(&path) {
                index.ids.entry(key).or_insert(id);
            }
            index.paths.insert(path);
        }
        Ok(index)
    }

    pub fn digest(&mut self, path: &Path) -> Option<[u8; 32]> {
        let current = stamp(path)?;
        if let Some((saved, key)) = self.cached.get(path) {
            if *saved == current {
                return Some(*key);
            }
        }
        let key = std::panic::catch_unwind(|| audio::audio_digest(path))
            .ok()
            .flatten()
            .or_else(|| library_repair::fingerprint(path).map(|k| k.hash))?;
        if stamp(path)? != current {
            return None;
        }
        self.updates.push((path.to_owned(), current, key));
        Some(key)
    }

    pub fn save(&self, db: &Connection) -> rusqlite::Result<()> {
        if self.updates.is_empty() {
            return Ok(());
        }
        let mut insert = db.prepare("INSERT OR REPLACE INTO cortina_audio VALUES (?1,?2,?3,?4)")?;
        for (path, (size, modified), key) in &self.updates {
            insert.execute(params![path.to_str(), size, modified, key])?;
        }
        Ok(())
    }
}

pub(crate) fn outside(db: &Connection, root: &Path) -> rusqlite::Result<Vec<PathBuf>> {
    db.prepare(
        "SELECT DISTINCT file_path FROM tracks WHERE is_local AND is_cortina
        AND trim(file_path) != '' AND NOT EXISTS (SELECT 1 FROM tracks other
        WHERE other.file_path=tracks.file_path AND NOT other.is_cortina)",
    )?
    .query_map([], |r| r.get::<_, String>(0).map(PathBuf::from))?
    .filter(|p| !p.as_ref().is_ok_and(|p| p.starts_with(root)))
    .collect()
}

// Keep originals until the transaction is durable. Never replace an existing file.
pub(crate) fn migrate(
    database: &Path,
    music: &Path,
    root: &Path,
    paths: Vec<PathBuf>,
) -> Result<(), Box<dyn Error>> {
    let mut db = catalog::connect(database)?;
    let mut copies = Vec::new();
    fs::read_dir(root)?;
    for source in paths {
        if !source.is_file() || source.symlink_metadata()?.is_symlink() {
            continue;
        }
        let relative = source
            .strip_prefix(music)
            .map(Path::to_owned)
            .unwrap_or_else(|_| {
                source
                    .components()
                    .filter(|c| matches!(c, std::path::Component::Normal(_)))
                    .collect()
            });
        if relative
            .components()
            .any(|c| !matches!(c, std::path::Component::Normal(_)))
        {
            continue;
        }
        let target = root.join(relative);
        let parent = target.parent().ok_or("Invalid destination")?;
        let mut folder = root.to_owned();
        for component in parent.strip_prefix(root)? {
            folder.push(component);
            match fs::create_dir(&folder) {
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    if !folder.symlink_metadata()?.is_dir() {
                        return Err(format!("Invalid destination: {}", folder.display()).into());
                    }
                }
                result => result?,
            }
        }
        let mut temp = tempfile::NamedTempFile::new_in(parent)?;
        std::io::copy(&mut fs::File::open(&source)?, temp.as_file_mut())?;
        temp.as_file().sync_all()?;
        let key = library_repair::fingerprint(&source).ok_or("Unreadable source")?;
        if library_repair::fingerprint(temp.path()) != Some(key) {
            return Err("File changed".into());
        }
        temp.into_temp_path()
            .persist_noclobber(&target)
            .map_err(|e| format!("{}: {e}", target.display()))?;
        copies.push((source, tempfile::TempPath::try_from_path(target)?, key));
    }
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if cortinas(&tx)?.as_deref() != Some(root) {
        return Err("Folder changed".into());
    }
    for (source, target, key) in &copies {
        let old = source.to_str().ok_or("Invalid path")?;
        let new = target.to_str().ok_or("Invalid path")?;
        if tx.execute(
            "UPDATE tracks SET file_path=?2 WHERE file_path=?1 AND is_cortina",
            [old, new],
        )? == 0
        {
            return Err("Track changed".into());
        }
        tx.execute(
            "UPDATE tracks SET restored_file_path=?2 WHERE restored_file_path=?1",
            [old, new],
        )?;
        tx.execute(
            "UPDATE playlist_tracks SET broadcast_path=?2 WHERE broadcast_path=?1",
            [old, new],
        )?;
        library_repair::save_fingerprint(&tx, new, Some(*key))?;
    }
    tx.commit()?;
    for (_, target, _) in &mut copies {
        target.disable_cleanup(true);
    }
    for (source, target, key) in copies {
        if library_repair::fingerprint(&source) == Some(key)
            && library_repair::fingerprint(&target) == Some(key)
        {
            fs::remove_file(source)?;
        }
    }
    Ok(())
}
