use super::{
    cleanup::{self, Scope},
    eligible, enabled,
};
use crate::{
    audio_ui,
    catalog::{self, Tab, Track},
    i18n::Language,
    music_ui,
    ui::{self, App},
};
use rune::{col, row, text, El, ScrollSpec, TextEdit};
use rune_kit::{ButtonVariant, Checkbox, ControlSize, Dialog, Kit, ScrollBar, TextInput};
use rusqlite::{params, Connection};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc, Arc,
};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
    time::Duration,
};

enum Outcome {
    Missing(HashSet<i64>),
    Matches(Vec<(i64, i64)>),
    Plan(Vec<cleanup::Item>, Scope),
}
struct Worker {
    receiver: mpsc::Receiver<Result<Outcome, String>>,
    cancel: Arc<AtomicBool>,
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}
fn start(
    a: &mut App,
    work: impl FnOnce(&Connection, &AtomicBool) -> Result<Outcome, Box<dyn std::error::Error>>
        + Send
        + 'static,
) {
    let Ok((_, s)) = &a.catalog else { return };
    let database = s.database_path().to_owned();
    let wake = a.audio.waker.clone();
    let (sender, receiver) = mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let flag = cancel.clone();
    match std::thread::Builder::new()
        .name("audio-versions".into())
        .spawn(move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                catalog::connect(&database)
                    .map_err(|e| e.to_string())
                    .and_then(|db| work(&db, &flag).map_err(|e| e.to_string()))
            }))
            .unwrap_or_else(|_| Err("Audio analysis failed".into()));
            let _ = sender.send(result);
            if let Some(wake) = wake {
                wake()
            }
        }) {
        Ok(_) => a.music.versions.worker = Some(Worker { receiver, cancel }),
        Err(e) => error(a, e),
    }
}
pub fn poll(a: &mut App, tx: &mut rune::Tx) -> bool {
    let mut changed = false;
    if let Some(editor) = &mut a.music.versions.editor {
        // Bound concurrent decodes even for large groups of possible matches.
        let mut loading = 0;
        for file in &mut editor.files {
            let wave = file.wave.get_or_insert_with(|| {
                crate::audio::Waveform::start(
                    Path::new(&file.path),
                    false,
                    None,
                    a.audio.waker.clone(),
                )
            });
            changed |= wave.poll(tx);
            if wave.loading() {
                loading += 1;
                if loading == 2 {
                    break;
                }
            }
        }
    }
    poll_worker(a) || changed
}

fn poll_worker(a: &mut App) -> bool {
    if let Some(rx) = &a.music.versions.cleaning {
        let result = match rx.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return false,
            Err(_) => Err(a
                .language()
                .tr(
                    "Cleanup interrupted",
                    "Nettoyage interrompu",
                    "Limpieza interrumpida",
                )
                .to_owned()),
        };
        a.music.versions.cleaning = None;
        reload(a);
        match result {
            Ok(()) => a.notify(a.language().tr(
                "Files moved to Trash",
                "Fichiers déplacés dans la corbeille",
                "Archivos movidos a la papelera",
            )),
            Err(e) => error(a, e),
        }
        return true;
    }
    let Some(job) = &a.music.versions.worker else {
        return false;
    };
    let Ok(result) = job.receiver.try_recv() else {
        return false;
    };
    a.music.versions.worker = None;
    match result {
        Ok(Outcome::Missing(ids)) => {
            a.music.versions.missing = ids;
            a.music.invalidate_track_scope();
        }
        Ok(Outcome::Matches(pairs)) => {
            if change(a, |db| {
                for (id, other) in pairs {
                    db.prepare_cached("INSERT OR IGNORE INTO version_matches(a,b)
                        SELECT ?1,?2 WHERE (SELECT count(*) FROM tracks WHERE id IN (?1,?2) AND NOT is_cortina)=2")?.execute([id,other])?;
                }
                Ok(())
            }) {
                a.notify(a.language().tr(
                    "Audio comparison complete",
                    "Comparaison audio terminée",
                    "Comparación de audio finalizada",
                ));
            }
        }
        Ok(Outcome::Plan(items, scope)) => {
            if matches!(&scope, Scope::One(id, _) | Scope::Others(id, _)
                if a.music.versions.editor.as_ref().map(|e| e.id) != Some(*id))
            {
                return true;
            }
            if items.is_empty() {
                a.notify(a.language().tr(
                    "No files can be safely removed",
                    "Aucun fichier ne peut être supprimé en toute sécurité",
                    "No hay archivos que se puedan eliminar de forma segura",
                ))
            } else {
                let ids = items.iter().map(|i| i.id).collect::<HashSet<_>>();
                let Some(memberships) = music_ui::track_memberships(a, &ids, false) else {
                    return true;
                };
                a.music.versions.confirm = Some(Confirmation {
                    memberships,
                    tracks: ids.len(),
                    items,
                    scope,
                    checked: false,
                });
            }
        }
        Err(e) => error(a, e),
    }
    true
}

#[derive(Default)]
struct Info {
    count: usize,
    quality: Option<u8>,
    flags: [bool; 4],
}
#[derive(Default)]
pub struct State {
    grouping: Option<Vec<i64>>,
    cleaning: Option<mpsc::Receiver<Result<(), String>>>,
    worker: Option<Worker>,
    missing: HashSet<i64>,
    pub width: std::cell::Cell<f32>,
    index: HashMap<i64, Info>,
    totals: [usize; 4],
    pub filter: Option<usize>,
    show_count: bool,
    editor: Option<Editor>,
    confirm: Option<Confirmation>,
}
struct Confirmation {
    memberships: Vec<String>,
    tracks: usize,
    items: Vec<cleanup::Item>,
    scope: Scope,
    checked: bool,
}
struct Editor {
    id: i64,
    title: String,
    files: Vec<File>,
    compared: bool,
    original_compared: bool,
}
struct File {
    owner: i64,
    restored: bool,
    duplicate_of: Option<usize>,
    path: String,
    name: TextEdit,
    note: TextEdit,
    quality: Option<u8>,
    details: String,
    wave: Option<crate::audio::Waveform>,
    scrub: Option<Duration>,
}

const MISSING_FILES: usize = 3;

