//! Data-only catalogue snapshots. The local database is never an export source.
use super::{Catalog, Settings, SHIPPED_DATABASE};
use crate::{reference_data, ui, update};
use anyhow::{ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior, MAIN_DB};
use semver::Version;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Write,
    path::{Path, PathBuf},
};

const LIMIT: u64 = 64 << 20;
const VERSION_KEY: &str = "catalogue_version";
const PENDING: &str = "catalogue.pending";

#[derive(Serialize, Deserialize)]
struct Snapshot {
    schema: u32,
    kind: String,
    version: String,
    minimum: String,
    orchestras: BTreeMap<String, Orchestra>,
    tracks: BTreeMap<i64, Recording>,
    credits: String,
}

#[derive(Serialize, Deserialize)]
struct Orchestra {
    ranking: Option<i64>,
    modern: bool,
    photo: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq)]
struct Recording {
    title: String,
    date: Option<String>,
    style: String,
    orchestra: String,
    genre: Option<String>,
    instrumental: Option<bool>,
    singers: Vec<String>,
}

impl Recording {
    // Schema 1 snapshots may omit the voice on older recordings.
    fn is_instrumental(&self) -> bool {
        self.instrumental.unwrap_or(self.singers.is_empty())
    }
}

fn recordings(db: &Connection) -> Result<BTreeMap<i64, Recording>> {
    let mut tracks = BTreeMap::new();
    let voice = if super::has_track_column(db, "instrumental")? {
        "instrumental"
    } else {
        "instrumental_override"
    };
    let mut q = db.prepare(&format!(
        "SELECT t.id,t.title,t.date,m.name,o.name,t.genre,t.{voice}
        FROM builtin_tracks t JOIN orchestras o ON o.id=t.primary_orchestra_id
        JOIN musical_types m ON m.id=t.musical_type_id WHERE t.id < -1000000",
    ))?;
    let mut rows = q.query([])?;
    while let Some(row) = rows.next()? {
        tracks.insert(
            row.get(0)?,
            Recording {
                title: row.get::<_, Option<String>>(1)?.unwrap_or_default(),
                date: row.get(2)?,
                style: row.get(3)?,
                orchestra: row.get(4)?,
                genre: row.get(5)?,
                instrumental: row.get(6)?,
                singers: vec![],
            },
        );
    }
    let mut q = db.prepare(
        "SELECT link.track_id,s.name FROM track_singers link
        JOIN singers s ON s.id=link.singer_id WHERE link.track_id < -1000000 ORDER BY s.name",
    )?;
    let mut rows = q.query([])?;
    while let Some(row) = rows.next()? {
        if let Some(track) = tracks.get_mut(&row.get::<_, i64>(0)?) {
            track.singers.push(row.get(1)?);
        }
    }
    Ok(tracks)
}

fn embedded() -> Result<Connection> {
    let mut db = Connection::open_in_memory()?;
    db.deserialize_bytes(MAIN_DB, SHIPPED_DATABASE)?;
    Ok(db)
}

fn source(version: String, minimum: String) -> Result<Snapshot> {
    let db = embedded()?;
    let mut orchestras = BTreeMap::new();
    let mut q = db.prepare("SELECT id,name,ranking FROM orchestras")?;
    let mut rows = q.query([])?;
    while let Some(row) = rows.next()? {
        let id: i64 = row.get(0)?;
        let name: String = row.get(1)?;
        let photo = ui::CLASSIC_NAMED_PORTRAITS
            .iter()
            .chain(ui::MODERN_PORTRAITS)
            .find(|(n, _)| *n == name)
            .map(|(_, data)| data)
            .or_else(|| {
                ui::PORTRAITS
                    .iter()
                    .find(|(i, _)| *i == id)
                    .map(|(_, data)| data)
            });
        orchestras.insert(
            name.clone(),
            Orchestra {
                ranking: row.get(2)?,
                modern: reference_data::MODERN_ORCHESTRAS
                    .iter()
                    .any(|(n, _)| *n == name),
                photo: photo.map(|bytes| STANDARD.encode(bytes)),
            },
        );
    }
    Ok(Snapshot {
        schema: 1,
        kind: "catalogue".into(),
        version,
        minimum,
        orchestras,
        tracks: recordings(&db)?,
        credits: ui::CREDITS.into(),
    })
}

