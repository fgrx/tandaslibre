use crate::audio;
use rusqlite::{params, Connection, TransactionBehavior};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
    time::SystemTime,
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[derive(Clone, PartialEq)]
pub struct Item {
    pub id: i64,
    pub path: String,
    pub keep: String,
    pub promote: bool,
    pub bytes: u64,
    modified: SystemTime,
    keep_modified: SystemTime,
}

pub enum Scope {
    Bulk,
    One(i64, String),
    Others(i64, String),
}

// Only regular, independently owned files. A restoration is a pair and
// must first be managed in the restoration editor.
pub fn plan(db: &Connection, scope: &Scope) -> Result<Vec<Item>> {
    let (track, remove, keep_favorite) = match scope {
        Scope::Bulk => (None, None, None),
        Scope::One(id, path) => (Some(*id), Some(path.as_str()), None),
        Scope::Others(id, favorite) => (Some(*id), None, Some(favorite.as_str())),
    };
    // Resolve aliases once instead of looking up every file in every table
    // for every deletion. A symlink in another playlist can share the target.
    let mut owned = HashMap::new();
    let mut protected = HashSet::new();
    let mut refs=db.prepare("SELECT file_path,0 FROM version_files
        UNION ALL SELECT restored_file_path,1 FROM version_files WHERE restored_file_path IS NOT NULL
        UNION ALL SELECT file_path,1 FROM builtin_tracks WHERE file_path IS NOT NULL
        UNION ALL SELECT restored_file_path,1 FROM builtin_tracks WHERE restored_file_path IS NOT NULL
        UNION ALL SELECT broadcast_path,1 FROM playlist_tracks WHERE broadcast_path IS NOT NULL AND (?1 IS NULL OR track_id<>?1)")?;
    for r in refs.query_map([track], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, bool>(1)?))
    })? {
        let (file, guard) = r?;
        let path = Path::new(&file);
        if !path.is_absolute() {
            continue;
        }
        if let Ok(key) = path.canonicalize() {
            if guard {
                protected.insert(key);
            } else {
                *owned.entry(key).or_insert(0usize) += 1;
            }
        }
    }
    let mut stmt = db.prepare(
        "SELECT t.id,t.file_path,v.file_path FROM tracks t
        JOIN musical_types m ON m.id=t.musical_type_id JOIN audio_versions v ON v.track_id=t.id
        LEFT JOIN version_state s ON s.track_id=t.id
        LEFT JOIN version_notes n ON n.path=v.file_path
        WHERE NOT t.is_cortina AND lower(trim(m.name)) IN ('tango','vals','milonga')
        AND ((?1 IS NULL AND s.compared AND v.restored_file_path IS NULL)
          OR (t.id=?1 AND t.file_path=?3 AND v.file_path<>?3 AND v.restored_file_path IS NULL)
          OR (t.id=?1 AND ((t.file_path=?2 AND t.restored_file_path IS NULL)
            OR (v.file_path=?2 AND v.restored_file_path IS NULL))))
        ORDER BY t.id,CASE WHEN ?3 IS NULL THEN n.quality END DESC,v.file_path",
    )?;
    let mut items = Vec::new();
    let mut rows = stmt.query(params![track, remove, keep_favorite])?;
    while let Some(row) = rows.next()? {
        let id = row.get(0)?;
        let favorite: String = row.get(1)?;
        let promote = remove.is_some_and(|path| favorite == path);
        let (path, keep): (String, String) = if promote {
            (favorite, row.get(2)?)
        } else {
            (row.get(2)?, favorite)
        };
        let Ok(meta) = Path::new(&path).symlink_metadata() else {
            continue;
        };
        if !meta.is_file()
            || !Path::new(&path).is_absolute()
            || audio::track_duration(Path::new(&keep)).is_none()
            || same_file::is_same_file(&path, &keep).unwrap_or(true)
        {
            continue;
        }
        let key = Path::new(&path).canonicalize()?;
        if owned.get(&key) == Some(&1) && !protected.contains(&key) {
            let keep_modified = Path::new(&keep).metadata()?.modified()?;
            items.push(Item {
                id,
                path,
                keep,
                promote,
                bytes: meta.len(),
                modified: meta.modified()?,
                keep_modified,
            });
            if remove.is_some() {
                break;
            }
        }
    }
    Ok(items)
}

pub fn run(db: &mut Connection, items: &[Item], scope: &Scope) -> Result<()> {
    let context = trash::TrashContext::new();
    #[cfg(target_os = "macos")]
    let context = {
        use trash::macos::{DeleteMethod, TrashContextExtMacos};
        let mut context = context;
        context.set_delete_method(DeleteMethod::NsFileManager);
        context
    };
    run_with(db, items, scope, |path| Ok(context.delete(path)?))
}

pub(super) fn run_with(
    db: &mut Connection,
    items: &[Item],
    scope: &Scope,
    mut trash: impl FnMut(&Path) -> Result<()>,
) -> Result<()> {
    let mut karaoke = crate::karaoke::Removal::open(db)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if items.is_empty() || plan(&tx, scope)? != items {
        return Err("Audio selection changed".into());
    }
    tx.execute_batch(
        "DROP TABLE IF EXISTS temp.pending_versions;
        CREATE TEMP TABLE pending_versions AS SELECT * FROM audio_versions WHERE 0",
    )?;
    for i in items {
        if i.promote {
            super::favorite(&tx, i.id, &i.keep)?;
        }
        tx.execute(
            "UPDATE playlist_tracks SET broadcast_path=?3 WHERE track_id=?1 AND broadcast_path=?2",
            params![i.id, i.path, i.keep],
        )?;
        tx.execute("INSERT INTO pending_versions SELECT * FROM audio_versions WHERE track_id=?1 AND file_path=?2",params![i.id,i.path])?;
        if tx.execute(
            "DELETE FROM audio_versions WHERE track_id=?1 AND file_path=?2",
            params![i.id, i.path],
        )? != 1
        {
            return Err("Audio selection changed".into());
        }
        tx.execute("DELETE FROM scan_cache WHERE path=?1", [&i.path])?;
    }
    // Never touch the filesystem if the database rejects a change.
    tx.commit()?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let mut failures = Vec::new();
    for item in items {
        let path = Path::new(&item.path);
        let safe=tx.query_row("SELECT EXISTS(SELECT 1 FROM tracks WHERE id=?1 AND file_path=?2)
            AND NOT EXISTS(SELECT 1 FROM version_files WHERE file_path=?3 OR restored_file_path=?3)",
            params![item.id,item.keep,item.path],|r|r.get::<_,bool>(0))?;
        if !safe
            || Path::new(&item.keep)
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                != Some(item.keep_modified)
            || !path.symlink_metadata().is_ok_and(|m| {
                m.is_file() && m.len() == item.bytes && m.modified().ok() == Some(item.modified)
            })
            || trash(path).is_err()
        {
            failures.push(item.path.clone());
            if safe {
                tx.execute(
                    "INSERT INTO audio_versions SELECT * FROM pending_versions WHERE file_path=?1",
                    [&item.path],
                )?;
                if item.promote && path.is_file() {
                    super::favorite(&tx, item.id, &item.path)?;
                }
            }
        } else {
            if let Err(e) = karaoke.after_delete(&tx, path, &mut trash) {
                failures.push(e.to_string());
            }
            tx.execute("DELETE FROM version_notes WHERE path=?1", [&item.path])?;
            tx.execute("DELETE FROM audio_fingerprints WHERE path=?1", [&item.path])?;
        }
    }
    tx.execute("DROP TABLE temp.pending_versions", [])?;
    tx.commit()?;
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("\n").into())
    }
}