fn labels(l: Language) -> [&'static str; 4] {
    [
        l.tr(
            "Multiple versions",
            "Versions multiples",
            "Varias versiones",
        ),
        l.tr("To compare", "À comparer", "Por comparar"),
        l.tr("To verify", "À vérifier", "Por verificar"),
        l.tr(
            "Missing files",
            "Fichiers indisponibles",
            "Archivos no disponibles",
        ),
    ]
}
pub fn quality(l: Language) -> &'static str {
    l.tr("Sound quality", "Qualité sonore", "Calidad de sonido")
}
fn title(l: Language) -> &'static str {
    l.tr("Audio versions", "Versions audio", "Versiones de audio")
}

impl State {
    pub fn heading(&self, l: Language) -> Option<&'static str> {
        self.filter.map(|index| labels(l)[index])
    }
    #[cfg(test)]
    pub fn pending(&self, id: i64) -> bool {
        self.index
            .get(&id)
            .is_some_and(|i| i.flags[1] || i.flags[2])
    }
    pub fn refresh(&mut self, db: &Connection, tracks: &[Track]) -> rusqlite::Result<()> {
        self.index.clear();
        self.totals = [0; 4];
        if !db.table_exists(None, "audio_versions")? {
            return Ok(());
        }
        self.show_count = enabled(db, "version_count")?;
        let mut stmt = db.prepare(
            "SELECT t.id,1+(SELECT count(*) FROM audio_versions v WHERE v.track_id=t.id),
            n.quality,t.id IN (SELECT track_id FROM versions_to_compare),
            t.id IN (SELECT track_id FROM version_candidates)
            FROM tracks t
            LEFT JOIN version_notes n ON n.path=t.file_path WHERE NOT t.is_cortina",
        )?;
        for item in stmt.query_map([], |r| {
            let count = r.get(1)?;
            Ok((
                r.get(0)?,
                Info {
                    count,
                    quality: r.get(2)?,
                    flags: [count > 1, r.get(3)?, r.get(4)?, false],
                },
            ))
        })? {
            let (id, info) = item?;
            self.index.insert(id, info);
        }
        for id in &self.missing {
            if let Some(i) = self.index.get_mut(id) {
                i.flags[MISSING_FILES] = true;
            }
        }
        for t in tracks.iter().filter(|t| eligible(t)) {
            if let Some(i) = self.index.get(&t.id) {
                for (n, flag) in self.totals.iter_mut().zip(i.flags) {
                    *n += usize::from(flag);
                }
            }
        }
        Ok(())
    }
    pub fn matches(&self, t: &Track) -> bool {
        self.filter
            .is_none_or(|f| eligible(t) && self.index.get(&t.id).is_some_and(|i| i.flags[f]))
    }
    pub fn stars(&self, id: i64) -> Option<u8> {
        self.index.get(&id)?.quality
    }
}

pub fn select(app: &mut App, f: usize) {
    app.select_tab(Tab::Music);
    app.music.select(None);
    app.music.versions.filter = Some(f);
    app.music.search_mut(Tab::Music).query.clear();
    app.music.search_mut(Tab::Music).filters.reset(None);
    app.music.clear_selection();
    app.music.invalidate();
    if f == MISSING_FILES {
        start(app, |db, cancel| {
            let files = db
                .prepare("SELECT track_id,file_path FROM version_files")?
                .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            let mut missing = HashSet::new();
            for (id, file) in files {
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                if crate::audio::track_duration(Path::new(&file)).is_none() {
                    missing.insert(id);
                }
            }
            Ok(Outcome::Missing(missing))
        });
    }
}

pub fn sidebar(app: &App, k: &Kit) -> El {
    let l = app.language();
    let s = &app.music.versions;
    col()
        .gap(2.)
        .w_full()
        .child(text(title(l)).font(k.ty.body_medium).color(k.c.text_muted))
        .children(s.worker.is_some().then(|| {
            button(
                k,
                l.tr("Cancel analysis", "Annuler l’analyse", "Cancelar análisis"),
                |a| a.music.versions.worker = None,
            )
        }))
        .children(labels(l).into_iter().enumerate().map(|(i, name)| {
            let active = s.filter == Some(i);
            let label = if i == MISSING_FILES && !active {
                name.to_owned()
            } else {
                format!("{name}  {}", s.totals[i])
            };
            ui::action(&label)
                .variant(if active {
                    ButtonVariant::Contrast
                } else {
                    ButtonVariant::Ghost
                })
                .on_press(move |a: &mut App| select(a, i))
                .build(k)
                .w_full()
                .justify_start()
                .key(format!("versions-filter-{i}"))
        }))
}

pub fn columns(app: &App, k: &Kit, t: &Track) -> Option<El> {
    if !eligible(t) {
        return None;
    }
    let id = t.id;
    let s = &app.music.versions;
    let i = s.index.get(&id)?;
    if s.width.get() < 820. {
        return None;
    }
    let l = app.language();
    let count = if i.flags[2] {
        format!("{} ?", i.count)
    } else {
        i.count.to_string()
    };
    (i.flags[2] || (s.show_count && i.count > 1)).then(|| {
        ui::action(&count)
            .control_size(ControlSize::Small)
            .help(title(l))
            .on_press(move |a: &mut App| crate::track_edit::open_versions(a, id))
            .build(k)
            .key("audio-versions")
    })
}

fn error(a: &mut App, e: impl ToString) {
    a.error = Some((title(a.language()), e.to_string()));
}

fn change(a: &mut App, f: impl FnOnce(&Connection) -> rusqlite::Result<()>) -> bool {
    let Ok((_, settings)) = &mut a.catalog else {
        return false;
    };
    let result = settings.db.transaction().and_then(|tx| {
        f(&tx)?;
        tx.commit()
    });
    if let Err(e) = result {
        error(a, e);
        return false;
    }
    a.music.invalidate_track_scope();
    true
}

fn reload(a: &mut App) {
    if let Ok((catalog, s)) = &mut a.catalog {
        *s.history.get_mut() = Default::default();
        match catalog::read_tracks(&s.db, true) {
            Ok(tracks) => catalog.music_tracks = tracks,
            Err(e) => {
                error(a, e);
                return;
            }
        }
        a.audio.broadcast.refresh(s);
    }
    a.tracks_imported();
    music_ui::load_playlists(a);
    crate::tandas::load(a);
}

