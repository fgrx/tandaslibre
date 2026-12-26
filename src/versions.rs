use crate::catalog::{self, TrackAudio, TrackPlayback};
use rusqlite::{params, Connection, Result};
mod acoustic;
mod cleanup;
pub mod panel;
#[cfg(test)]
mod tests;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

pub fn summary(l: crate::i18n::Language, n: usize, m: usize) -> String {
    format!(
        "{} : {n} · {} : {m}",
        l.tr("New versions", "Nouvelles versions", "Nuevas versiones"),
        l.tr("To verify", "À vérifier", "Por verificar")
    )
}
pub fn backup_label(l: crate::i18n::Language) -> &'static str {
    l.tr(
        "Playing a backup version",
        "Lecture d’une version de secours",
        "Reproduciendo una versión de respaldo",
    )
}

pub fn fingerprints(db: &Connection) -> Result<HashMap<crate::library_repair::Fingerprint, i64>> {
    let mut stmt=db.prepare("SELECT f.size,f.hash,v.track_id FROM version_files v JOIN audio_fingerprints f ON f.path=v.file_path JOIN tracks t ON t.id=v.track_id WHERE NOT t.is_cortina")?;
    let rows = stmt.query_map([], |r| {
        Ok((
            crate::library_repair::Fingerprint {
                size: r.get(0)?,
                hash: r.get(1)?,
            },
            r.get(2)?,
        ))
    })?;
    rows.collect()
}

pub fn enabled(db: &Connection, key: &str) -> Result<bool> {
    db.query_row(
        "SELECT NOT EXISTS(SELECT 1 FROM settings WHERE key=? AND value='false')",
        [key],
        |r| r.get(0),
    )
}

pub fn eligible(t: &catalog::Track) -> bool {
    !t.is_cortina
        && t.file_path.is_some()
        && matches!(
            catalog::key(&t.track_type).as_str(),
            "tango" | "vals" | "milonga"
        )
}

fn timestamp(path: &Path) -> u128 {
    #[cfg(target_os = "macos")]
    if let Ok(out) = std::process::Command::new("/usr/bin/xattr")
        .args(["-p", "com.apple.quarantine"])
        .arg(path)
        .output()
    {
        if let Some(time) = std::str::from_utf8(&out.stdout)
            .ok()
            .and_then(|s| s.split(';').nth(1))
            .and_then(|hex| u128::from_str_radix(hex, 16).ok())
        {
            return time.saturating_mul(1_000_000_000);
        }
    }
    path.metadata()
        .and_then(|m| m.created().or_else(|_| m.modified()))
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |t| t.as_nanos())
}

#[derive(Default)]
pub struct Report {
    pub redirects: HashMap<i64, i64>,
    pub review: usize,
}

#[derive(PartialEq, Eq, Hash, Clone)]
struct Identity {
    title: String,
    orchestra: i64,
    kind: i64,
    date: String,
    singers: String,
    instrumental: bool,
}

// Imports never merge two existing tracks. Only enabling the switch does that.
pub fn group(db: &Connection, new: &HashMap<i64, PathBuf>, manual: bool) -> Result<Report> {
    match_tracks(db, new, manual, false)
}

fn set_grouping(db: &Connection, active: bool) -> Result<Report> {
    db.execute(
        "INSERT OR REPLACE INTO settings(key,value) VALUES('group_versions',?1)",
        [active.to_string()],
    )?;
    if active {
        match_tracks(db, &HashMap::new(), false, true)
    } else {
        Ok(Report::default())
    }
}

