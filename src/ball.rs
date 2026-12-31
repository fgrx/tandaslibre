//! Offline set planning. The worker receives an owned snapshot; the UI commits the whole queue edit.
use crate::{
    audio, broadcast,
    catalog::{key, Settings},
    i18n::Language,
    ui::App,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::{mpsc, Arc},
    time::Duration,
};
mod editor;
pub(crate) use editor::{button, dialog, profile_button, report_button};
mod engine;
pub(crate) mod suggestion;
#[cfg(test)]
mod tests;

fn rank_index(ranking: Option<usize>) -> usize {
    ranking.unwrap_or(4).clamp(1, 4) - 1
}

#[derive(Clone, Serialize, Deserialize)]
struct Period {
    from: i32,
    to: i32,
    traits: [i32; 7],
}

// Editable starting points, not measured properties. Unknown periods are neutral.
fn defaults(name: &str) -> Vec<Period> {
    let name = key(name);
    let rows: &[(i32, i32, [i32; 7])] = match name.as_str() {
        "carlosdisarli" => &[
            (1939, 1943, [4, 5, 3, 2, 2, 5, 2]),
            (1944, 1948, [3, 4, 4, 4, 3, 5, 3]),
            (1951, 1958, [3, 3, 5, 5, 4, 4, 3]),
        ],
        "juandarienzo" => &[
            (1935, 1939, [5, 5, 2, 2, 2, 5, 2]),
            (1940, 1975, [5, 5, 3, 3, 4, 4, 3]),
        ],
        "anibaltroilo" => &[
            (1938, 1942, [4, 4, 4, 3, 3, 4, 3]),
            (1943, 1975, [3, 3, 5, 4, 5, 3, 5]),
        ],
        "osvaldopugliese" => &[
            (1943, 1949, [4, 4, 4, 3, 5, 3, 4]),
            (1950, 1995, [4, 3, 5, 4, 5, 2, 5]),
        ],
        "miguelcalo" => &[(1941, 1945, [3, 3, 5, 5, 3, 4, 3])],
        "rodolfobiagi" => &[(1938, 1945, [5, 5, 3, 2, 3, 3, 4])],
        "franciscocanaro" => &[(1925, 1955, [3, 4, 3, 3, 2, 5, 2])],
        "alfredodeangelis" => &[(1943, 1970, [4, 4, 4, 4, 3, 5, 2])],
        "ricardotanturi" => &[(1937, 1946, [4, 5, 3, 3, 3, 4, 3])],
        "enriquerodriguez" => &[(1936, 1955, [4, 4, 3, 2, 2, 5, 2])],
        "angeldagostino" => &[(1940, 1946, [3, 4, 4, 4, 2, 5, 2])],
        "juliodecaro" => &[(1925, 1942, [3, 3, 4, 3, 3, 3, 4])],
        "edgardodonato" => &[(1929, 1942, [4, 5, 3, 2, 2, 5, 2])],
        "osvaldofresedo" => &[(1930, 1945, [2, 3, 5, 5, 2, 4, 3])],
        "pedrolaurenz" => &[(1937, 1947, [4, 4, 4, 3, 4, 3, 4])],
        "franciscolomuto" => &[(1927, 1949, [3, 4, 3, 3, 2, 5, 2])],
        "orquestatipicavictor" => &[(1925, 1944, [3, 4, 3, 3, 2, 4, 3])],
        _ => &[],
    };
    rows.iter()
        .map(|&(from, to, traits)| Period { from, to, traits })
        .collect()
}

fn read<T: serde::de::DeserializeOwned>(s: &Settings, k: &str) -> Option<T> {
    let json: String =
        s.db.query_row("SELECT value FROM settings WHERE key=?1", [k], |r| r.get(0))
            .ok()?;
    serde_json::from_str(&json).ok()
}
fn save(s: &Settings, k: &str, value: &impl Serialize) -> anyhow::Result<()> {
    s.write(k, &serde_json::to_string(value)?)?;
    Ok(())
}
fn profile(s: &Settings, id: i64, name: &str) -> Vec<Period> {
    read(s, &format!("ball.profile.{id}")).unwrap_or_else(|| defaults(name))
}