fn info(path: &Path, l: Language) -> String {
    use lofty::file::AudioFile;
    let mut parts = vec![path
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_uppercase()];
    if let Ok(file) = lofty::read_from_path(path) {
        let p = file.properties();
        if let Some(v) = p.sample_rate() {
            parts.push(format!("{v} Hz"))
        }
        if let Some(v) = p.bit_depth() {
            parts.push(format!("{v} bit"))
        }
        if let Some(v) = p.audio_bitrate() {
            parts.push(format!("{v} kb/s"))
        }
        parts.push(audio_ui::duration_label(Some(p.duration())));
    } else if let Some(d) = crate::audio::track_duration(path) {
        parts.push(audio_ui::duration_label(Some(d)))
    } else {
        parts.push(l.tr("Unavailable", "Indisponible", "No disponible").into())
    }
    parts.join(" · ")
}

fn load(db: &Connection, id: i64, l: Language) -> rusqlite::Result<Editor> {
    let (title,compared)=db.query_row("SELECT coalesce(t.title,''),coalesce(s.compared,0) FROM tracks t LEFT JOIN version_state s ON s.track_id=t.id WHERE t.id=?1",[id],|r|Ok((r.get(0)?,r.get(1)?)))?;
    let mut files = vec![];
    let mut stmt=db.prepare("SELECT v.track_id,v.file_path,coalesce(n.label,''),coalesce(n.note,''),n.quality,v.restored_file_path IS NOT NULL FROM version_files v
        JOIN tracks t ON v.track_id=t.id LEFT JOIN version_notes n ON n.path=v.file_path
        WHERE v.track_id=?1 AND NOT t.is_cortina ORDER BY v.file_path=t.file_path DESC,v.file_path")?;
    let mut owners = vec![id];
    {
        let mut pairs = db.prepare("SELECT candidate FROM version_candidates WHERE track_id=?1")?;
        for r in pairs.query_map([id], |r| r.get(0))? {
            owners.push(r?)
        }
    }
    for owner in owners {
        for item in stmt.query_map([owner], |r| {
            let path: String = r.get(1)?;
            Ok(File {
                owner: r.get(0)?,
                restored: r.get(5)?,
                duplicate_of: None,
                details: info(Path::new(&path), l),
                wave: None,
                scrub: None,
                path,
                name: TextEdit::new(r.get::<_, String>(2)?),
                note: TextEdit::new(r.get::<_, String>(3)?),
                quality: r.get(4)?,
            })
        })? {
            files.push(item?)
        }
    }
    // Verify the actual files when opening settings. Only read files sharing
    // a size; a matching name, duration or old database entry isn't enough.
    let mut sizes = HashMap::new();
    for (i, file) in files.iter().enumerate() {
        if file.restored {
            continue;
        }
        if let Ok(meta) = std::fs::metadata(&file.path) {
            if meta.is_file() && meta.len() > 0 {
                sizes
                    .entry((file.owner, meta.len()))
                    .or_insert_with(Vec::new)
                    .push(i);
            }
        }
    }
    for indices in sizes.values().filter(|v| v.len() > 1) {
        let mut originals = HashMap::new();
        for &i in indices {
            if let Some(fp) = crate::library_repair::fingerprint(Path::new(&files[i].path)) {
                let first = *originals.entry(fp).or_insert(i);
                files[i].duplicate_of = (first != i).then_some(first);
            }
        }
    }
    Ok(Editor {
        id,
        title,
        files,
        compared,
        original_compared: compared,
    })
}
pub fn begin(a: &mut App, id: i64) {
    if a.music.versions.editor.as_ref().is_some_and(|e| e.id == id) {
        return;
    }
    if let Ok((_, s)) = &a.catalog {
        match load(&s.db, id, a.language()) {
            Ok(e) => a.music.versions.editor = Some(e),
            Err(e) => error(a, e),
        }
    }
}
pub fn close(a: &mut App) {
    if a.music.versions.editor.take().is_some() {
        a.audio.stop_candidate_preview();
    }
}
impl State {
    pub fn write(&self, db: &Connection, id: i64) -> rusqlite::Result<()> {
        let Some(e) = self.editor.as_ref().filter(|e| e.id == id) else {
            return Ok(());
        };
        for file in &e.files {
            db.execute("INSERT INTO version_notes(path,label,note,quality) VALUES(?1,?2,?3,?4)
                ON CONFLICT(path) DO UPDATE SET label=excluded.label,note=excluded.note,quality=excluded.quality",
                params![file.path,file.name.text.trim(),file.note.text.trim(),file.quality])?;
        }
        if e.compared != e.original_compared {
            db.execute(
                "INSERT INTO version_state(track_id,compared) VALUES(?1,?2)
                ON CONFLICT(track_id) DO UPDATE SET compared=excluded.compared",
                params![e.id, e.compared],
            )?;
        }
        Ok(())
    }
}
#[derive(Clone, Copy)]
enum Action {
    Favorite,
    Split,
    Merge,
    Ignore,
    Remove,
}
fn act(a: &mut App, i: usize, action: Action) {
    let e = a.music.versions.editor.as_ref().unwrap();
    let id = e.id;
    let f = &e.files[i];
    let other = f.owner;
    let path = f.path.clone();
    if matches!(action, Action::Remove) {
        a.audio.stop_candidate_preview();
        prepare(a, Scope::One(id, path));
        return;
    }
    if !crate::track_edit::save_versions(a) {
        return;
    }
    if change(a, |db| match action {
        Action::Favorite => super::favorite(db, id, &path),
        Action::Split => super::split(db, id, &path),
        Action::Merge => super::merge(db, id, other),
        Action::Ignore => db
            .execute(
                "INSERT OR REPLACE INTO version_matches VALUES(min(?1,?2),max(?1,?2),1)",
                [id, other],
            )
            .map(|_| ()),
        Action::Remove => unreachable!(),
    }) {
        reload(a);
    }
    crate::track_edit::open_versions(a, id);
}

fn check(k: &Kit, label: &str, value: bool, f: impl Fn(&mut App) + 'static) -> El {
    row()
        .center_y()
        .gap(6.)
        .child(
            Checkbox::new(value)
                .on_toggle(f)
                .build(k)
                .label(label.to_owned()),
        )
        .child(ui::copy(label, k).wrap().shrink())
}
fn button(k: &Kit, label: &str, f: impl Fn(&mut App) + 'static) -> El {
    ui::action(label)
        .control_size(ControlSize::Small)
        .on_press(f)
        .build(k)
}
const SPLIT_ICON: rune::Icon = rune::Icon::svg(
    "split-audio-version",
    r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M12 21v-6L4 7m0 5V7h5M12 15l8-8m-5 0h5v5"/></svg>"#,
);

fn timeline(a: &App, k: &Kit, i: usize, f: &File) -> El {
    use audio_ui::waveform;
    let l = a.language();
    let wave = f.wave.as_ref();
    let Some(analysis) = wave
        .and_then(|w| w.result.as_ref())
        .filter(|r| !r.duration.is_zero())
    else {
        return waveform::pending(k, l, wave.is_none_or(|w| w.loading()));
    };
    let duration = analysis.duration;
    let position = f
        .scrub
        .or_else(|| a.audio.candidate_position(Path::new(&f.path)))
        .unwrap_or_default()
        .min(duration);
    let path = f.path.clone();
    let canvas = waveform::view(
        k,
        l,
        analysis.envelope.clone(),
        position.as_secs_f32() / duration.as_secs_f32(),
        waveform::PLAYER_HEIGHT,
        0.,
        waveform::peak_scale(&analysis.envelope),
    )
    .key(format!("version-waveform-{i}"))
    .cursor(rune::Cursor::Pointer)
    .on_drag(move |a: &mut App, drag, _| {
        let Some(file) = a
            .music
            .versions
            .editor
            .as_mut()
            .and_then(|e| e.files.get_mut(i))
            .filter(|f| f.path == path)
        else {
            return;
        };
        if drag.cancelled() || drag.w <= 0. {
            file.scrub = None;
            return;
        }
        let target = duration
            .mul_f64(f64::from((drag.x / drag.w).clamp(0., 1.)))
            .min(duration.saturating_sub(Duration::from_millis(1)));
        if drag.phase != rune::Phase::Up {
            file.scrub = Some(target);
            return;
        }
        file.scrub = None;
        if let Ok((_, settings)) = &a.catalog {
            a.audio
                .candidate_preview(Path::new(&path), settings, Some(target));
        }
    });
    row()
        .w_full()
        .center_y()
        .gap(8.)
        .child(col().grow(1.).min_w(0.).child(canvas))
        .child(
            text(audio_ui::duration_label(Some(position)))
                .font(k.ty.ui)
                .color(k.c.text_base)
                .key(format!("version-clock-{i}")),
        )
}

fn file_row(a: &App, k: &Kit, e: &Editor, i: usize, f: &File) -> El {
    let l = a.language();
    let path = Path::new(&f.path);
    let reveal = path.to_owned();
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let action = |s: &str, op| {
        let icon = match op {
            Action::Favorite => &music_ui::STAR_FILLED,
            Action::Split | Action::Ignore => &SPLIT_ICON,
            Action::Merge => &crate::track_edit::VERSIONS_ICON,
            Action::Remove => &music_ui::TRASH_ICON,
        };
        let button = ui::action(s).icon(icon);
        let button = match op {
            Action::Merge => button.variant(ButtonVariant::Submit),
            Action::Ignore => button,
            _ => button.control_size(ControlSize::Small),
        };
        button.on_press(move |a: &mut App| act(a, i, op)).build(k)
    };
    // The main file shares its draft with the Information tab.
    let main = i == 0 && f.owner == e.id;
    let value = if main {
        a.music.track_form.as_ref().unwrap().sound_quality
    } else {
        f.quality
    };
    let mut controls = row()
        .center_y()
        .gap(6.)
        .flex_wrap()
        .child(text(quality(l)).font(k.ty.ui).color(k.c.text_muted))
        .child(
            music_ui::labeled_stars(a, k, quality(l), value, move |a, v| {
                if main {
                    a.music.track_form.as_mut().unwrap().sound_quality = v;
                } else {
                    a.music.versions.editor.as_mut().unwrap().files[i].quality = v;
                }
            })
            .key(format!("sound-quality-{i}")),
        );
    if f.owner != e.id {
        let actions = row()
            .center_y()
            .gap(6.)
            .flex_wrap()
            .child(
                action(l.tr("Group", "Regrouper", "Agrupar"), Action::Merge)
                    .key(format!("merge-version-{i}")),
            )
            .child(
                action(
                    l.tr(
                        "Different recording",
                        "Autre enregistrement",
                        "Otra grabación",
                    ),
                    Action::Ignore,
                )
                .key(format!("ignore-version-{i}")),
            );
        controls = col().gap(8.).child(controls).child(actions);
    } else if i != 0 {
        controls = controls
            .child(
                action(
                    l.tr(
                        "Set favorite",
                        "Définir comme favorite",
                        "Marcar como favorita",
                    ),
                    Action::Favorite,
                )
                .key(format!("favorite-version-{i}")),
            )
            .child(action(
                l.tr("Separate", "Séparer", "Separar"),
                Action::Split,
            ));
    }
    if f.owner == e.id && e.files.iter().any(|v| v.owner == e.id && v.path != f.path) {
        let busy = a.audio.broadcast.current().is_some()
            || !a.audio.can_reset(a)
            || a.music.versions.worker.is_some();
        let mut actions = row().center_y().gap(8.).flex_wrap();
        if i == 0 {
            let id = e.id;
            let favorite = f.path.clone();
            actions = actions.child(
                ui::action(l.tr(
                    "Delete other versions",
                    "Supprimer les autres versions",
                    "Eliminar las demás versiones",
                ))
                .icon(&music_ui::TRASH_ICON)
                .variant(ButtonVariant::Danger)
                .control_size(ControlSize::Small)
                .disabled(busy || !e.files.iter().skip(1).any(|v| v.owner == id && !v.restored))
                .on_press(move |a: &mut App| {
                    a.audio.stop_candidate_preview();
                    prepare(a, Scope::Others(id, favorite.clone()));
                })
                .build(k)
                .key("delete-other-versions"),
            );
        }
        actions = actions.child(
            ui::action(if i == 0 {
                l.tr(
                    "Delete favorite",
                    "Supprimer la favorite",
                    "Eliminar la favorita",
                )
            } else {
                l.tr(
                    "Delete this version",
                    "Supprimer cette version",
                    "Eliminar esta versión",
                )
            })
            .icon(&music_ui::TRASH_ICON)
            .variant(ButtonVariant::Danger)
            .control_size(ControlSize::Small)
            .disabled(busy || f.restored)
            .on_press(move |a: &mut App| act(a, i, Action::Remove))
            .build(k)
            .key(format!("delete-version-{i}")),
        );
        controls = col()
            .gap(8.)
            .child(controls)
            .child(actions)
            .children(f.restored.then(|| {
                ui::copy(
                    l.tr(
                        "This version is protected because it has a restoration.",
                        "Cette version est protégée car elle possède une copie restaurée.",
                        "Esta versión está protegida porque tiene una copia restaurada.",
                    ),
                    k,
                )
                .wrap()
            }));
    }
    version_section(k, l, i == 0 && f.owner == e.id)
        .key(format!("audio-file-{i}"))
        .children(f.duplicate_of.map(|first| {
            let label = if first == 0 {
                l.tr(
                    "Identical copy of the favorite",
                    "Copie identique à la favorite",
                    "Copia idéntica a la favorita",
                )
                .to_owned()
            } else {
                let original = Path::new(&e.files[first].path)
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy();
                format!(
                    "{} {original}",
                    l.tr(
                        "Identical copy of",
                        "Copie identique de",
                        "Copia idéntica de"
                    )
                )
            };
            ui::copy(label, k)
                .wrap()
                .color(k.c.text_accent)
                .key(format!("identical-copy-{i}"))
        }))
        .children((f.owner != e.id).then(|| {
            let t = a
                .catalog
                .as_ref()
                .ok()
                .and_then(|(c, _)| c.find_track(f.owner));
            let label = t
                .map(|t| {
                    format!(
                        "{} · {} · {} · {}",
                        t.title,
                        t.primary,
                        t.singers.join(", "),
                        t.date
                    )
                })
                .unwrap_or_default();
            ui::copy(
                format!(
                    "{} : {label}",
                    l.tr(
                        "Possible match",
                        "Correspondance possible",
                        "Posible coincidencia"
                    )
                ),
                k,
            )
        }))
        .child(
            row()
                .center_y()
                .gap(8.)
                .child(audio_ui::candidate_preview_button(a, path, i))
                .child(
                    col()
                        .grow(1.)
                        .min_w(0.)
                        .child(
                            text(name.to_string())
                                .truncate()
                                .font(k.ty.body_medium)
                                .color(k.c.text_base)
                                .help(f.path.clone()),
                        )
                        .child(text(&f.details).font(k.ty.ui).color(k.c.text_muted)),
                )
                .child(button(
                    k,
                    l.tr("Show file", "Afficher le fichier", "Mostrar archivo"),
                    move |a| a.audio.reveal(&reveal, l),
                )),
        )
        .children(audio_ui::candidate_preview_error(a, path))
        .child(timeline(a, k, i, f))
        .child(
            row()
                .gap(8.)
                .child(
                    TextInput::new(&f.name)
                        .placeholder(l.tr(
                            "Version name",
                            "Nom de la version",
                            "Nombre de la versión",
                        ))
                        .width(None)
                        .on_edit(move |a: &mut App| {
                            &mut a.music.versions.editor.as_mut().unwrap().files[i].name
                        })
                        .build(k)
                        .key("name")
                        .grow(1.),
                )
                .child(
                    TextInput::new(&f.note)
                        .placeholder(l.tr(
                            "Sound notes",
                            "Commentaire audio",
                            "Comentario de audio",
                        ))
                        .width(None)
                        .on_edit(move |a: &mut App| {
                            &mut a.music.versions.editor.as_mut().unwrap().files[i].note
                        })
                        .build(k)
                        .key("note")
                        .grow(1.),
                ),
        )
        .child(controls)
        .children((i == 0 && e.files.iter().any(|other| other.owner == e.id
            && other.path != f.path && other.duplicate_of.is_none())).then(|| {
            let label = l.tr("Remove from “To compare”", "Retirer de « À comparer »", "Quitar de « Por comparar »");
            row().gap(8.).w_full()
                .child(Checkbox::new(e.compared).on_toggle(|a: &mut App| {
                    if let Some(editor) = &mut a.music.versions.editor {
                        editor.compared = !editor.compared;
                    }
                }).build(k).key("remove-from-comparison").label(label))
                .child(col().gap(2.).grow(1.).min_w(0.)
                    .child(text(label).font(k.ty.body_medium).color(k.c.text_base))
                    .child(ui::copy(l.tr(
                        "All files are kept. Other versions can then be moved to Trash during bulk cleanup, with your confirmation.",
                        "Aucun fichier supprimé. Les autres versions seront proposées au nettoyage en lot, avec confirmation.",
                        "Se conservan todos los archivos. La limpieza en lote podrá mover las demás versiones a la papelera con tu confirmación."
                    ),k).wrap()))
        }))
}

pub fn group_label(l: Language) -> &'static str {
    l.tr(
        "Group as audio versions",
        "Regrouper en versions audio",
        "Agrupar como versiones de audio",
    )
}