pub fn export() -> Result<()> {
    let mut args = std::env::args().skip(2);
    let version = args.next().context("Missing catalogue version")?;
    let minimum = args.next().context("Missing minimum application version")?;
    let output = args.next().context("Missing output filename")?;
    let data = source(version, minimum)?;
    data.validate()?;
    let bytes = serde_json::to_vec(&data)?;
    ensure!(bytes.len() as u64 <= LIMIT, "Catalogue too large");
    fs::File::create_new(output)?.write_all(&bytes)?;
    println!(
        "{} recordings, {} orchestras, {} bytes",
        data.tracks.len(),
        data.orchestras.len(),
        bytes.len()
    );
    Ok(())
}

impl Snapshot {
    fn validate(&self) -> Result<Version> {
        let version = Version::parse(&self.version)?;
        ensure!(
            self.kind == "catalogue"
                && self.schema == 1
                && version.pre.is_empty()
                && version.build.is_empty()
                && !self.tracks.is_empty(),
            "Invalid catalogue"
        );
        Version::parse(&self.minimum)?;
        for (id, track) in &self.tracks {
            ensure!(
                *id < -1000000
                    && !track.title.trim().is_empty()
                    && self.orchestras.contains_key(&track.orchestra),
                "Invalid recording {id}"
            );
        }
        for line in self.credits.lines() {
            let fields: Vec<_> = line.split('\t').collect();
            ensure!(
                fields.len() == 8
                    && fields[6..].iter().all(|url| url.is_empty()
                        || url.starts_with("https://")
                        || url.starts_with("http://")),
                "Invalid credit"
            );
        }
        Ok(version)
    }
}

pub fn installed(db: &Connection) -> Result<Option<Version>> {
    let value: Option<String> = db
        .query_row(
            "SELECT value FROM settings WHERE key=?1",
            [VERSION_KEY],
            |r| r.get(0),
        )
        .optional()?;
    Ok(value.map(|s| Version::parse(&s)).transpose()?)
}

fn add_references(db: &Connection, data: &Snapshot) -> Result<()> {
    let names = data
        .tracks
        .values()
        .flat_map(|t| t.singers.iter().cloned())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>();
    // Keep the ownership of a user's pre-existing singer, even on a name match.
    let mut existing = db.prepare("SELECT 1 FROM singers WHERE trim(name)=?1 COLLATE NOCASE")?;
    let mut missing = Vec::new();
    for name in names {
        if !existing.exists([&name])? {
            missing.push(name);
        }
    }
    reference_data::add_builtin_singers(db, &missing)?;
    db.execute_batch(
        "DROP TRIGGER orchestras_lock_insert; DROP TRIGGER orchestras_lock_update;
        DROP TRIGGER orchestras_lock_delete;",
    )?;
    for (name, o) in &data.orchestras {
        db.execute("INSERT INTO orchestras(name,ranking,is_modern,is_builtin)
            SELECT ?1,?2,?3,1 WHERE NOT EXISTS(SELECT 1 FROM orchestras WHERE name=?1 COLLATE NOCASE)",
            params![name,o.ranking,o.modern])?;
    }
    reference_data::install_lock_triggers(db, "orchestras")?;
    Ok(())
}

