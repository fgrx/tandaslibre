use crate::appearance::{Button, IconButton};
use crate::{
    catalog::Settings,
    restoration::{
        models::{self, Model},
        speech::{Cue, Output, Speech},
    },
    track_edit::lyrics,
    ui::{self, App},
};
use anyhow::{ensure, Context, Result};
use rune::{col, row, El, TextEdit, Tx};
use rune_kit::{Checkbox, Dialog, Kit, Switch, TextInput};
use rusqlite::{params, Connection, OptionalExtension};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    fs,
    path::{Path, PathBuf},
    sync::mpsc,
    time::Duration,
};

mod editor;
mod removal;
mod views;
pub(crate) use removal::Removal;
pub(crate) use views::{broadcast_control, controls, dialog, status, voice_slider};

const SUFFIX: &str = " - karaoke version.mp3";
const FLAC_SUFFIX: &str = " - karaoke version.flac";
const LEGACY_SUFFIX: &str = " - no_voice_version.flac";
const SUFFIXES: [&str; 3] = [SUFFIX, FLAC_SUFFIX, LEGACY_SUFFIX];
pub(crate) struct Frame {
    pub before: String,
    pub focus: String,
    pub after: String,
    pub following: String,
    pub advance: f32,
    pub countdown: bool,
}
pub(crate) fn frame(cues: &[Cue], time: f64, speed: u8, l: crate::i18n::Language) -> Frame {
    // Keep the last phrase in place during short breaths, until the next one rises.
    let factor = 100. / f64::from(speed.max(1));
    let mut i = cues.partition_point(|c| c.end <= time);
    if i > 0 && cues.get(i).is_some_and(|c| time < c.start && (c.start - cues[i-1].end) * factor < 4.) {
        i -= 1;
    }
    let previous = i.checked_sub(1).map(|p| &cues[p]);
    let Some(cue) = cues.get(i) else {
        return Frame {
            before: String::new(),
            focus: l.tr("Instrumental", "Instrumental", "Instrumental").into(),
            after: String::new(),
            following: String::new(),
            advance: 0.,
            countdown: false,
        };
    };
    // Finish the movement on the beat. Deriving it from audio time also handles seeks.
    let advance = |start: f64, available: f64| {
        let duration = 0.34_f64.min(available * factor * 0.5).max(0.001);
        let t = (1. - (start - time) * factor / duration).clamp(0., 1.) as f32;
        t * t * (3. - 2. * t)
    };
    let wait = (cue.start - time) * factor;
    if wait > 0. {
        let label = if i == 0 {
            l.tr(
                "Start singing in",
                "Début du chant dans",
                "Empieza a cantar en",
            )
        } else {
            l.tr("Resume in", "Reprise dans", "Volvemos en")
        };
        return Frame {
            before: label.into(),
            focus: format!("{} s", wait.ceil()),
            after: cue.text.clone(),
            following: cues.get(i+1).map(|c| c.text.clone()).unwrap_or_default(),
            advance: advance(cue.start, cue.start - previous.map_or(0., |p| p.end)),
            countdown: true,
        };
    }
    Frame {
        before: previous.map(|c| c.text.clone()).unwrap_or_default(),
        focus: cue.text.clone(),
        after: cues.get(i + 1).map(|c| c.text.clone()).unwrap_or_default(),
        following: cues.get(i + 2).map(|c| c.text.clone()).unwrap_or_default(),
        advance: cues.get(i + 1).map_or(0., |next| advance(next.start, next.start - cue.start)),
        countdown: false,
    }
}
pub(crate) fn is_backing(p: &Path) -> bool {
    p.file_name()
        .is_some_and(|s| {
            let name = s.to_string_lossy();
            SUFFIXES.iter().any(|suffix| name.ends_with(suffix))
        })
}
fn destination(p: &Path, suffix: &str) -> PathBuf {
    let mut name = p.file_stem().unwrap_or_default().to_owned();
    name.push(suffix);
    p.with_file_name(name)
}

// Keep the vocal track out of music imports. A non-NULL level marks ownership.
pub(crate) fn vocals(backing: &Path) -> PathBuf {
    let mut name = backing.as_os_str().to_owned();
    name.push(".vocals");
    name.into()
}

pub(crate) fn voice_level(settings: &Settings, backing: &Path) -> Option<u8> {
    if !is_backing(backing) || !vocals(backing).is_file() {
        return None;
    }
    let c = Connection::open_with_flags(
        lyrics::database_path(settings.database_path()),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    ).ok()?;
    c.query_row("SELECT voice_level FROM karaoke WHERE backing=?1",
        [backing.to_str()], |row| row.get::<_, u8>(0)).ok().map(|n| n.min(100))
}