fn selection(a: &App) -> Vec<i64> {
    let mut ids = a.music.selected_ids();
    let mut seen = HashSet::new();
    ids.retain(|id| seen.insert(*id));
    ids
}

pub fn can_group(a: &App) -> bool {
    let Ok((catalog, _)) = &a.catalog else {
        return false;
    };
    let ids = selection(a);
    ids.len() > 1
        && a.audio.broadcast.current().is_none()
        && a.audio.can_reset(a)
        && a.music.versions.worker.is_none()
        && ids
            .iter()
            .all(|id| catalog.find_track(*id).is_some_and(eligible))
}

pub fn request_group(a: &mut App) {
    if can_group(a) {
        a.music.versions.grouping = Some(selection(a));
    }
}

fn compatible(tracks: &[&Track]) -> bool {
    let Some(first) = tracks.first() else {
        return false;
    };
    let date = tracks
        .iter()
        .map(|t| t.date.as_str())
        .max_by_key(|s| s.len())
        .unwrap_or_default();
    let singers = tracks
        .iter()
        .find(|t| !t.singers.is_empty())
        .map(|t| &t.singers);
    tracks.iter().all(|t| {
        t.track_type == first.track_type
            && t.primary_orchestra_id == first.primary_orchestra_id
            && date.starts_with(&t.date)
            && t.is_instrumental() == first.is_instrumental()
            && (t.singers.is_empty() || Some(&t.singers) == singers)
    })
}