fn merge_tracks(
    db: &Connection,
    data: &Snapshot,
    previous: &BTreeMap<i64, Recording>,
) -> Result<()> {
    let current = recordings(db)?;
    for (&id, new) in &data.tracks {
        let old = previous.get(&id);
        if old == Some(new) {
            continue;
        }
        let local = current.get(&id);
        if local.is_none() && old.is_some() {
            // Legacy migrations may intentionally retain a linked take at another ID.
            continue;
        }
        if local.is_some() && old.is_none() {
            continue;
        }
        let orchestra = |name: &str| {
            db.query_row(
            "SELECT id FROM orchestras WHERE name=?1 COLLATE NOCASE ORDER BY is_builtin DESC LIMIT 1",
            [name],|r|r.get::<_,i64>(0))
        };
        let style = |name: &str| {
            db.query_row(
                "SELECT id FROM musical_types WHERE is_builtin AND name=?1",
                [name],
                |r| r.get::<_, i64>(0),
            )
        };
        if let (Some(local), Some(old)) = (local, old) {
            // Three-way merge: change only fields still equal to their last published value.
            let mut merged = local.clone();
            macro_rules! field {
                ($key:ident) => {
                    if local.$key == old.$key {
                        merged.$key = new.$key.clone();
                    }
                };
            }
            field!(title);
            field!(date);
            field!(genre);
            let update_voice = local.is_instrumental() == old.is_instrumental()
                && local.singers == old.singers;
            let instrumental = if update_voice { new.is_instrumental() } else { local.is_instrumental() };
            if !merged.title.is_empty() {
                db.execute("UPDATE builtin_tracks SET title=?2,date=?3,genre=?4,instrumental=?5 WHERE id=?1",
                    params![id,merged.title,merged.date,merged.genre,instrumental])?;
            }
            if local.style == old.style && new.style != old.style {
                db.execute(
                    "UPDATE builtin_tracks SET musical_type_id=?2 WHERE id=?1 AND NOT is_cortina",
                    params![id, style(&new.style)?],
                )?;
            }
            if local.orchestra == old.orchestra && new.orchestra != old.orchestra {
                let new_id = orchestra(&new.orchestra)?;
                db.execute(
                    "INSERT OR IGNORE INTO track_orchestras(track_id,orchestra_id) VALUES(?1,?2)",
                    params![id, new_id],
                )?;
                db.execute(
                    "UPDATE builtin_tracks SET primary_orchestra_id=?2 WHERE id=?1",
                    params![id, new_id],
                )?;
                let old_id = orchestra(&old.orchestra)?;
                if old_id != new_id {
                    db.execute(
                        "DELETE FROM track_orchestras WHERE track_id=?1 AND orchestra_id=?2",
                        params![id, old_id],
                    )?;
                }
            }
            if !update_voice || new.singers == old.singers {
                continue;
            }
            db.execute("DELETE FROM track_singers WHERE track_id=?1", [id])?;
        } else {
            let orchestra_id = orchestra(&new.orchestra)?;
            db.execute("INSERT INTO builtin_tracks(id,title,date,musical_type_id,primary_orchestra_id,genre,instrumental)
                VALUES(?1,?2,?3,?4,?5,?6,?7)",params![id,new.title,new.date,style(&new.style)?,orchestra_id,new.genre,new.is_instrumental()])?;
            db.execute(
                "INSERT INTO track_orchestras(track_id,orchestra_id) VALUES(?1,?2)",
                params![id, orchestra_id],
            )?;
        }
        if new.is_instrumental() {
            continue;
        }
        for singer in &new.singers {
            db.execute(
                "INSERT INTO track_singers(track_id,singer_id)
                VALUES(?1,(SELECT id FROM singers WHERE trim(name)=?2 COLLATE NOCASE
                ORDER BY is_builtin DESC LIMIT 1))",
                params![id, singer],
            )?;
        }
    }
    Ok(())
}

fn apply(settings: &mut Settings, data: &Snapshot) -> Result<Option<Catalog>> {
    let version = data.validate()?;
    ensure!(
        Version::parse(&data.minimum)? <= Version::parse(env!("CARGO_PKG_VERSION"))?,
        "A newer application is required"
    );
    let dir = settings
        .database_path()
        .parent()
        .context("No library directory")?
        .join("backups");
    let db = &mut settings.db;
    if installed(db)?.is_some_and(|v| v >= version) {
        return Ok(None);
    }
    fs::create_dir_all(&dir)?;
    let backup = tempfile::NamedTempFile::new_in(&dir)?;
    db.backup(MAIN_DB, backup.path(), None::<fn(_)>)?;
    backup.persist(dir.join("before-catalogue.sqlite"))?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if installed(&tx)?.is_some_and(|v| v >= version) {
        return Ok(None);
    }
    tx.execute_batch("CREATE TABLE IF NOT EXISTS catalogue_source(
        singleton INTEGER PRIMARY KEY CHECK(singleton=1), tracks BLOB NOT NULL, credits TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS catalogue_photos(name TEXT PRIMARY KEY, jpeg BLOB NOT NULL);")?;
    let previous = match tx
        .query_row(
            "SELECT tracks FROM catalogue_source WHERE singleton=1",
            [],
            |r| r.get::<_, Vec<u8>>(0),
        )
        .optional()?
    {
        Some(bytes) => serde_json::from_slice(&bytes)?,
        None => recordings(&embedded()?)?,
    };
    add_references(&tx, data)?;
    merge_tracks(&tx, data, &previous)?;
    tx.execute("DELETE FROM catalogue_photos", [])?;
    for (name, o) in &data.orchestras {
        if let Some(photo) = &o.photo {
            let jpeg = STANDARD.decode(photo)?;
            ensure!(
                jpeg.starts_with(&[0xff, 0xd8]) && jpeg.len() <= 2 << 20,
                "Invalid portrait"
            );
            tx.execute(
                "INSERT INTO catalogue_photos VALUES(?1,?2)",
                params![name, jpeg],
            )?;
        }
    }
    tx.execute(
        "INSERT OR REPLACE INTO catalogue_source VALUES(1,?1,?2)",
        params![serde_json::to_vec(&data.tracks)?, data.credits],
    )?;
    tx.execute(
        "INSERT OR REPLACE INTO settings(key,value) VALUES(?1,?2)",
        params![VERSION_KEY, data.version],
    )?;
    let catalog = super::read(&tx)?;
    tx.commit()?;
    Ok(Some(catalog))
}

pub fn artwork(db: &Connection) -> rusqlite::Result<Option<(String, Vec<(String, Vec<u8>)>)>> {
    if !db.table_exists(None, "catalogue_source")? {
        return Ok(None);
    }
    let credits = db.query_row(
        "SELECT credits FROM catalogue_source WHERE singleton=1",
        [],
        |r| r.get(0),
    )?;
    let images = db
        .prepare("SELECT name,jpeg FROM catalogue_photos")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(Some((credits, images)))
}

#[derive(Clone)]
pub struct Offer {
    pub version: Version,
    minimum: Version,
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    assets: Vec<RemoteFile>,
}

#[derive(Deserialize)]
struct RemoteFile {
    name: String,
    state: String,
}

pub fn discover(current: Option<&Version>) -> Result<Option<Offer>> {
    let response = update::agent(20)
        .get(format!(
            "https://api.github.com/repos/{}/releases?per_page=30",
            update::REPO
        ))
        .call()?
        .body_mut()
        .with_config()
        .limit(8 << 20)
        .read_to_vec()?;
    let releases: Vec<Release> = serde_json::from_slice(&response)?;
    let app = Version::parse(env!("CARGO_PKG_VERSION"))?;
    Ok(releases
        .into_iter()
        .filter_map(|release| {
            let version = Version::parse(release.tag_name.strip_prefix("catalogue-v")?).ok()?;
            if release.draft
                || !version.pre.is_empty()
                || !version.build.is_empty()
                || current.is_some_and(|v| *v >= version)
            {
                return None;
            }
            let assets = release.assets.iter().filter(|a| a.state == "uploaded");
            let name = assets
                .clone()
                .find(|a| a.name.starts_with("catalogue-") && a.name.ends_with(".json"))?;
            let minimum = Version::parse(
                name.name
                    .strip_prefix("catalogue-")?
                    .strip_suffix(".json")?,
            )
            .ok()?;
            (minimum <= app
                && assets
                    .clone()
                    .any(|a| a.name == format!("{}.minisig", name.name)))
            .then_some(Offer { version, minimum })
        })
        .max_by_key(|offer| offer.version.clone()))
}

fn decode(bytes: &[u8], signature: &[u8]) -> Result<Snapshot> {
    update::verify_catalogue(bytes, signature)?;
    let snapshot: Snapshot = serde_json::from_slice(bytes)?;
    snapshot.validate()?;
    Ok(snapshot)
}

pub fn stage(database: PathBuf, offer: Offer) -> Result<()> {
    let url = format!(
        "https://github.com/{}/releases/download/catalogue-v{}/catalogue-{}.json",
        update::REPO,
        offer.version,
        offer.minimum
    );
    let client = update::agent(180);
    let signature = client
        .get(format!("{url}.minisig"))
        .call()?
        .body_mut()
        .with_config()
        .limit(4096)
        .read_to_vec()?;
    let bytes = client
        .get(url)
        .call()?
        .body_mut()
        .with_config()
        .limit(LIMIT)
        .read_to_vec()?;
    let data = decode(&bytes, &signature)?;
    ensure!(
        data.version == offer.version.to_string() && data.minimum == offer.minimum.to_string(),
        "Mismatched catalogue release"
    );
    let folder = database.parent().context("No library directory")?;
    let mut file = tempfile::NamedTempFile::new_in(folder)?;
    file.write_all(&(signature.len() as u32).to_le_bytes())?;
    file.write_all(&signature)?;
    file.write_all(&bytes)?;
    file.as_file().sync_all()?;
    file.persist(folder.join(PENDING))?;
    Ok(())
}

fn consume(path: &Path, settings: &mut Settings) -> Result<Option<Catalog>> {
    ensure!(
        fs::metadata(path)?.len() <= LIMIT + 4100,
        "Oversized catalogue"
    );
    let file = fs::read(path)?;
    let (header, body) = file
        .split_at_checked(4)
        .context("Missing catalogue header")?;
    let size = u32::from_le_bytes(header.try_into()?) as usize;
    ensure!(size <= 4096, "Invalid signature length");
    let (signature, bytes) = body.split_at_checked(size).context("Missing signature")?;
    apply(settings, &decode(bytes, signature)?)
}

pub fn apply_pending((catalog, settings): &mut (Catalog, Settings)) {
    let path = settings.database_path().with_file_name(PENDING);
    if !path.is_file() {
        return;
    }
    match consume(&path, settings) {
        Ok(result) => {
            if let Some(new) = result {
                *catalog = new;
            }
            let _ = settings.write("catalogue_failed", "false");
            let _ = fs::remove_file(path);
        }
        Err(error) => {
            crate::diagnostics::failure("catalogue", "Could not apply catalogue", error.as_ref());
            let _ = settings.write("catalogue_failed", "true");
            let _ = fs::rename(&path, path.with_extension("failed"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_embedded_orchestra_has_a_credited_portrait() -> Result<()> {
        let data = source("2026.12.1".into(), "0.1.0".into())?;
        for (name, orchestra) in &data.orchestras {
            assert!(orchestra.photo.is_some(), "Missing portrait: {name}");
            assert!(
                data.credits
                    .lines()
                    .any(|line| line.split('\t').nth(1) == Some(name.as_str())),
                "Missing portrait credit: {name}"
            );
        }
        Ok(())
    }

    #[test]
    fn catalogue_update_merges_fields_preserves_personal_links_and_rolls_back() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("library.sqlite");
        fs::write(&path, SHIPPED_DATABASE)?;
        let (_, mut settings) = super::super::open(&path).map_err(|e| anyhow::anyhow!("{e}"))?;
        let pending = temp.path().join(PENDING);
        fs::write(&pending, b"\x04\x00\x00\x00bads{}")?;
        assert!(consume(&pending, &mut settings).is_err());
        assert!(installed(&settings.db)?.is_none());
        let mut data = source("2026.12.1".into(), "0.1.0".into())?;
        let id = *data.tracks.keys().next().unwrap();
        settings.set_liked(id, true)?;
        let record = data.tracks.get_mut(&id).unwrap();
        record.title = "Revised title".into();
        record.date = Some("1942-06-07".into());
        record.singers = vec!["Test singer".into()];
        record.instrumental = Some(false);
        let mut addition = record.clone();
        addition.orchestra = "Test orchestra".into();
        data.orchestras.insert(
            addition.orchestra.clone(),
            Orchestra {
                modern: true,
                ranking: None,
                photo: None,
            },
        );
        data.tracks.insert(-3999999, addition);
        settings.db.execute(
            "INSERT INTO singers(name,is_builtin) VALUES('Test singer',0)",
            [],
        )?;
        settings.db.execute("UPDATE builtin_tracks SET title='Personal title',rating=5,bpm=120,play_count=17,file_path='/music/a.wav' WHERE id=?1",[id])?;
        let bytes = serde_json::to_vec(&data)?;
        assert!(bytes.len() as u64 <= LIMIT);
        let mut data: Snapshot = serde_json::from_slice(&bytes)?;
        assert!(apply(&mut settings, &data)?.unwrap().liked_tracks.contains(&id));
        assert!(settings.db.query_row("SELECT title='Personal title' AND rating=5 AND bpm=120 AND play_count=17 AND file_path='/music/a.wav' AND date='1942-06-07' FROM builtin_tracks WHERE id=?1",[id],|r|r.get::<_,bool>(0))?);
        assert!(settings.db.query_row("SELECT count(*)=1 FROM track_singers t JOIN singers s ON s.id=t.singer_id WHERE t.track_id=-3999999 AND s.name='Test singer' AND NOT s.is_builtin",[],|r|r.get::<_,bool>(0))?);
        let (credits, pictures) = artwork(&settings.db)?.unwrap();
        assert_eq!(credits, ui::CREDITS);
        assert!(!pictures.is_empty());
        assert!(apply(&mut settings, &data)?.is_none());
        let backup = Connection::open(temp.path().join("backups/before-catalogue.sqlite"))?;
        assert!(installed(&backup)?.is_none());
        drop(backup);
        data.version = "2026.12.2".into();
        data.tracks.get_mut(&id).unwrap().date = Some("1943".into());
        data.orchestras.values_mut().next().unwrap().photo = Some("invalid".into());
        assert!(apply(&mut settings, &data).is_err());
        assert_eq!(installed(&settings.db)?.unwrap().to_string(), "2026.12.1");
        assert_eq!(
            settings
                .db
                .query_row("SELECT date FROM builtin_tracks WHERE id=?1", [id], |r| {
                    r.get::<_, String>(0)
                })?,
            "1942-06-07"
        );
        data.orchestras.values_mut().next().unwrap().photo = None;
        assert!(apply(&mut settings, &data)?.is_some());
        assert_eq!(
            settings
                .db
                .query_row("SELECT date FROM builtin_tracks WHERE id=?1", [id], |r| {
                    r.get::<_, String>(0)
                })?,
            "1943"
        );
        data.version = "2026.12.1".into();
        assert!(apply(&mut settings, &data)?.is_none());
        assert!(!settings
            .db
            .prepare("PRAGMA foreign_key_check")?
            .exists([])?);
        data.version = "2026.12.3".into();
        data.minimum = "9999.0.0".into();
        assert!(apply(&mut settings, &data).is_err());
        Ok(())
    }
}