#[derive(Clone, Serialize, Deserialize)]
struct Phase {
    name: String,
    share: i32,
    energy: i32,
    style: usize,
    classics: i32,
    voice: usize,
    from: i32,
    to: i32,
}
fn preset(l: Language, n: usize) -> Vec<Phase> {
    let names = [
        l.tr("Welcome", "Accueil", "Bienvenida"),
        l.tr("Build-up", "Montée en énergie", "Subida"),
        l.tr("Main set", "Cœur du bal", "Parte central"),
        l.tr("Peak", "Apogée", "Apogeo"),
        l.tr("Closing", "Final", "Final"),
    ];
    let energy = match n {
        2 => [3, 4, 4, 5, 4],
        3 => [2, 3, 3, 4, 2],
        4 => [2, 3, 3, 3, 2],
        _ => [2, 3, 4, 5, 3],
    };
    (0..5)
        .map(|i| Phase {
            name: names[i].into(),
            share: [15, 20, 40, 15, 10][i],
            energy: energy[i],
            style: match n {
                2 => 1,
                3 => 3,
                4 => 5,
                _ => [5, 1, 0, 4, 3][i],
            },
            classics: if n == 1 || n == 4 {
                85
            } else {
                [65, 50, 45, 65, 75][i]
            },
            voice: 0,
            from: if n == 1 { 1935 } else { 0 },
            to: if n == 1 { 1955 } else { 0 },
        })
        .collect()
}
#[derive(Clone, Serialize, Deserialize)]
struct Plan {
    hours: i32,
    minutes: i32,
    ranks: [i32; 4],
    sizes: [usize; 3],
    mode: usize,
    folder: Option<i64>,
    playlist: Option<i64>,
    rating: i32,
    quality: i32,
    unrated: bool,
    modern: bool,
    prefer: bool,
    days: i32,
    classics: i32,
    finale: bool,
    closing: bool,
    phases: Vec<Phase>,
}
impl Plan {
    fn new(l: Language) -> Self {
        Self {
            hours: 4,
            minutes: 0,
            ranks: [50, 35, 10, 5],
            sizes: [4, 3, 3],
            mode: 1,
            folder: None,
            playlist: None,
            rating: 0,
            quality: 0,
            unrated: true,
            modern: false,
            prefer: true,
            days: 0,
            classics: 50,
            finale: false,
            closing: false,
            phases: preset(l, 0),
        }
    }
    fn valid(&self) -> bool {
        self.hours * 60 + self.minutes > 0
            && self.ranks.iter().sum::<i32>() == 100
            && self.sizes.iter().all(|n| (2..=8).contains(n))
            && self.phases.iter().map(|p| p.share).sum::<i32>() == 100
            && self
                .phases
                .iter()
                .all(|p| p.share > 0 && (p.to == 0 || p.from <= p.to))
    }
}
pub(crate) struct Item {
    pub id: i64,
    pub path: PathBuf,
    pub start: bool,
    pub eq: Option<[i8; 3]>,
    pub fingerprint: Option<crate::library_repair::Fingerprint>,
}
const OPENING_LEN: usize = 3;
const OPENING_HISTORY: usize = 3;
struct Output {
    items: Vec<Item>,
    report: Vec<String>,
    openings: Option<Vec<Vec<i64>>>,
}
type Response = Result<Output, String>;
type Signature = Vec<(i64, i64, bool, bool)>;
fn signature(q: &broadcast::Broadcast) -> Signature {
    q.entries
        .iter()
        .map(|e| (e.id, e.track, e.active, e.cortina))
        .collect()
}
#[derive(Default)]
pub(crate) struct State {
    suggestion: Option<suggestion::Session>,
    form: Option<Box<editor::Form>>,
    pending: Option<Job>,
    report: Vec<String>,
}
struct Job {
    before: Signature,
    recv: mpsc::Receiver<Response>,
    _lifetime: Arc<()>,
}