fn version_section(k: &Kit, l: Language, favorite: bool) -> El {
    let section = col().gap(6.).w_full().padding(10.);
    if !favorite {
        return section;
    }
    let surface = k.c.layer_01.mix(k.c.text_accent, 0.08);
    let accent = crate::appearance::contrasting_tint(k.c.text_accent, surface, 4.5);
    section
        .fill(surface)
        .border(1.5, k.c.text_accent)
        .radius(8.)
        .child(
            row()
                .center_y()
                .gap(6.)
                .key("favorite-heading")
                .child(rune::icon(&music_ui::STAR_FILLED, 17.).color(accent))
                .child(
                    text(l.tr("Favorite version", "Version favorite", "Versión favorita"))
                        .font(k.ty.body_medium)
                        .color(accent),
                ),
        )
}

fn group_dialog(a: &App, k: &Kit, ids: &[i64], layers: &mut Vec<El>) {
    let Ok((catalog, _)) = &a.catalog else { return };
    let l = a.language();
    let tracks: Vec<_> = ids
        .iter()
        .filter_map(|id| catalog.find_track(*id))
        .collect();
    let valid = tracks.len() == ids.len() && compatible(&tracks);
    let list = col()
        .w_full()
        .gap(10.)
        .scroll(ScrollSpec::default())
        .min_h(0.)
        .shrink()
        .h((ids.len() as f32 * 72. + 28.).min(340.))
        .key("group-files")
        .children(tracks.iter().enumerate().map(|(i, t)| {
            let path = t.file_path.as_deref().unwrap_or(Path::new(""));
            let file = row()
                .center_y()
                .gap(10.)
                .child(
                    col()
                        .grow(1.)
                        .min_w(0.)
                        .child(
                            text(format!("{} · {} · {}", t.title, t.primary, t.date))
                                .font(k.ty.body_medium)
                                .color(k.c.text_base)
                                .truncate(),
                        )
                        .child(
                            text(
                                path.file_name()
                                    .unwrap_or_default()
                                    .to_string_lossy()
                                    .to_string(),
                            )
                            .font(k.ty.ui)
                            .color(k.c.text_muted)
                            .truncate()
                            .help(path.display().to_string()),
                        ),
                )
                .children((i != 0).then(|| {
                    ui::action(l.tr(
                        "Set favorite",
                        "Définir comme favorite",
                        "Marcar como favorita",
                    ))
                    .icon(&music_ui::STAR_FILLED)
                    .control_size(ControlSize::Small)
                    .on_press(move |a: &mut App| {
                        if let Some(ids) = &mut a.music.versions.grouping {
                            ids.swap(0, i)
                        }
                    })
                    .build(k)
                    .key(format!("group-favorite-{i}"))
                }));
            version_section(k, l, i == 0)
                .key(format!("group-file-{}", t.id))
                .child(file)
        }));
    Dialog::new("group-versions",group_label(l)).open(true).fit().width(700.).close_label(l.close())
        .on_close(|a:&mut App|a.music.versions.grouping=None)
        .child(col().padding(16.).gap(14.).min_h(0.).shrink()
            .child(ui::copy(if valid {l.tr(
                "Only group files of the same recording. Playlists and tandas will use the favorite. All files are kept.",
                "Ne regroupez que les fichiers du même enregistrement. Les playlists et tandas utiliseront la favorite. Tous les fichiers seront conservés.",
                "Agrupa solo archivos de la misma grabación. Las playlists y tandas usarán la favorita. Se conservarán todos los archivos.")
            }else{l.tr("Check the orchestra, style, date and singers before grouping.","Vérifiez l’orchestre, le style, la date et les chanteurs avant de regrouper.","Comprueba la orquesta, el estilo, la fecha y los cantantes antes de agrupar.")},k).wrap())
            .child(list.scroll_bar_styled(rune_kit::ScrollBarStyle::from_kit(k).always_visible()))
            .child(row().justify_end().gap(8.)
                .child(ui::action(l.cancel()).on_press(|a:&mut App|a.music.versions.grouping=None)
                    .build(k).key("cancel-group-versions"))
                .child(ui::action(l.tr("Group","Regrouper","Agrupar")).icon(&crate::track_edit::VERSIONS_ICON)
                    .variant(ButtonVariant::Submit).disabled(!valid || !can_group(a))
                    .on_press(|a:&mut App|{
                        if !can_group(a){return}
                        let Some(ids)=a.music.versions.grouping.take() else{return};
                        let owner=ids[0];
                        if change(a,|db|{
                            for &id in &ids[1..] {super::merge(db,owner,id)?;}
                            Ok(())
                        }){
                            a.music.clear_selection();
                            reload(a);
                            crate::track_edit::open_versions(a,owner);
                        }
                    }).build(k).key("confirm-group-versions"))))
        .build(k,layers);
}