fn match_tracks(
    db: &Connection,
    new: &HashMap<i64, PathBuf>,
    manual: bool,
    existing: bool,
) -> Result<Report> {
    let mut report = Report::default();
    if !manual && !existing && (new.is_empty() || !enabled(db, "group_versions")?) {
        return Ok(report);
    }
    let mut catalog = HashMap::new();
    let mut groups: HashMap<(String, i64, i64), Vec<(Identity, i64, String)>> = HashMap::new();
    let mut dates = HashMap::new();
    for table in ["builtin_tracks", "tracks"] {
        let builtin = table == "builtin_tracks";
        if manual && builtin {
            continue;
        }
        let mut stmt=db.prepare(&format!("SELECT t.id,t.title,t.primary_orchestra_id,t.musical_type_id,coalesce(t.date,''),
            coalesce((SELECT group_concat(singer_id ORDER BY singer_id) FROM track_singers WHERE track_id=t.id),''),
            instrumental_override,t.file_path FROM {table} t JOIN musical_types m ON m.id=t.musical_type_id
            JOIN orchestras o ON o.id=t.primary_orchestra_id
            WHERE NOT t.is_cortina AND lower(trim(m.name)) IN ('tango','vals','milonga')
            AND lower(trim(o.name))!='unknown' AND trim(t.title)!='' AND ({builtin} OR trim(t.file_path)!='')
            ORDER BY t.id"))?;
        // Finish reading before merging. SQLite does not guarantee which rows
        // a cursor sees when its own connection writes to the source table.
        let rows = stmt
            .query_map([], |row| {
                let id: i64 = row.get(0)?;
                let singers: String = row.get(5)?;
                let key = Identity {
                    title: catalog::key(&row.get::<_, String>(1)?),
                    orchestra: row.get(2)?,
                    kind: row.get(3)?,
                    date: row.get(4)?,
                    instrumental: row.get::<_, Option<bool>>(6)?.unwrap_or(singers.is_empty()),
                    singers,
                };
                Ok((id, key, row.get::<_, Option<String>>(7)?))
            })?
            .collect::<Result<Vec<_>>>()?;
        for (id, key, path) in rows {
            if key.title.is_empty() {
                continue;
            }
            if builtin {
                *catalog.entry(key).or_insert(0usize) += 1;
                continue;
            }
            let Some(path) = path else { continue };
            let group = groups
                .entry((key.title.clone(), key.orchestra, key.kind))
                .or_default();
            let mut merged = false;
            for (previous, owner, original) in group.iter() {
                if !manual && !existing && !new.contains_key(&id) {
                    continue;
                }
                if previous.instrumental != key.instrumental
                    || (!previous.singers.is_empty()
                        && !key.singers.is_empty()
                        && previous.singers != key.singers)
                    || !(previous.date.starts_with(&key.date)
                        || key.date.starts_with(&previous.date))
                {
                    continue;
                }
                if existing && db.query_row("SELECT EXISTS(SELECT 1 FROM version_matches WHERE a=?1 AND b=?2 AND dismissed)",[*owner,id],|r|r.get::<_,bool>(0))? {
                    continue;
                }
                let catalog_count = catalog.get(&key).copied().unwrap_or_default();
                let full_local_match = catalog_count == 0
                    && key.date.len() == 10
                    && (key.instrumental || !key.singers.is_empty())
                    && group
                        .iter()
                        .filter(|(candidate, _, _)| candidate == &key)
                        .count()
                        == 1;
                if !manual
                    && *previous == key
                    && !key.date.is_empty()
                    && (catalog_count == 1 || full_local_match)
                    && (!existing
                        || (key.date.len() == 10
                            && original != &path
                            && Path::new(original).is_file()
                            && !db.query_row(
                                "SELECT EXISTS(SELECT 1 FROM audio_versions WHERE track_id=?1)",
                                [id],
                                |r| r.get::<_, bool>(0),
                            )?))
                    && compatible_duration(original, &path, full_local_match)
                {
                    merge(db, *owner, id)?;
                    if new.contains_key(owner) && original != &path {
                        let last = dates
                            .entry(*owner)
                            .or_insert_with(|| timestamp(&new[owner]));
                        let time = timestamp(&new[&id]);
                        if time >= *last {
                            favorite(db, *owner, &path)?;
                            *last = time;
                        }
                    }
                    report.redirects.insert(id, *owner);
                    merged = true;
                    break;
                }
                report.review += db
                    .prepare_cached("INSERT OR IGNORE INTO version_matches(a,b) VALUES(?1,?2)")?
                    .execute([*owner, id])?;
            }
            if !merged {
                group.push((key, id, path));
            }
        }
    }
    Ok(report)
}

fn compatible_duration(old: &str, new: &str, local_only: bool) -> bool {
    let duration = |file: &str| {
        std::panic::catch_unwind(|| crate::audio::track_duration(Path::new(file)))
            .ok()
            .flatten()
    };
    let Some(new) = duration(new) else {
        return false;
    };
    // Permit different lead-in and lead-out silences. A substantially different
    // duration needs a human decision even if the credits are identical.
    match duration(old) {
        Some(old) => old.abs_diff(new).as_secs_f64() <= if local_only { 3. } else { 12. },
        None => !local_only,
    }
}

fn snapshot(db: &Connection, owner: i64, id: i64) -> Result<()> {
    db.execute("INSERT INTO audio_versions SELECT ?1,file_path,restored_file_path,prefer_restored,original_restored,
        eq_bass,eq_mid,eq_treble,playback_speed,playback_gain_db,playback_start_ms,playback_end_ms
        FROM tracks WHERE id=?2 AND NOT is_cortina AND file_path IS NOT NULL", [owner,id])
        .and_then(|n|if n==1{Ok(())}else{Err(rusqlite::Error::QueryReturnedNoRows)})
}

fn activate(db: &Connection, id: i64, owner: i64, path: &str) -> Result<()> {
    let changed=db.execute("UPDATE tracks SET file_path=v.file_path, restored_file_path=v.restored_file_path,
        prefer_restored=v.prefer_restored,original_restored=v.original_restored,eq_bass=v.eq_bass,eq_mid=v.eq_mid,
        eq_treble=v.eq_treble,playback_speed=v.playback_speed,playback_gain_db=v.playback_gain_db,
        playback_start_ms=v.playback_start_ms,playback_end_ms=v.playback_end_ms
        FROM audio_versions v WHERE tracks.id=?1 AND v.track_id=?2 AND v.file_path=?3",params![id,owner,path])?;
    if changed != 1 {
        return Err(rusqlite::Error::QueryReturnedNoRows);
    }
    db.execute(
        "DELETE FROM audio_versions WHERE track_id=?1 AND file_path=?2",
        params![owner, path],
    )?;
    Ok(())
}

fn favorite(db: &Connection, id: i64, path: &str) -> Result<()> {
    snapshot(db, id, id)?;
    db.execute("UPDATE playlist_tracks SET broadcast_path=?2 WHERE broadcast_path IN
        (SELECT file_path FROM tracks WHERE id=?1 UNION SELECT restored_file_path FROM tracks WHERE id=?1)",params![id,path])?;
    activate(db, id, id, path)
}

// Collapse existing duplicate track records only when their recording and
// playback settings agree. Distinct paths, even with equal hashes, stay intact.
pub(crate) fn fold_shared_paths(db: &Connection) -> Result<()> {
    if !enabled(db, "group_versions")? {
        return Ok(());
    }
    let mut stmt=db.prepare(
        "SELECT a.id,b.id FROM tracks a JOIN tracks b ON a.file_path=b.file_path AND a.id<b.id
         JOIN musical_types m ON m.id=a.musical_type_id
         WHERE a.is_local AND b.is_local AND NOT a.is_cortina AND NOT b.is_cortina
         AND trim(a.file_path)<>'' AND lower(trim(m.name)) IN ('tango','vals','milonga')
         AND a.title=b.title AND a.date IS b.date AND a.primary_orchestra_id=b.primary_orchestra_id
         AND a.musical_type_id=b.musical_type_id AND a.instrumental_override IS b.instrumental_override
         AND a.restored_file_path IS b.restored_file_path AND a.prefer_restored=b.prefer_restored
         AND a.original_restored=b.original_restored
         AND (a.eq_bass,a.eq_mid,a.eq_treble,a.playback_speed,a.playback_gain_db,a.playback_start_ms,a.playback_end_ms)
          IS (b.eq_bass,b.eq_mid,b.eq_treble,b.playback_speed,b.playback_gain_db,b.playback_start_ms,b.playback_end_ms)
         AND (SELECT group_concat(singer_id ORDER BY singer_id) FROM track_singers WHERE track_id=a.id)
          IS (SELECT group_concat(singer_id ORDER BY singer_id) FROM track_singers WHERE track_id=b.id)
         AND NOT EXISTS(SELECT 1 FROM version_matches WHERE dismissed AND (a IN (a.id,b.id) OR b IN (a.id,b.id)))
         ORDER BY a.id,b.id")?;
    let pairs = stmt
        .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))?
        .collect::<Result<Vec<_>>>()?;
    let mut folded = std::collections::HashSet::new();
    for (owner, other) in pairs {
        if !folded.contains(&owner) && folded.insert(other) {
            merge(db, owner, other)?;
        }
    }
    Ok(())
}

fn merge(db: &Connection, owner: i64, other: i64) -> Result<()> {
    if owner == other {
        return Err(rusqlite::Error::InvalidQuery);
    }
    let already_linked = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM version_files v JOIN tracks t ON t.file_path=v.file_path
         WHERE v.track_id=?1 AND t.id=?2 AND (t.restored_file_path IS NULL
            OR t.restored_file_path IS v.restored_file_path))",
        [owner, other],
        |r| r.get::<_, bool>(0),
    )?;
    if !already_linked {
        snapshot(db, owner, other)?;
    }
    db.execute(
        "UPDATE audio_versions SET track_id=?1 WHERE track_id=?2",
        [owner, other],
    )?;
    db.execute(
        "INSERT INTO version_state(track_id,compared) VALUES(?1,0)
         ON CONFLICT(track_id) DO UPDATE SET compared=0",
        [owner],
    )?;
    db.execute("DELETE FROM playlist_tracks WHERE track_id IN (?1,?2) AND NOT is_system AND playlist_id IN
        (SELECT playlist_id FROM playlist_tracks WHERE track_id=?2)
        AND playlist_id IN (SELECT playlist_id FROM playlist_tracks WHERE track_id=?1)
        AND position>(SELECT min(p.position) FROM playlist_tracks p WHERE p.playlist_id=playlist_tracks.playlist_id AND p.track_id IN (?1,?2))",[owner,other])?;
    db.execute("UPDATE playlist_tracks SET track_id=?1,broadcast_path=CASE WHEN broadcast_path IN
        (SELECT file_path FROM version_files WHERE track_id=?1 UNION SELECT restored_file_path FROM version_files WHERE track_id=?1)
        THEN (SELECT file_path FROM tracks WHERE id=?1) ELSE broadcast_path END WHERE track_id=?2",[owner,other])?;
    db.execute("UPDATE playlist_tracks SET broadcast_path=(SELECT file_path FROM tracks WHERE id=?1)
        WHERE broadcast_path IN (SELECT file_path FROM tracks WHERE id=?2 UNION SELECT restored_file_path FROM tracks WHERE id=?2)",[owner,other])?;
    db.execute(
        "UPDATE tanda_tracks SET track_id=?1 WHERE track_id=?2",
        [owner, other],
    )?;
    db.execute(
        "INSERT OR IGNORE INTO track_tags SELECT ?1,tag_id FROM track_tags WHERE track_id=?2",
        [owner, other],
    )?;
    db.execute("UPDATE tracks SET rating=coalesce(max(tracks.rating,o.rating),tracks.rating,o.rating),
        play_count=tracks.play_count+o.play_count,display_color=coalesce(tracks.display_color,o.display_color),
        last_played_at=coalesce(max(tracks.last_played_at,o.last_played_at),tracks.last_played_at,o.last_played_at),
        comments=CASE WHEN tracks.comments IS o.comments THEN tracks.comments ELSE nullif(concat_ws(char(10),tracks.comments,o.comments),'') END
        FROM tracks o WHERE tracks.id=?1 AND o.id=?2",[owner,other])?;
    db.execute("DELETE FROM tracks WHERE id=?1", [other])?;
    Ok(())
}

fn split(db: &Connection, id: i64, path: &str) -> Result<()> {
    db.execute("INSERT INTO tracks(title,date,musical_type_id,rating,primary_orchestra_id,is_local,artist,genre,comments,bpm,instrumental_override)
        SELECT title,date,musical_type_id,rating,primary_orchestra_id,1,artist,genre,comments,bpm,instrumental_override FROM tracks WHERE id=?1",[id])?;
    let new = db.last_insert_rowid();
    for (table, col) in [
        ("track_orchestras", "orchestra_id"),
        ("track_singers", "singer_id"),
        ("track_tags", "tag_id"),
    ] {
        db.execute(&format!("INSERT INTO {table}(track_id,{col}) SELECT ?1,{col} FROM {table} WHERE track_id=?2"),[new,id])?;
    }
    activate(db, new, id, path)?;
    db.execute(
        "INSERT INTO version_matches VALUES(min(?1,?2),max(?1,?2),1)",
        [id, new],
    )?;
    Ok(())
}

pub fn backups(db: &Connection, id: i64) -> Result<Vec<(PathBuf, TrackPlayback)>> {
    let mut stmt=db.prepare("SELECT file_path,eq_bass,eq_mid,eq_treble,playback_speed,playback_gain_db,playback_start_ms,playback_end_ms
        FROM audio_versions LEFT JOIN version_notes ON path=file_path WHERE track_id=? ORDER BY quality DESC,file_path")?;
    let files = stmt
        .query_map([id], |r| {
            Ok((
                PathBuf::from(r.get::<_, String>(0)?),
                TrackPlayback {
                    audio: TrackAudio::read(r, 1)?,
                    start_ms: r.get(6)?,
                    end_ms: r.get(7)?,
                },
            ))
        })?
        .collect();
    files
}
pub fn fallback(db: &Connection, id: i64, path: Option<&Path>) -> Vec<(PathBuf, TrackPlayback)> {
    let owner = if id < 0 {
        db.query_row(
            "SELECT id FROM tracks WHERE file_path=?1 OR restored_file_path=?1 LIMIT 1",
            [path.and_then(Path::to_str)],
            |r| r.get(0),
        )
        .unwrap_or(id)
    } else {
        id
    };
    backups(db, owner).unwrap_or_default()
}