#[derive(Clone)]
struct Song {
    id: i64,
    path: PathBuf,
    title: String,
    orch: i64,
    name: String,
    rank: usize,
    genre: usize,
    year: i32,
    voice: String,
    instrumental: bool,
    bpm: i32,
    rating: i32,
    pop: i32,
    traits: [i32; 7],
    start: u32,
    end: Option<u32>,
    speed: u8,
}
#[derive(Clone)]
struct Source {
    ids: Vec<i64>,
    eq: Option<[i8; 3]>,
}
#[derive(Clone)]
struct Pool {
    moods: Vec<Mood>,
    counts: [i32; 4],
    existing: Duration,
    second_half: HashSet<i64>,
    lifetime: Option<std::sync::Weak<()>>,
    known_files: HashSet<PathBuf>,
    songs: HashMap<i64, Song>,
    saved: Vec<Source>,
    cortinas: Vec<(i64, PathBuf, String)>,
    recent: Vec<(i64, String, i32)>,
    openings: Vec<Vec<i64>>,
    next: usize,
    separator: bool,
    last: [i32; 7],
}
fn genre(name: &str) -> Option<usize> {
    match key(name).as_str() {
        "tango" => Some(0),
        "vals" | "valse" | "valstango" | "valscriollo" => Some(1),
        "milonga" => Some(2),
        _ => None,
    }
}
fn second_half_only(name: &str) -> bool {
    name.split(|c: char| !c.is_alphabetic())
        .any(|part| matches!(key(part).as_str(), "pugliese" | "gobbi"))
}

fn track_energy(g: usize, bpm: Option<f64>, speed: u8, base: i32) -> i32 {
    use audio::TempoStyle::{Milonga, Tango, Vals};
    let style = [Tango, Vals, Milonga][g];
    let dance = bpm.map(|b| style.dance_bpm(b));
    let Some(tempo) = crate::ui::playback_bpm(dance, speed) else {
        return base;
    };
    // Keep speed conversion noise from shifting a tempo across a threshold.
    let tempo = (tempo * 1000.0).round() / 1000.0;
    let reference = style.reference_bpm();
    let adjustment = ((tempo - reference) * 10.0 / reference)
        .round()
        .clamp(-2.0, 2.0);
    (base + adjustment as i32).clamp(1, 5)
}

fn mean_energy(values: impl Iterator<Item = i32>) -> i32 {
    let (sum, n) = values.fold((0, 0), |(sum, n), v| (sum + v, n + 1));
    (sum + n / 2) / n
}

#[derive(Clone, Copy, Debug)]
struct Mood {
    energy: i32,
    // Positive for rhythmic profiles, negative for melodic profiles.
    balance: i32,
}

impl Mood {
    fn average(tracks: impl Iterator<Item = [i32; 7]>) -> Self {
        let mut energy = 0;
        let mut balance = 0;
        let mut count = 0;
        for traits in tracks {
            energy += traits[0];
            balance += traits[1] - traits[2];
            count += 1;
        }
        Self {
            energy: (energy + count / 2) / count,
            balance: (balance + balance.signum() * (count / 2)) / count,
        }
    }
}

fn snapshot(app: &App, p: &Plan) -> anyhow::Result<Pool> {
    snapshot_before(app, p, None)
}