pub fn dialog(a: &App, layers: &mut Vec<El>) {
    let k = &a.dialog_kit();
    let l = a.language();
    if let Some(ids) = &a.music.versions.grouping {
        group_dialog(a, k, ids, layers);
        return;
    }
    if a.music.versions.cleaning.is_some() {
        Dialog::new(
            "cleaning-versions",
            l.tr(
                "Moving files to Trash",
                "Déplacement des fichiers dans la corbeille",
                "Moviendo archivos a la papelera",
            ),
        )
        .open(true)
        .fit()
        .click_outside(false)
        .child(crate::loading::dancers(k))
        .build(k, layers);
        return;
    }
    if let Some(c) = &a.music.versions.confirm {
        confirm(a, k, c, layers);
    }
}

pub fn fields(a: &App) -> El {
    let k = &a.dialog_kit();
    let l = a.language();
    let Some(e) = &a.music.versions.editor else {
        return ui::copy(
            l.tr(
                "Files unavailable",
                "Fichiers indisponibles",
                "Archivos no disponibles",
            ),
            k,
        );
    };
    let list = col()
        .padding(12.)
        .gap(10.)
        .w_full()
        .key("audio-files")
        .child(
            text(&e.title)
                .font(k.ty.body_medium)
                .color(k.c.text_base)
                .truncate(),
        )
        .children(
            e.files
                .iter()
                .enumerate()
                .map(|(i, f)| file_row(a, k, e, i, f)),
        );
    list.children(a.music.versions.worker.is_some().then(|| {
        ui::copy(
            l.tr(
                "Checking files",
                "Vérification des fichiers",
                "Verificando archivos",
            ),
            k,
        )
    }))
}