pub(crate) fn matches_original(original: &Path, backing: &Path) -> bool {
    SUFFIXES.iter().any(|suffix| backing == destination(original, suffix))
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Job {
    original: PathBuf,
    restored: Option<PathBuf>,
    #[serde(default)]
    lyrics_only: bool,
    #[serde(skip)]
    legacy: Option<&'static str>,
}
impl Job {
    fn source(&self) -> &Path {
        self.restored
            .as_deref()
            .filter(|p| p.is_file())
            .unwrap_or(&self.original)
    }
    fn output(&self) -> PathBuf {
        destination(&self.original, self.legacy.unwrap_or(SUFFIX))
    }
}

pub(crate) fn toggle_current(app: &mut App) {
    let queue = &app.audio.broadcast;
    let Some(entry) = queue.entries.iter().find(|e| Some(e.id) == queue.current() && !e.cortina) else {return};
    let (id, track) = (entry.id, entry.track);
    let path = if entry.path.as_deref().is_some_and(is_backing) {
        None
    } else {
        let Some(j) = job(app,track).filter(|j| app.karaoke.available(j) && !app.karaoke.untimed.contains(&j.original)) else {
            app.notify(app.language().tr("Karaoke unavailable","Karaoké indisponible","Karaoke no disponible"));
            return;
        };
        Some(j.output())
    };
    if let Ok((_,settings)) = &app.catalog {
        if let Err(e) = app.audio.broadcast.set_karaoke(settings,id,track,path.as_deref()) {
            app.audio.broadcast.error = Some(e.to_string());
        }
    }
}

fn job(app: &App, id: i64) -> Option<Job> {
    let t = app.catalog.as_ref().ok()?.0.find_track(id)?;
    let original = t.file_path.clone()?;
    Some(Job {
        lyrics_only: false,
        legacy: app.karaoke.legacy.get(&original).copied(),
        original,
        restored: t.version.copy.clone(),
    })
}

fn db(path: &Path) -> Result<Connection> {
    let c = Connection::open(path)?;
    c.execute_batch(
        "CREATE TABLE IF NOT EXISTS karaoke(
        backing TEXT PRIMARY KEY, original TEXT NOT NULL, cues TEXT NOT NULL, lyrics_only INTEGER NOT NULL DEFAULT 0);
        CREATE TABLE IF NOT EXISTS karaoke_queue(id INTEGER PRIMARY KEY, jobs TEXT NOT NULL)",
    )?;
    if !c.query_row("SELECT EXISTS(SELECT 1 FROM pragma_table_info('karaoke') WHERE name='lyrics_only')",[],|row|row.get::<_,bool>(0))? {
        c.execute_batch("ALTER TABLE karaoke ADD COLUMN lyrics_only INTEGER NOT NULL DEFAULT 0")?;
    }
    if !c.query_row("SELECT EXISTS(SELECT 1 FROM pragma_table_info('karaoke') WHERE name='voice_level')",[],|row|row.get::<_,bool>(0))? {
        c.execute_batch("ALTER TABLE karaoke ADD COLUMN voice_level INTEGER CHECK(voice_level BETWEEN 0 AND 100)")?;
    }
    Ok(c)
}
pub(crate) fn saved_lines(settings: &Settings, original: &Path) -> Option<Vec<String>> {
    let c = Connection::open_with_flags(
        lyrics::database_path(settings.database_path()),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .ok()?;
    let json: String = c
        .query_row(
            "SELECT cues FROM karaoke WHERE backing IN (?1,?3,?4) AND original=?2 ORDER BY backing=?1 DESC LIMIT 1",
            params![destination(original, SUFFIX).to_str(), original.to_str(),
                destination(original, FLAC_SUFFIX).to_str(), destination(original, LEGACY_SUFFIX).to_str()],
            |r| r.get(0),
        )
        .ok()?;
    let lines: Vec<Cue> = serde_json::from_str(&json).ok()?;
    (!lines.is_empty()).then(|| lines.into_iter().map(|c| c.text).collect())
}
pub(crate) fn cues(settings: &Settings, path: &Path) -> Result<Vec<Cue>> {
    let c = db(&lyrics::database_path(settings.database_path()))?;
    let json: String = c.query_row(
        "SELECT cues FROM karaoke WHERE backing=?1",
        [path.to_str()],
        |r| r.get(0),
    )?;
    Ok(serde_json::from_str(&json)?)
}
fn store(c: &Connection, j: &Job, lines: &[Cue]) -> Result<()> {
    let output = j.output();
    ensure!(
        c.execute(
            "INSERT INTO karaoke(backing,original,cues,lyrics_only) VALUES(?1,?2,?3,?4)
        ON CONFLICT(backing) DO UPDATE SET cues=excluded.cues,lyrics_only=excluded.lyrics_only
        WHERE original=excluded.original AND NOT excluded.lyrics_only",
            params![
                output.to_str(),
                j.original.to_str(),
                serde_json::to_string(lines)?,j.lyrics_only
            ]
        )? == 1,
        "File name conflict"
    );
    Ok(())
}

#[derive(Default)]
pub(crate) struct Session {
    database: PathBuf,
    known: HashSet<PathBuf>,
    levels: HashMap<PathBuf, u8>,
    legacy: HashMap<PathBuf, &'static str>,
    untimed: HashSet<PathBuf>,
    queue: VecDeque<Job>,
    worker: Option<mpsc::Receiver<Event>>,
    stage: Option<Phase>,
    done: usize,
    failures: Vec<String>,
    failure_page: usize,
    paused: bool,
    open: bool,
    pending: Option<Batch>,
    editor: Option<editor::Editor>,
    delete: Option<Job>,
    more: Option<i64>,
    refresh_lyrics: bool,
    error: Option<String>,
}
#[derive(Default)]
struct Batch {
    new: Vec<Job>,
    existing: Vec<Job>,
    missing: usize,
    recreate: bool,
}
enum Phase {
    Models,
    Separate,
    Transcribe,
}
enum Event {
    Phase(Phase),
    Finished(Result<usize>),
}

impl Session {
    pub(crate) fn idle(&self) -> bool {
        self.worker.is_none()
    }
    pub(crate) fn load(s: &Settings) -> Self {
        let database = lyrics::database_path(s.database_path());
        let mut state = Self {
            database,
            ..Self::default()
        };
        if state.database.is_file() {
            if let Err(e) = state.restore() {
                state.error = Some(e.to_string());
            }
        }
        state
    }
    fn restore(&mut self) -> Result<()> {
        let c = db(&self.database)?;
        self.read_versions(&c)?;
        for json in c
            .prepare("SELECT jobs FROM karaoke_queue WHERE id=1")?
            .query_map([], |r| r.get::<_, String>(0))?
        {
            self.queue = serde_json::from_str(&json?)?;
            for job in &mut self.queue {
                job.legacy = self.legacy.get(&job.original).copied();
            }
            self.paused = true;
        }
        Ok(())
    }
    fn read_versions(&mut self, c: &Connection) -> Result<()> {
        for path in c
            .prepare("SELECT original,cues='[]',backing,voice_level FROM karaoke WHERE NOT lyrics_only")?
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, bool>(1)?, r.get::<_, String>(2)?, r.get::<_, Option<u8>>(3)?)))?
        {
            let (path, empty, backing, level) = path?;
            if let Some(level) = level {
                self.levels.insert(PathBuf::from(&backing), level);
            }
            // Existing playlists and synchronizations refer to the exact filename.
            for suffix in [FLAC_SUFFIX, LEGACY_SUFFIX] {
                if Path::new(&backing) == destination(Path::new(&path), suffix) {
                    self.legacy.insert(path.clone().into(), suffix);
                }
            }
            if empty {
                self.untimed.insert(path.clone().into());
            }
            self.known.insert(path.into());
        }
        Ok(())
    }
    fn persist(&mut self) {
        let save = || -> Result<()> {
            db(&self.database)?.execute(
                "INSERT OR REPLACE INTO karaoke_queue VALUES(1,?1)",
                [serde_json::to_string(&self.queue.iter().filter(|j|!j.lyrics_only).collect::<Vec<_>>())?],
            )?;
            Ok(())
        };
        if let Err(e) = save() {
            self.error = Some(e.to_string());
            self.paused = true;
            self.open = true;
        }
    }
    fn queued(&self, j: &Job) -> bool {
        self.queue.iter().any(|q| q.output() == j.output())
    }
    fn available(&self, j: &Job) -> bool {
        self.has_version(&j.original)
    }

    pub(crate) fn has_version(&self, original: &Path) -> bool {
        self.known.contains(original)
            && destination(original, self.legacy.get(original).copied().unwrap_or(SUFFIX)).is_file()
    }
}