fn snapshot_before(app: &App, p: &Plan, before: Option<i64>) -> anyhow::Result<Pool> {
    let (catalog, s) = app
        .catalog
        .as_ref()
        .map_err(|_| anyhow::anyhow!("Catalogue"))?;
    let db = &s.db;
    let mut orch = HashMap::new();
    let mut second_half = HashSet::new();
    let mut query = db.prepare("SELECT id,name,ranking,is_modern FROM orchestras")?;
    let mut rows = query.query([])?;
    while let Some(r) = rows.next()? {
        let id = r.get::<_, i64>(0)?;
        let name: String = r.get(1)?;
        if second_half_only(&name) {
            second_half.insert(id);
        }
        orch.insert(
            id,
            (
                rank_index(r.get(2)?),
                r.get::<_, bool>(3)?,
                profile(s, id, &name),
            ),
        );
    }
    let info = db
        .prepare(
            "SELECT t.id, n.quality, CAST(v.value AS INTEGER),
        coalesce(unixepoch(t.last_played_at)>=unixepoch('now')-?1*86400,0)
        FROM tracks t LEFT JOIN version_notes n ON n.path=t.file_path
        LEFT JOIN settings v ON v.key='ball.pop.' || t.id WHERE t.is_local=1",
        )?
        .query_map([p.days], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                (
                    r.get::<_, Option<i32>>(1)?.unwrap_or(0),
                    r.get::<_, Option<i32>>(2)?.unwrap_or(3),
                    r.get::<_, bool>(3)?,
                ),
            ))
        })?
        .collect::<Result<HashMap<_, _>, _>>()?;
    let allowed = p.playlist.map(|id| {
        app.music
            .playlists()
            .find(|x| x.id == id && x.is_cortina)
            .into_iter()
            .flat_map(|x| x.tracks.iter().map(|t| t.track))
            .collect::<HashSet<_>>()
    });
    let q = &app.audio.broadcast;
    let known_files = db
        .prepare("SELECT path FROM audio_fingerprints")?
        .query_map([], |r| r.get::<_, String>(0).map(PathBuf::from))?
        .collect::<Result<_, _>>()?;
    let mut pool = Pool {
        moods: vec![],
        counts: [0; 4],
        existing: Duration::ZERO,
        second_half,
        lifetime: None,
        known_files,
        songs: HashMap::new(),
        saved: vec![],
        cortinas: vec![],
        recent: vec![],
        openings: vec![],
        next: 0,
        separator: false,
        last: [3; 7],
    };
    let mut used = HashSet::new();
    let mut titles = HashSet::new();
    let mut paths: HashSet<&std::path::Path> = HashSet::new();
    for e in &q.entries {
        used.insert(e.track);
        paths.extend(e.path.as_deref());
        titles.insert(key(&e.title));
    }
    let tracks: HashMap<_, _> = catalog.music_tracks.iter().map(|t| (t.id, t)).collect();
    let end = before
        .and_then(|id| q.entries.iter().position(|e| e.id == id))
        .unwrap_or(q.entries.len());
    for group in broadcast::graph_groups(&q.entries[..end]).filter(|g| g[0].active) {
        let e = &group[0];
        for entry in group {
            pool.existing += if entry.cortina {
                Duration::from_secs(40)
            } else {
                app.audio.broadcast_duration(entry).unwrap_or_default()
            };
        }
        pool.separator = !e.cortina;
        if e.cortina {
            continue;
        }
        pool.next = engine::advance(pool.next, genre(&e.musical_type));
        if let Some((rank, _, _)) = orch.get(&e.orchestra_id) {
            pool.counts[*rank] += 1;
        }
        let t = tracks.get(&e.track);
        let year = t.and_then(|t| t.year).unwrap_or(0);
        pool.recent.push((
            e.orchestra_id,
            t.map(|t| t.singers.join("/")).unwrap_or_default(),
            year,
        ));
        pool.last = orch
            .get(&e.orchestra_id)
            .and_then(|o| o.2.iter().find(|a| (a.from..=a.to).contains(&year)))
            .map_or([3; 7], |a| a.traits);
        let mood = Mood::average(group.iter().map(|entry| {
            let year = tracks.get(&entry.track).and_then(|t| t.year).unwrap_or(0);
            let mut traits = orch
                .get(&entry.orchestra_id)
                .and_then(|o| o.2.iter().find(|a| (a.from..=a.to).contains(&year)))
                .map_or([3; 7], |a| a.traits);
            if let Some(g) = genre(&entry.musical_type) {
                traits[0] = track_energy(g, entry.bpm, entry.speed, traits[0]);
            }
            traits
        }));
        pool.last[0] = mood.energy;
        pool.moods.push(mood);
    }
    if pool.recent.is_empty() {
        pool.openings = read(s, "ball.openings").unwrap_or_default();
    }
    for t in &catalog.music_tracks {
        let Some(path) = t.playback_path() else {
            continue;
        };
        let title = key(&t.title);
        if used.contains(&t.id)
            || paths.contains(path)
            || (!title.is_empty() && titles.contains(&title))
        {
            continue;
        }
        if t.is_cortina {
            if allowed.as_ref().is_none_or(|a| a.contains(&t.id)) {
                pool.cortinas.push((t.id, path.to_owned(), title));
            }
            continue;
        }
        let Some(g) = genre(&t.track_type) else {
            continue;
        };
        let Some((rank, modern, periods)) = orch.get(&t.primary_orchestra_id) else {
            continue;
        };
        let (quality, pop, recent) = info.get(&t.id).copied().unwrap_or((0, 3, false));
        let year = t.year.unwrap_or(0);
        if t.primary
            .eq_ignore_ascii_case(crate::library::UNKNOWN_ORCHESTRA)
            || (*modern && !p.modern)
            || quality < p.quality
            || (p.days > 0 && recent)
            || t.rating.map_or(!p.unrated, |v| i32::from(v) < p.rating)
        {
            continue;
        }
        let mut traits = periods
            .iter()
            .find(|a| (a.from..=a.to).contains(&year))
            .map_or([3; 7], |a| a.traits);
        traits[0] = track_energy(g, t.bpm, t.audio.speed, traits[0]);
        pool.songs.insert(
            t.id,
            Song {
                id: t.id,
                path: path.to_owned(),
                title,
                orch: t.primary_orchestra_id,
                name: t.primary.clone(),
                rank: *rank,
                genre: g,
                year,
                voice: t.singers.join("/"),
                instrumental: t.is_instrumental(),
                bpm: crate::ui::playback_bpm(t.bpm, t.audio.speed)
                    .unwrap_or_default()
                    .round() as i32,
                rating: t.rating.unwrap_or_default().into(),
                pop,
                traits,
                start: t.start_ms,
                end: t.end_ms,
                speed: t.audio.speed,
            },
        );
    }
    if p.mode != 2 {
        let mut query =
            db.prepare("SELECT tanda_id FROM tanda_folder_tandas WHERE folder_id=?1")?;
        let ids = query
            .query_map([p.folder], |r| r.get::<_, i64>(0))?
            .collect::<Result<HashSet<_>, _>>()?;
        for t in crate::tandas::read(db, None)? {
            let (id, tracks, eq) = t.ball_source();
            if p.folder.is_none() || ids.contains(&id) {
                pool.saved.push(Source {
                    ids: tracks.to_vec(),
                    eq,
                });
            }
        }
    }
    Ok(pool)
}