pub(super) fn toggle_grouping(a: &mut App) {
    let l = a.language();
    let Ok((_, s)) = &a.catalog else { return };
    let active = !enabled(&s.db, "group_versions").unwrap_or(true);
    let mut report = super::Report::default();
    if change(a, |db| {
        report = super::set_grouping(db, active)?;
        Ok(())
    }) && active
    {
        reload(a);
        a.notify(super::summary(l, report.redirects.len(), report.review));
    }
}

pub fn settings(a: &App, k: &Kit, can_run: bool) -> El {
    let l = a.language();
    let mut section = col()
        .gap(10.)
        .child(text(title(l)).font(k.ty.body_medium).color(k.c.text_base));
    let Ok((_, s)) = &a.catalog else {
        return section;
    };
    if let Ok((tracks, files, pending)) = s.db.query_row(
        "SELECT count(DISTINCT v.track_id),count(*),
        (SELECT count(*) FROM versions_to_compare)
        FROM audio_versions v",
        [],
        |r| {
            Ok((
                r.get::<_, usize>(0)?,
                r.get::<_, usize>(1)?,
                r.get::<_, usize>(2)?,
            ))
        },
    ) {
        section = section.child(ui::copy(
            format!(
                "{} : {tracks} · {} : {files} · {} : {pending}",
                labels(l)[0],
                l.tr(
                    "Extra files",
                    "Fichiers supplémentaires",
                    "Archivos adicionales"
                ),
                labels(l)[1]
            ),
            k,
        ));
    }
    let busy = a.music.versions.worker.is_some();
    let can_run = can_run && !busy;
    section=section.child(rune_kit::Switch::new(enabled(&s.db,"group_versions").unwrap_or(true))
        .label(l.tr("Automatically group duplicates","Regrouper automatiquement les doublons","Agrupar duplicados automáticamente"))
        .standard().disabled(!can_run || a.audio.broadcast.current().is_some())
        .on_toggle(toggle_grouping).build(k).key("group_versions"))
        .child(ui::copy(l.tr(
            "Groups matching recordings in your library and future imports. All files are kept. Turning this off keeps existing groups.",
            "Regroupe les enregistrements identiques de la bibliothèque et des prochains imports. Tous les fichiers sont conservés. Désactiver cette option laisse les groupes existants en place.",
            "Agrupa grabaciones coincidentes de la biblioteca y futuras importaciones. Se conservan todos los archivos. Al desactivar la opción, los grupos se mantienen."
        ),k));
    {
        let key = "version_count";
        let label = l.tr(
            "Show version count",
            "Afficher le nombre de versions",
            "Mostrar el número de versiones",
        );
        let v = enabled(&s.db, key).unwrap_or(true);
        section = section.child(
            check(k, label, v, move |a| {
                change(a, |db| {
                    db.execute(
                        "INSERT OR REPLACE INTO settings(key,value) VALUES(?1,?2)",
                        params![key, (!v).to_string()],
                    )?;
                    Ok(())
                });
            })
            .key(key),
        )
    }
    section
        .children(busy.then(|| {
            button(
                k,
                l.tr("Cancel analysis", "Annuler l’analyse", "Cancelar análisis"),
                |a| a.music.versions.worker = None,
            )
        }))
        .child(
            row()
                .gap(8.)
                .flex_wrap()
                .child(
                    ui::action(l.tr(
                        "Find duplicates",
                        "Rechercher les doublons",
                        "Buscar duplicados",
                    ))
                    .disabled(!can_run)
                    .on_press(|a: &mut App| {
                        if change(a, |db| super::group(db, &HashMap::new(), true).map(|_| ())) {
                            audio_ui::close_dialog(a);
                            select(a, 2);
                            let files = a
                                .catalog
                                .as_ref()
                                .unwrap()
                                .0
                                .music_tracks
                                .iter()
                                .filter(|t| eligible(t))
                                .filter_map(|t| {
                                    Some((t.id, t.file_path.as_ref()?.to_str()?.to_owned()))
                                })
                                .collect();
                            start(a, move |_, cancel| {
                                Ok(Outcome::Matches(super::acoustic::search(files, cancel)))
                            });
                        }
                    })
                    .build(k)
                    .key("find-versions"),
                )
                .child(button(
                    k,
                    l.tr(
                        "Manage versions",
                        "Gérer les versions",
                        "Gestionar versiones",
                    ),
                    |a| {
                        audio_ui::close_dialog(a);
                        select(a, 0)
                    },
                ))
                .child(
                    ui::action(l.tr(
                        "Delete non-favorites",
                        "Supprimer les versions non favorites",
                        "Eliminar versiones no favoritas",
                    ))
                    .disabled(!can_run)
                    .on_press(|a: &mut App| prepare(a, Scope::Compared))
                    .build(k)
                    .key("clean-versions"),
                ),
        )
}