/// Run once when a lyrics view opens. Never install models, publish audio or
/// resume a paused batch from a read-only visit to the lyrics panel.
pub(crate) fn load_lyrics(app:&mut App,id:i64)->bool {
    let Some(mut j)=job(app,id) else{return false};
    let k=&mut app.karaoke;
    if k.known.contains(&j.original) || k.queued(&j) || !j.source().is_file()
        || !app.catalog.as_ref().is_ok_and(|(_,s)|s.local_ai()==Some(true))
        || !Model::Demucs.ready() || !Speech::Whisper.ready() {
        return false;
    }
    if k.queue.is_empty() {k.paused=false;}
    j.lyrics_only=true;
    k.queue.push_back(j);
    true
}

pub(crate) fn request(app: &mut App, ids: Vec<i64>) {
    let single = ids.len() == 1;
    let mut seen = HashSet::new();
    let mut batch = Batch::default();
    for id in ids {
        let Some(j) = job(app, id) else {
            batch.missing += 1;
            continue;
        };
        if !seen.insert(j.original.clone()) || app.karaoke.queue.iter().any(|q|!q.lyrics_only && q.output()==j.output()) {
            continue;
        }
        if !j.source().is_file() {
            batch.missing += 1
        } else if app.karaoke.available(&j) {
            batch.existing.push(j)
        } else {
            batch.new.push(j)
        }
    }
    let immediate = single
        && batch.new.len() == 1
        && app
            .catalog
            .as_ref()
            .is_ok_and(|(_, s)| s.local_ai() == Some(true))
        && Model::Demucs.ready()
        && Speech::Whisper.ready();
    app.karaoke.pending = Some(batch);
    app.karaoke.error = None;
    app.karaoke.open = true;
    if immediate {
        enqueue(app);
    }
}

fn enqueue(app: &mut App) {
    let Ok((_, s)) = &app.catalog else { return };
    let k = &mut app.karaoke;
    if s.local_ai() != Some(true) {
        if let Err(e) = s.set_local_ai(true) {
            k.error = Some(e.to_string());
            return;
        }
    }
    let Some(b) = k.pending.take() else { return };
    if k.queue.is_empty() {
        k.done = 0;
        k.failure_page = 0;
        k.failures.clear();
        k.paused = false
    }
    k.queue.extend(b.new);
    if b.recreate {
        k.queue.extend(b.existing)
    }
    k.persist();
}

const BACKING_FILE: &str = "instrumental.mp3";
const VOICE_FILE: &str = "vocals.mp3";

fn generate(database: &Path, j: &Job, tx: &mpsc::Sender<Event>) -> Result<usize> {
    let output = j.output();
    let parent = output.parent().context("Missing folder")?;
    let tmp = if j.lyrics_only {tempfile::tempdir()?} else {tempfile::tempdir_in(parent)?};
    let backing = tmp.path().join(BACKING_FILE);
    let voice = tmp.path().join(VOICE_FILE);
    let vocal_output = vocals(&output);
    let mut c = db(database)?;
    let target = destination(&j.original, SUFFIX);
    if output != target {
        ensure!(!target.try_exists()? && !vocals(&target).try_exists()?,
            "File already exists: {}", target.display());
    }
    // Older lyrics-only records have no audio files or playlist references.
    c.execute("UPDATE OR IGNORE karaoke SET backing=?1 WHERE original=?2 AND lyrics_only AND backing=?3",
        params![target.to_str(), j.original.to_str(), destination(&j.original, FLAC_SUFFIX).to_str()])?;
    let owned: bool = c.query_row(
        "SELECT EXISTS(SELECT 1 FROM karaoke WHERE backing=?1 AND original=?2 AND NOT lyrics_only)",
        params![output.to_str(), j.original.to_str()],
        |r| r.get(0),
    )?;
    ensure!(
        j.lyrics_only || owned || !output.try_exists()?,
        "File already exists: {}",
        output.display()
    );
    let owns_voice = owned && c.query_row("SELECT voice_level IS NOT NULL FROM karaoke WHERE backing=?1",
        [output.to_str()], |r| r.get::<_, bool>(0))?;
    ensure!(j.lyrics_only || owns_voice || !vocal_output.try_exists()?,
        "File already exists: {}", vocal_output.display());
    // Upgrading an existing karaoke must preserve manually synchronized lyrics.
    let cached: Option<String> = c.query_row("SELECT cues FROM karaoke WHERE backing=?1 AND original=?2 AND (lyrics_only OR ((voice_level IS NULL OR ?3) AND cues!='[]'))",
        params![output.to_str(),j.original.to_str(),output != target],|r|r.get(0)).optional()?;
    if j.lyrics_only {
        ensure!(!owned && Model::Demucs.ready() && Speech::Whisper.ready(),"Lyrics analysis unavailable");
        if let Some(json)=cached.as_ref(){return Ok(serde_json::from_str::<Vec<Cue>>(json)?.len())}
    }
    if !Model::Demucs.ready() {
        models::install_demucs(|_| {})?
    }
    if !Speech::Whisper.ready() {
        Speech::Whisper.install(|_| {})?
    }
    tx.send(Event::Phase(Phase::Separate))?;
    models::separate(j.source(), &backing, &voice)?;
    let mut lines = if let Some(json)=cached {
        serde_json::from_str::<Vec<Cue>>(&json)?
    }else{
        tx.send(Event::Phase(Phase::Transcribe))?;
        match Speech::karaoke(&voice)? {
            Output::Timed(cues) => cues,
            _ => Vec::new(),
        }
    };
    lines.retain(|c| c.start >= 0. && c.end > c.start && !c.text.trim().is_empty());
    if j.lyrics_only {
        if !lines.is_empty(){store(&c,j,&lines)?;}
        return Ok(lines.len())
    }
    ensure!(
        !owned || !lines.is_empty(),
        "No vocals detected; existing karaoke preserved"
    );
    publish_stems(&mut c, j, &lines, &tmp, owned, owns_voice)?;
    Ok(lines.len())
}