fn current_year(s: &Settings) -> i32 {
    s.db.query_row(
        "SELECT CAST(strftime('%Y','now','localtime') AS INTEGER)",
        [],
        |r| r.get(0),
    )
    .unwrap_or_else(|_| {
        use chrono::Datelike;
        chrono::DateTime::<chrono::Utc>::from(std::time::SystemTime::now()).year()
    })
}

fn launch(app: &mut App, p: Plan) -> anyhow::Result<()> {
    let mut pool = snapshot(app, &p)?;
    let lifetime = Arc::new(());
    pool.lifetime = Some(Arc::downgrade(&lifetime));
    let l = app.language();
    let (send, recv) = mpsc::channel();
    let wake = app.audio.waker.clone();
    let q = &mut app.audio.broadcast;
    if let Ok((_, s)) = &app.catalog {
        // Keep the upper endpoint dynamic when reopening the editor next year.
        let year = current_year(s);
        let mut saved = p.clone();
        for phase in &mut saved.phases {
            if phase.to == year {
                phase.to = 0;
            }
        }
        save(s, "ball.plan", &saved)?;
    }
    std::thread::Builder::new()
        .name("ball".into())
        .spawn(move || {
            let _ = send.send(engine::generate(pool, &p, l));
            if let Some(w) = wake {
                w();
            }
        })?;
    q.ball.pending = Some(Job {
        before: signature(q),
        recv,
        _lifetime: lifetime,
    });
    Ok(())
}
pub(crate) fn poll(app: &mut App) -> bool {
    if suggestion::poll(app) {
        return true;
    }
    let l = app.language();
    let q = &mut app.audio.broadcast;
    let Some(job) = &q.ball.pending else {
        return false;
    };
    let result = match job.recv.try_recv() {
        Err(mpsc::TryRecvError::Empty) => return false,
        Err(_) => Err(l
            .tr(
                "Generation interrupted",
                "Génération interrompue",
                "Generación interrumpida",
            )
            .into()),
        Ok(_) if job.before != signature(q) => Err(l
            .tr(
                "Queue changed. Try again.",
                "La file a changé. Relance la génération.",
                "La cola cambió. Vuelve a intentarlo.",
            )
            .into()),
        Ok(result) => result,
    };
    q.ball.pending = None;
    let Ok((_, s)) = &app.catalog else {
        return true;
    };
    match result.and_then(|out| {
        q.enqueue_ball(s, &out.items)?;
        if let Some(openings) = out.openings {
            // The queue is already committed; a history write failure cannot undo it.
            if let Err(e) = save(s, "ball.openings", &openings) {
                q.error = Some(e.to_string());
            }
        }
        Ok(out.report)
    }) {
        Ok(report) => {
            q.ball.report = report;
            q.ball.form = None;
            app.open_select = None;
        }
        Err(e) => {
            if let Some(f) = &mut q.ball.form {
                f.error = Some(e)
            } else {
                q.error = Some(e)
            }
        }
    }
    true
}