fn prepare(a: &mut App, scope: Scope) {
    start(a, move |db, _| {
        Ok(Outcome::Plan(cleanup::plan(db, &scope)?, scope))
    });
}
fn confirm(a: &App, k: &Kit, c: &Confirmation, layers: &mut Vec<El>) {
    let l = a.language();
    let count = c.items.len();
    let in_editor = !matches!(c.scope, Scope::Compared);
    let others = matches!(c.scope, Scope::Others(..));
    let size = c.items.iter().map(|i| i.bytes).sum::<u64>() as f64 / 1e6;
    let tracks = c.tracks;
    let label = l.tr(
        "Move to Trash",
        "Mettre à la corbeille",
        "Mover a la papelera",
    );
    let list = col()
        .gap(8.)
        .scroll(ScrollSpec::default())
        .key("trash-files")
        .min_h(0.)
        .shrink()
        .h(if count == 1 { 220. } else { 260. });
    let (heading, message, list) = if in_editor {
        let item = &c.items[0];
        let message = if item.promote {
            l.tr(
                "The new favorite will automatically replace this version in every tanda and playlist. The track will keep its position.",
                "La nouvelle favorite remplacera automatiquement cette version dans toutes les tandas et playlists. Le morceau gardera sa place.",
                "La nueva favorita sustituirá automáticamente a esta versión en todas las tandas y listas. El tema conservará su posición.",
            )
        } else {
            l.tr(
                "All tandas and playlists will keep using the current favorite. The track will keep its position.",
                "Toutes les tandas et playlists continueront d’utiliser la favorite actuelle. Le morceau gardera sa place.",
                "Todas las tandas y listas seguirán usando la favorita actual. El tema conservará su posición.",
            )
        };
        let kept = if item.promote {
            l.tr("New favorite", "Nouvelle favorite", "Nueva favorita")
        } else {
            l.tr("Favorite kept", "Favorite conservée", "Favorita conservada")
        };
        let list = list
            .child(
                row()
                    .center_y()
                    .gap(6.)
                    .child(rune::icon(&music_ui::STAR_FILLED, 16.).color(k.c.text_accent))
                    .child(text(kept).font(k.ty.body_medium).color(k.c.text_base)),
            )
            .child(ui::copy(&item.keep, k).wrap_anywhere().key("version-kept"))
            .child(
                row()
                    .center_y()
                    .gap(6.)
                    .child(rune::icon(&music_ui::TRASH_ICON, 16.).color(k.c.danger.fg))
                    .child(
                        text(if others {
                            format!(
                                "{} ({count})",
                                l.tr(
                                    "Files going to Trash",
                                    "Fichiers à mettre à la corbeille",
                                    "Archivos que irán a la papelera"
                                )
                            )
                        } else {
                            l.tr(
                                "File going to Trash",
                                "Fichier mis à la corbeille",
                                "Archivo que irá a la papelera",
                            )
                            .to_owned()
                        })
                        .font(k.ty.body_medium)
                        .color(k.c.danger.fg),
                    ),
            )
            .child(
                ui::copy(&item.path, k)
                    .wrap_anywhere()
                    .key("version-removed"),
            )
            .children(
                c.items
                    .iter()
                    .skip(1)
                    .map(|i| ui::copy(&i.path, k).wrap_anywhere()),
            );
        let heading = if others {
            l.tr(
                "Delete other versions?",
                "Supprimer les autres versions ?",
                "¿Eliminar las demás versiones?",
            )
        } else {
            l.tr(
                "Delete this version?",
                "Supprimer cette version ?",
                "¿Eliminar esta versión?",
            )
        };
        (heading, message, list)
    } else {
        (label,l.tr(
            "Only completed comparisons are included. Favorites are kept.",
            "Seules les comparaisons terminées sont incluses. Les tandas et playlists conserveront les versions favorites.",
            "Solo comparaciones terminadas. Se conservan las favoritas.",
        ),list.children(c.items.iter().map(|i| ui::copy(&i.path, k).wrap_anywhere())))
    };
    let list = list
        .children((!c.memberships.is_empty()).then(|| {
            text(l.tr(
                "Tandas and playlists preserved",
                "Tandas et playlists conservées",
                "Tandas y listas conservadas",
            ))
            .font(k.ty.body_medium)
            .color(k.c.text_base)
        }))
        .children(music_ui::membership_summary(&c.memberships, k));
    Dialog::new("trash-versions",heading).open(true).fit().width(640.).close_label(l.close())
        .on_close(|a:&mut App|a.music.versions.confirm=None)
        .child(col().min_h(0.).shrink().padding(16.).gap(12.)
            .child(ui::copy(message,k).font(k.ty.body_medium).color(k.c.text_base).wrap().key("version-impact"))
            .children((!in_editor).then(||ui::copy(format!("{tracks} {} · {count} {} · {size:.1} MB",l.tr("tracks","morceaux","temas"),l.tr("files","fichiers","archivos")),k)))
            .child(list.scroll_bar_styled(rune_kit::ScrollBarStyle::from_kit(k).always_visible()))
            .child(check(k,if in_editor {l.tr("Move the listed selection to Trash and save track settings.","Mettre la sélection à la corbeille et enregistrer les réglages de la piste.","Mover la selección a la papelera y guardar los ajustes de la pista.")}else{l.tr("I understand these audio files will be deleted and moved to Trash.","Je comprends que ces fichiers audio seront supprimés et déplacés dans la corbeille.","Entiendo que estos archivos de audio se eliminarán y se moverán a la papelera.")},c.checked,|a|{
                let c=a.music.versions.confirm.as_mut().unwrap();c.checked=!c.checked;
            }))
            .children(a.audio.broadcast.current().is_some().then(||ui::copy(l.tr("Wait for the broadcast to end.","Attendez la fin de la diffusion.","Espera al final de la emisión."),k)))
            .child(ui::action(label).icon(&music_ui::TRASH_ICON).variant(ButtonVariant::Danger).disabled(!c.checked||a.audio.broadcast.current().is_some()||!a.audio.can_reset(a)).on_press(|a:&mut App|{
                let c=a.music.versions.confirm.take().unwrap();
                if !c.checked||a.audio.broadcast.current().is_some(){return}
                if !matches!(c.scope, Scope::Compared) && (a.music.versions.editor.as_ref().map(|e|e.id)!=Some(c.items[0].id) || !crate::track_edit::save_versions(a)) {return}
                if let Ok((_,s))=&a.catalog{
                    let database=s.database_path().to_owned();
                    let wake=a.audio.waker.clone();
                    let (sender,receiver)=mpsc::channel();
                    match std::thread::Builder::new().name("version-cleanup".into()).spawn(move||{
                        let result=catalog::connect(&database).map_err(|e|e.to_string())
                            .and_then(|mut db|cleanup::run(&mut db,&c.items,&c.scope).map_err(|e|e.to_string()));
                        let _=sender.send(result);
                        if let Some(wake)=wake{wake()}
                    }){
                        Ok(_)=>a.music.versions.cleaning=Some(receiver),
                        Err(e)=>error(a,e),
                    }
                }
            }).build(k))).build(k,layers);
}