fn publish_stems(
    c: &mut Connection,
    j: &Job,
    lines: &[Cue],
    tmp: &tempfile::TempDir,
    owned: bool,
    owns_voice: bool,
) -> Result<()> {
    let output = j.output();
    let vocal_output = vocals(&output);
    let target = destination(&j.original, SUFFIX);
    let transaction = c.transaction()?;
    if output != target {
        ensure!(owned && transaction.execute(
            "UPDATE karaoke SET backing=?1 WHERE backing=?2 AND original=?3 AND NOT lyrics_only",
            params![target.to_str(), output.to_str(), j.original.to_str()],
        )? == 1, "Missing karaoke record");
    }
    store(&transaction, &Job { legacy: None, ..j.clone() }, lines)?;
    transaction.execute("UPDATE karaoke SET voice_level=COALESCE(voice_level,0) WHERE backing=?1",
        [target.to_str()])?;
    let target_voice = vocals(&target);
    let old = tmp.path().join("previous");
    let old_voice = tmp.path().join("previous-vocals");
    let backing = tempfile::TempPath::try_from_path(tmp.path().join(BACKING_FILE))?;
    let voice = tempfile::TempPath::try_from_path(tmp.path().join(VOICE_FILE))?;
    if owned && output.is_file() {
        fs::rename(&output, &old)?
    }
    let publish = || -> Result<()> {
        if owns_voice && vocal_output.is_file() {
            fs::rename(&vocal_output, &old_voice)?;
        }
        backing.persist_noclobber(&target)?;
        if let Err(e) = voice.persist_noclobber(&target_voice) {
            fs::remove_file(&target)?;
            return Err(e.into());
        }
        if let Err(e) = transaction.commit() {
            fs::remove_file(&target_voice)?;
            fs::remove_file(&target)?;
            return Err(e.into());
        }
        Ok(())
    };
    if let Err(e) = publish() {
        if old_voice.exists() && !vocal_output.exists() {
            fs::rename(old_voice, vocal_output)?
        }
        if old.exists() && !output.exists() {
            fs::rename(old, output)?
        }
        return Err(e);
    }
    Ok(())
}

pub(crate) fn poll(app: &mut App, tx: &mut Tx) -> bool {
    let l = app.language();
    let k = &mut app.karaoke;
    let mut changed = k.editor.as_mut().is_some_and(|e| e.poll(tx));
    if let Some(rx) = &k.worker {
        let event = match rx.try_recv() {
            Ok(event) => Some(event),
            Err(mpsc::TryRecvError::Disconnected) => {
                Some(Event::Finished(Err(anyhow::anyhow!("Worker stopped"))))
            }
            _ => None,
        };
        changed |= event.is_some();
        match event {
            Some(Event::Phase(p)) => k.stage = Some(p),
            Some(Event::Finished(result)) => {
                k.worker = None;
                k.stage = None;
                let j = k.queue.pop_front().unwrap();
                match result {
                    Ok(n) if j.lyrics_only => {
                        k.refresh_lyrics=true;
                        if n==0 {
                            k.failures.push(format!("{} · {}",j.original.file_name().unwrap_or_default().to_string_lossy(),
                                l.tr("No vocals detected","Aucun chant détecté","No se detectó voz")));
                        }
                    }
                    Ok(n) => {
                        k.refresh_lyrics = true;
                        k.done += 1;
                        k.known.insert(j.original.clone());
                        let target = destination(&j.original, SUFFIX);
                        if k.legacy.remove(&j.original).is_some() {
                            let previous = j.output();
                            if let Some(level) = k.levels.remove(&previous) {
                                k.levels.insert(target.clone(), level);
                            }
                            if let Ok((_, settings)) = &app.catalog {
                                match settings.db.execute(
                                    "UPDATE playlist_tracks SET broadcast_karaoke=?1 WHERE broadcast_karaoke=?2",
                                    params![target.to_str(), previous.to_str()],
                                ) {
                                    Ok(0) => (),
                                    Ok(_) => app.audio.broadcast.refresh(settings),
                                    Err(e) => k.error = Some(e.to_string()),
                                }
                            }
                        }
                        k.levels.entry(target).or_insert(0);
                        app.music.karaoke_versions_changed();
                        if n == 0 {
                            k.untimed.insert(j.original.clone());
                        } else {
                            k.untimed.remove(&j.original);
                        }
                        if n == 0 {
                            k.failures.push(format!(
                                "{} · {}",
                                j.original.display(),
                                l.tr(
                                    "No vocals detected. Add timed lyrics.",
                                    "Aucun chant détecté. Ajoute des phrases minutées.",
                                    "Sin voz detectada. Añade frases."
                                )
                            ))
                        }
                    }
                    Err(e) => {
                        k.failures.push(format!("{} · {e:#}", j.original.display()));
                        if !Model::Demucs.ready() || !Speech::Whisper.ready() {
                            k.paused = true
                        }
                    }
                }
                k.persist();
                if k.queue.is_empty()
                    && k.failures.is_empty()
                    && k.error.is_none()
                    && k.pending.is_none()
                    && k.editor.is_none()
                    && k.delete.is_none()
                {
                    k.open = false;
                    k.done = 0;
                    k.paused = false;
                }
            }
            None => {}
        }
    }
    if k.worker.is_none()
        && !k.queue.is_empty()
        && !k.paused
        && app
            .catalog
            .as_ref()
            .is_ok_and(|(_, s)| s.local_ai() == Some(true))
    {
        if let Some(j) = k.queue.front().cloned() {
            let (send, recv) = mpsc::channel();
            let database = k.database.clone();
            k.worker = Some(recv);
            k.stage = Some(Phase::Models);
            std::thread::spawn(move || {
                let result = generate(&database, &j, &send);
                let _ = send.send(Event::Finished(result));
            });
            changed = true;
        }
    }
    if k.worker.is_some() {
        tx.wake_after(Duration::from_millis(250))
    }
    if std::mem::take(&mut k.refresh_lyrics) {
        lyrics::refresh_karaoke(app);
        changed = true;
    }
    changed
}

#[cfg(test)]
pub(crate) fn seed_version(settings: &Settings, original: &Path, flac: bool) -> (PathBuf, PathBuf) {
    let j = Job {
        original: original.to_owned(),
        restored: None,
        lyrics_only: false,
        legacy: flac.then_some(FLAC_SUFFIX),
    };
    let c = db(&lyrics::database_path(settings.database_path())).unwrap();
    store(&c, &j, &[]).unwrap();
    let path = j.output();
    c.execute("UPDATE karaoke SET voice_level=20 WHERE backing=?1", [path.to_str()]).unwrap();
    let voice = vocals(&path);
    fs::write(&path, b"backing").unwrap();
    fs::write(&voice, b"vocals").unwrap();
    (path, voice)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{catalog, i18n::Language};
    fn sample() -> Vec<Cue> {
        vec![
            Cue {
                start: 10.,
                end: 14.,
                text: "Uno".into(),
            },
            Cue {
                start: 20.,
                end: 25.,
                text: "Dos".into(),
            },
        ]
    }

    #[test]
    #[ignore = "Uses installed local models and a full vocal track in KARAOKE_TEST_AUDIO"]
    fn vocal_recording_smoke() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let source = PathBuf::from(std::env::var("KARAOKE_TEST_AUDIO")?);
        let original = dir.path().join(source.file_name().unwrap());
        fs::copy(source, &original)?;
        let j = Job {
            original,
            restored: None,
            legacy: None,
            lyrics_only: false,
        };
        let (tx, _rx) = mpsc::channel();
        let database = dir.path().join("lyrics.sqlite");
        let n = generate(&database, &j, &tx)?;
        let json: String =
            db(&database)?.query_row("SELECT cues FROM karaoke", [], |row| row.get(0))?;
        let lines: Vec<Cue> = serde_json::from_str(&json)?;
        assert_eq!(n, lines.len());
        assert!(lines.windows(2).all(|p| p[0].end <= p[1].start));
        assert!(n > 0 && j.output().metadata()?.len() > 0);
        assert!(vocals(&j.output()).metadata()?.len() > 0);
        eprintln!("{n} phrases, first start {:.2}s", lines[0].start);
        Ok(())
    }

    #[test]
    fn countdown_follows_audio_clock_and_seeks() {
        let c = sample();
        let l = Language::default();
        assert_eq!(frame(&c, 7.2, 100, l).focus, "3 s");
        assert_eq!(frame(&c, 7.2, 100, l).after, "Uno");
        assert_eq!(frame(&c, 10., 100, l).focus, "Uno");
        assert_eq!(frame(&c, 14., 120, l).focus, "5 s");
        assert_eq!(frame(&c, 20., 100, l).before, "Uno");
        assert_eq!(frame(&c, 20., 100, l).focus, "Dos");
        assert_eq!(frame(&c, 9.9, 100, l).focus, "1 s");
        assert_eq!(frame(&c, 25., 100, l).after, "");
    }

    #[test]
    fn phrases_rise_before_the_beat_even_across_short_breaths() {
        let mut cues = sample();
        cues[1].start = 14.5;
        let l = Language::default();
        for speed in [80, 100, 120] {
            let mid = 14.5 - 0.17 * f64::from(speed) / 100.;
            let f = frame(&cues, mid, speed, l);
            assert_eq!(f.focus, "Uno");
            assert_eq!(f.after, "Dos");
            assert!((f.advance - 0.5).abs() < 0.001);
            assert_eq!(frame(&cues, 14.5, speed, l).focus, "Dos");
            assert_eq!(frame(&cues, 12., speed, l).advance, 0.);
        }
    }

    #[test]
    #[ignore="Uses installed karaoke models and a full vocal track in KARAOKE_TEST_AUDIO"]
    fn lyrics_open_automatically_without_publishing_audio()->Result<()> {
        let dir=tempfile::tempdir()?;
        let path=dir.path().join("catalog.sqlite");
        catalog::seed_user_tracks(&path,&[-2005925]).unwrap();
        let (_,s)=catalog::open(&path).unwrap();
        s.set_local_ai(true)?;
        let source=PathBuf::from(std::env::var("KARAOKE_TEST_AUDIO")?);
        let original=dir.path().join(source.file_name().unwrap());
        fs::copy(source,&original)?;
        s.db.execute("UPDATE tracks SET is_local=1,file_path=?1 WHERE id=-2005925",[original.to_str()])?;
        let mut rt=rune::App::new(ui::spec()).init(move||App::new(catalog::open(&path)))
            .headless_runtime((900.,700.),rune::Env::default());
        crate::track_edit::open(&mut rt.state,-2005925);
        rt.frame(0.);
        let (x,y)=rt.find("track-tab-lyrics").unwrap();
        rt.pointer_down(x,y);
        rt.pointer_up(x,y);
        rt.frame(0.3);
        assert!(rt.find("karaoke-lyrics-loading").is_some());
        assert!(!rt.state.karaoke.open);
        assert!(!load_lyrics(&mut rt.state,-2005925));
        let rx=rt.state.karaoke.worker.take().unwrap();
        let (tx,finished)=mpsc::channel();
        loop {
            if let Event::Finished(result)=rx.recv_timeout(Duration::from_secs(300))? {
                let n=result?;
                assert!(n>0);
                tx.send(Event::Finished(Ok(n)))?;
                break;
            }
        }
        rt.state.karaoke.worker=Some(finished);
        rt.frame(0.3);
        let lines=saved_lines(&s,&original).unwrap();
        assert!(rt.elements().iter().any(|e|e.text.as_ref()==lines.first()));
        assert!(!destination(&original,SUFFIX).exists());
        assert!(!Session::load(&s).known.contains(&original));
        assert!(rt.find("create-karaoke").is_some());
        Ok(())
    }

    #[test]
    fn private_cues_queue_and_source_selection() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let catalog = dir.path().join("catalog.sqlite");
        catalog::seed_user_tracks(&catalog, &[1]).unwrap();
        let (_, s) = catalog::open(&catalog).unwrap();
        let original = dir.path().join("Tango.1945.mp3");
        let restored = dir.path().join("repaired.wav");
        fs::write(&original, [])?;
        let j = Job {
            original: original.clone(),
            restored: Some(restored.clone()),
            legacy: None,
            lyrics_only: false,
        };
        assert_eq!(j.source(), original);
        fs::write(&restored, [])?;
        assert_eq!(j.source(), restored);
        assert_eq!(
            j.output(),
            dir.path().join("Tango.1945 - karaoke version.mp3")
        );
        assert!(!crate::audio::is_audio(&j.output()));
        let mut k = Session::load(&s);
        let c = db(&k.database)?;
        let automatic=Job{lyrics_only:true,..j.clone()};
        store(&c, &automatic, &sample())?;
        assert_eq!(saved_lines(&s,&original).unwrap(),["Uno","Dos"]);
        assert!(!Session::load(&s).known.contains(&original));
        assert!(!j.output().exists());
        store(&c, &j, &sample())?;
        assert!(store(&c,&automatic,&[]).is_err());
        let other = Job {
            original: original.with_extension("wav"),
            restored: None,
            legacy: None,
            lyrics_only: false,
        };
        assert!(store(&c, &other, &[]).is_err());
        k.queue.push_back(j.clone());
        k.persist();
        let k = Session::load(&s);
        assert!(k.paused && k.queued(&j));
        assert!(!k.has_version(&original));
        fs::write(j.output(), [])?;
        assert!(k.has_version(&original));
        assert_eq!(cues(&s, &j.output())?[1].text, "Dos");
        let old = Job {
            original: dir.path().join("Viejo.wav"),
            restored: None,
            legacy: Some(LEGACY_SUFFIX),
            lyrics_only: false,
        };
        fs::write(old.output(), [])?;
        store(&c, &old, &sample())?;
        assert!(Session::load(&s).legacy.contains_key(&old.original));
        assert!(Session::load(&s).has_version(&old.original));
        assert!(matches_original(&old.original, &old.output()));
        assert!(is_backing(&old.output()));
        assert_eq!(saved_lines(&s, &old.original).unwrap(), ["Uno", "Dos"]);
        assert!(!s.db.table_exists(None, "karaoke")?);
        Ok(())
    }

    #[test]
    fn recreate_flac_preserves_cues_and_gain_and_rolls_back_on_collision() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("catalog.sqlite");
        catalog::seed_user_tracks(&path, &[1]).unwrap();
        let (_, settings) = catalog::open(&path).unwrap();
        let mut c = db(&lyrics::database_path(&path))?;
        let j = Job {
            original: dir.path().join("Tango.wav"),
            restored: None,
            legacy: Some(FLAC_SUFFIX),
            lyrics_only: false,
        };
        store(&c, &j, &sample())?;
        c.execute("UPDATE karaoke SET voice_level=40", [])?;
        fs::write(j.output(), b"old")?;
        fs::write(vocals(&j.output()), b"old voice")?;
        assert!(Session::load(&settings).has_version(&j.original));
        let target = destination(&j.original, SUFFIX);
        let recreate = || -> Result<tempfile::TempDir> {
            let tmp = tempfile::tempdir_in(dir.path())?;
            fs::write(tmp.path().join(BACKING_FILE), b"new")?;
            fs::write(tmp.path().join(VOICE_FILE), b"new voice")?;
            Ok(tmp)
        };
        fs::write(vocals(&target), b"unrelated")?;
        assert!(publish_stems(&mut c, &j, &sample(), &recreate()?, true, true).is_err());
        assert_eq!(fs::read(vocals(&target))?, b"unrelated");
        assert!(!target.exists());
        assert_eq!(fs::read(j.output())?, b"old");
        assert_eq!(fs::read(vocals(&j.output()))?, b"old voice");
        assert_eq!(voice_level(&settings, &j.output()), Some(40));
        fs::remove_file(vocals(&target))?;
        publish_stems(&mut c, &j, &sample(), &recreate()?, true, true)?;
        assert!(!j.output().exists() && !vocals(&j.output()).exists());
        assert_eq!(fs::read(&target)?, b"new");
        assert_eq!(fs::read(vocals(&target))?, b"new voice");
        assert_eq!(voice_level(&settings, &target), Some(40));
        assert_eq!(cues(&settings, &target)?[1].start, 20.);
        assert!(Session::load(&settings).has_version(&j.original));
        Ok(())
    }

    #[test]
    fn karaoke_playlist_stays_available_after_deletion() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("catalog.sqlite");
        catalog::seed_user_tracks(&path, &[-2005925, 1]).unwrap();
        let (_, mut settings) = catalog::open(&path).unwrap();
        settings.set_language(Language::English)?;
        settings.db.execute("UPDATE tracks SET is_local=1 WHERE id=1", [])?;
        let original = dir.path().join("Bal.wav");
        fs::write(&original, [])?;
        settings.db.execute(
            "UPDATE tracks SET is_local=1,file_path=?1 WHERE id=-2005925",
            [original.to_str()],
        )?;
        let mut rt = rune::App::new(ui::spec())
            .init(move || App::new(catalog::open(&path)))
            .headless_runtime((1080., 740.), rune::Env::default());
        rt.frame(0.);
        let click = |rt: &mut rune::Runtime<App>, key| {
            let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.3);
        };
        click(&mut rt, "t-music");
        assert!(rt.find("music-karaoke-filter").is_none());

        let job = job(&rt.state, -2005925).unwrap();
        let (send, receive) = mpsc::channel();
        rt.state.karaoke.worker = Some(receive);
        rt.state.karaoke.queue.push_back(job.clone());
        fs::write(job.output(), [])?;
        let vocal_path = vocals(&job.output());
        fs::write(&vocal_path, [])?;
        store(&db(&rt.state.karaoke.database)?, &job, &sample())?;
        db(&rt.state.karaoke.database)?.execute("UPDATE karaoke SET voice_level=0", [])?;
        send.send(Event::Finished(Ok(2)))?;
        rt.frame(0.3);
        click(&mut rt, "smart-0");
        click(&mut rt, "smart-Karaoke");
        assert!(rt.find("music-select-track-0").is_some());

        rt.update(|app, _| {
            app.karaoke.delete = Some(job);
            app.karaoke.open = true;
        });
        rt.frame(0.3);
        let [x, y, w, h] = rt
            .elements()
            .iter()
            .find(|el| el.text.as_deref() == Some("Delete audio and timing"))
            .unwrap()
            .rect;
        rt.pointer_down(x + w / 2., y + h / 2.);
        rt.pointer_up(x + w / 2., y + h / 2.);
        rt.frame(0.3);
        assert!(rt.find("smart-Karaoke").is_some());
        assert!(!vocal_path.exists());
        assert!(rt.find("music-select-track-0").is_none());
        click(&mut rt, "music-all-tracks");
        assert!(rt.find("music-select-track-0").is_some());
        Ok(())
    }

    #[test]
    fn track_settings_open_confirmation_and_editor() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("catalog.sqlite");
        catalog::seed_user_tracks(&path, &[-2005925]).unwrap();
        let (_, mut s) = catalog::open(&path).unwrap();
        s.set_language(Language::French).unwrap();
        s.set_palette(crate::appearance::Palette::read(
            "tabs=#ededf7,surface=#2e2463,text=#2e2463",
        ))
        .unwrap();
        s.set_local_ai(false)?;
        let original = dir.path().join("Bal.wav");
        fs::write(&original, include_bytes!("test_audio/tone.wav"))?;
        s.db.execute(
            "UPDATE tracks SET is_local=1,file_path=?1 WHERE id=-2005925",
            [original.to_str()],
        )?;
        let mut rt = rune::App::new(ui::spec())
            .init(move || App::new(catalog::open(&path)))
            .headless_runtime((720., 640.), rune::Env::default());
        crate::track_edit::open(&mut rt.state, -2005925);
        rt.frame(0.);
        let click = |rt: &mut rune::Runtime<App>, key: &str| {
            let (x, y) = rt.find(key).unwrap_or_else(|| panic!("{key}"));
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.3);
        };
        click(&mut rt, "track-tab-lyrics");
        let check_button = |rt: &rune::Runtime<App>, key: &str, label: &str| {
            let elements = rt.elements();
            let button = elements
                .iter()
                .find(|e| e.key.as_deref() == Some(key))
                .unwrap_or_else(|| panic!("missing {key}"));
            let line = elements
                .iter()
                .find(|e| e.text.as_deref() == Some(label))
                .unwrap();
            assert!(!line.text_cut && line.visible[3] > 0., "{label}");
            assert!(
                crate::appearance::contrast(line.text_color.unwrap(), button.fill) >= 4.5,
                "{label}"
            );
            button.fill
        };
        check_button(&rt, "create-karaoke", "Créer le karaoké");
        assert!(rt.find("lyrics-transcribe").is_none());
        click(&mut rt, "create-karaoke");
        assert!(rt.find("karaoke-confirm").is_some());
        let duration = rt.state.language().track_processing_time();
        assert!(rt.elements().iter().any(|e| {
            e.text.as_deref() == Some(duration) && !e.text_cut && e.visible[3] > 0.
        }));
        assert!(!rt.elements().iter().any(|e| e
            .text
            .as_ref()
            .is_some_and(|t| t.contains("no_voice_version") || t.contains("0 existants"))));
        assert_eq!(rt.state.karaoke.pending.as_ref().unwrap().new.len(), 1);
        let j = Job {
            original,
            restored: None,
            legacy: None,
            lyrics_only: false,
        };
        rt.state.karaoke.pending = None;
        let (send, recv) = mpsc::channel();
        rt.state.karaoke.worker = Some(recv);
        rt.state.karaoke.queue.push_back(j.clone());
        rt.state.karaoke.stage = Some(Phase::Separate);
        rt.state.karaoke.open = false;
        rt.state.karaoke.queue.front_mut().unwrap().lyrics_only = true;
        rt.update(|_, _| {});
        rt.frame(0.4);
        assert!(rt.find("lyrics-progress").is_some());
        let bar = rt.capture_subtree_pixels("lyrics-progress").unwrap().rgba();
        rt.frame(0.3);
        assert!(bar != rt.capture_subtree_pixels("lyrics-progress").unwrap().rgba());
        rt.state.karaoke.queue.front_mut().unwrap().lyrics_only = false;
        rt.state.karaoke.open = true;
        rt.update(|_, _| {});
        rt.frame(0.4);
        check_button(&rt, "karaoke-minimize", "Réduire");
        assert!(rt.find("karaoke-loader").is_some());
        assert!(rt.find("karaoke-progress").is_some());
        assert!(rt.find("karaoke-track-progress").is_some());
        assert!(rt.find("lyrics-progress").is_none());
        assert!(rt.elements().iter().any(|e| {
            e.text.as_deref() == Some(duration) && !e.text_cut && e.visible[3] > 0.
        }));
        assert!(rt.find("karaoke-follow").is_some());
        fs::write(j.output(), [])?;
        store(&db(&rt.state.karaoke.database)?, &j, &sample())?;
        fs::write(vocals(&j.output()), [])?;
        db(&rt.state.karaoke.database)?.execute("UPDATE karaoke SET voice_level=0", [])?;
        send.send(Event::Finished(Ok(2)))?;
        rt.frame(0.5);
        assert!(!rt.state.karaoke.open);
        assert!(rt.find("karaoke-progress").is_none());
        assert!(rt.find("karaoke-track-progress").is_none());
        assert!(rt.find("karaoke-listen").is_none());
        check_button(&rt, "karaoke-delete", "Supprimer le karaoké");
        check_button(&rt, "karaoke-try", "Essayer le karaoké");
        use rune::a11y::{Action, ActionData};
        assert!(rt.accessibility_action("karaoke-voice", Action::SetValue,
            Some(ActionData::NumericValue(20.))));
        rt.frame(0.1);
        assert_eq!(voice_level(&s, &j.output()), Some(20));
        assert_eq!(Session::load(&s).levels[&j.output()], 20);
        assert!(rt.elements().iter().any(|e| e.text.as_deref() == Some("20 %") && !e.text_cut));
        assert!(rt
            .elements()
            .iter()
            .any(|e| e.text.as_deref() == Some("Uno")));
        assert!(rt.find("lyrics-transcribe").is_none() && rt.find("lyrics-edit").is_none());
        assert!(rt.find("karaoke-more").is_some());
        assert!(!rt.elements().iter().any(|e| {
            e.text.as_ref().is_some_and(|t| {
                t.contains("no_voice_version") || t.contains("Écouter le karaoké")
            })
        }));
        click(&mut rt, "karaoke-delete");
        assert_eq!(rt.state.karaoke.delete.as_ref().unwrap().output(), j.output());
        assert!(j.output().is_file() && vocals(&j.output()).is_file());
        rt.update(|app, _| {
            app.karaoke.delete = None;
            app.karaoke.open = false;
        });
        rt.frame(0.3);
        click(&mut rt, "karaoke-edit");
        assert!(rt.find("karaoke-0-2").is_some());
        for _ in 0..50 {
            if rt.find("karaoke-waveform").is_some() {
                break;
            }
            std::thread::yield_now();
            rt.frame(0.05);
        }
        assert!(rt.find("karaoke-waveform").is_some());
        assert!(rt.find("karaoke-clock").is_some());
        let ([x, _, w, _], _) = rt.presented("karaoke-shift-+ 0,1 s").unwrap();
        assert!(x + w < 720.);
        click(&mut rt, "karaoke-0-2");
        rt.paste("Texto ");
        rt.frame(0.1);
        click(&mut rt, "karaoke-save");
        assert!(!rt.state.karaoke.open);
        assert!(rt
            .elements()
            .iter()
            .any(|e| e.text.as_ref().is_some_and(|t| t.contains("Texto"))));
        click(&mut rt, "karaoke-edit");
        for _ in 0..50 {
            if rt.find("karaoke-waveform").is_some() {
                break;
            }
            std::thread::yield_now();
            rt.frame(0.05);
        }
        let ([x, y, w, h], _) = rt.presented("karaoke-waveform").unwrap();
        let clock = |rt: &rune::Runtime<App>| {
            rt.elements()
                .iter()
                .find(|e| e.key.as_deref() == Some("karaoke-clock"))
                .unwrap()
                .text
                .clone()
        };
        let before = clock(&rt);
        rt.pointer_down(x + w * 0.1, y + h * 0.5);
        rt.pointer_move(x + w * 0.85, y + h * 0.5);
        rt.frame(0.1);
        assert_ne!(before, clock(&rt));
        Ok(())
    }

    #[test]
    fn broadcast_switch_is_per_occurrence_and_persists() -> Result<()> {
        use crate::broadcast::Transport;
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("catalog.sqlite");
        catalog::seed_user_tracks(&path, &[1]).unwrap();
        let (_, s) = catalog::open(&path).unwrap();
        let tone = include_bytes!("test_audio/tone.flac");
        let original = dir.path().join("Canción.flac");
        fs::write(&original, tone)?;
        let j = Job {
            original: original.clone(),
            restored: None,
            legacy: None,
            lyrics_only: false,
        };
        fs::write(j.output(), tone)?;
        store(&db(&lyrics::database_path(&path))?, &j, &sample())?;
        fs::write(vocals(&j.output()), tone)?;
        db(&lyrics::database_path(&path))?.execute("UPDATE karaoke SET voice_level=30", [])?;
        s.db.execute(
            "UPDATE tracks SET is_local=1,file_path=?1 WHERE id=1",
            [original.to_str()],
        )?;
        let mut rt = rune::App::new(ui::spec())
            .init(move || App::new(catalog::open(&path)))
            .headless_runtime((1200., 760.), rune::Env::default());
        rt.frame(0.);
        let a = &mut rt.state;
        let settings = &a.catalog.as_ref().unwrap().1;
        for _ in 0..2 {
            a.audio.broadcast.add(settings, 1, &original).unwrap();
        }
        let id = a.audio.broadcast.entries[0].id;
        let click = |rt: &mut rune::Runtime<App>, key: &str| {
            let (x, y) = rt.find(key).unwrap_or_else(|| panic!("{key}"));
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.3);
        };
        click(&mut rt, "t-broadcast");
        click(&mut rt, &format!("karaoke-toggle-{id}"));
        assert!(rt.find(&format!("broadcast-voice-{id}")).is_some());
        let entries = crate::broadcast::read_entries(&rt.state.catalog.as_ref().unwrap().1.db)?;
        assert_eq!(entries[0].path.as_ref(), Some(&j.output()));
        assert_eq!(entries[1].path.as_ref(), Some(&original));
        click(&mut rt, &format!("karaoke-toggle-{id}"));
        assert!(rt.find(&format!("broadcast-voice-{id}")).is_none());
        assert_eq!(
            rt.state.audio.broadcast.entries[0].path.as_ref(),
            Some(&original)
        );
        click(&mut rt, &format!("karaoke-toggle-{id}"));
        assert!(rt.find(&format!("broadcast-voice-{id}")).is_some());
        assert_eq!(rt.state.audio.broadcast.entries[0].path.as_ref(), Some(&j.output()));

        let (mixer, mut samples) = rodio::mixer::mixer(rodio::nz!(1), rodio::nz!(44100));
        let position = Duration::from_millis(31);
        let queue = &mut rt.state.audio.broadcast;
        queue.playback.start_test_source(mixer, j.output(), position);
        queue.playback.set_volume(0.6);
        for paused in [false, true] {
            let queue = &mut rt.state.audio.broadcast;
            queue.transport = Transport::Playing {
                id,
                fade: None,
                paused_at: paused.then(std::time::Instant::now),
            };
            queue.playback.set_paused(paused);
            rt.frame(0.1);
            for expected in [&original, &j.output()] {
                click(&mut rt, &format!("karaoke-toggle-{id}"));
                let queue = &rt.state.audio.broadcast;
                let playing = queue.playback.playing.as_ref().unwrap();
                assert_eq!(&playing.path, expected, "{:?}", queue.error);
                assert_eq!(queue.entries[0].path.as_ref(), Some(expected));
                assert_eq!(playing.position(), position);
                assert_eq!(playing.speed, 95);
                assert_eq!(playing.player.volume(), 0.6);
                assert_eq!(playing.player.is_paused(), paused);
                assert_eq!(queue.is_paused(), paused);
            }
        }
        fs::remove_file(&original)?;
        click(&mut rt, &format!("karaoke-toggle-{id}"));
        let queue = &rt.state.audio.broadcast;
        assert!(queue.error.is_some());
        assert_eq!(queue.playback.playing.as_ref().unwrap().path, j.output());
        let entries = crate::broadcast::read_entries(&rt.state.catalog.as_ref().unwrap().1.db)?;
        assert_eq!(entries[0].path.as_ref(), Some(&j.output()));
        assert!(samples.by_ref().take(128).all(|s| s == 0.));
        rt.state.audio.broadcast.playback.set_paused(false);
        assert!(samples.take(1024).any(|s| s != 0.));
        Ok(())
    }
}
