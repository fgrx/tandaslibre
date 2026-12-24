use super::{ui, App, Button, ButtonVariant, TrackForm, FIELDS_PADDING};
use super::{IconButton, ScrollBar, ScrollBarStyle, SettingsTab};
use crate::audio_ui::{local_models, PreviewTrack};
use crate::{
    appearance::{contrast, readable_tint},
    restoration::speech::{Cancellation, Cue, Output, Speech},
};
use rune::{col, row, text, El, Icon};
use rune_kit::{ControlSize, IconButtonVariant, Kit, TextArea};
use rusqlite::{Connection, OptionalExtension};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};

pub(crate) const ICON: Icon = Icon::svg(
    "track-lyrics",
    r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><rect x="9" y="2" width="6" height="12" rx="3"/><path d="M5 10v1a7 7 0 0 0 14 0v-1M12 18v4M9 22h6"/></svg>"#,
);

// The catalog is exported and backed up. Keep private text in a separate database.
pub(crate) fn database_path(catalog: &Path) -> PathBuf {
    catalog.with_extension("lyrics.sqlite")
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct Recording {
    database: PathBuf,
    key: Vec<u8>,
}

impl Recording {
    fn path_key(path: &Path) -> Vec<u8> {
        let mut key = b"path:".to_vec();
        key.extend_from_slice(path.as_os_str().as_encoded_bytes());
        key
    }

    fn new(settings: &super::Settings, path: &Path) -> Self {
        // Reuse the library's audio identity across moves, without hashing audio on the UI thread.
        let hash = settings.db.query_row(
            "SELECT hash FROM audio_fingerprints WHERE path=?1",
            [path.to_string_lossy().as_ref()],
            |row| row.get::<_, Vec<u8>>(0),
        );
        let key = hash.unwrap_or_else(|_| Self::path_key(path));
        Self {
            database: database_path(settings.database_path()),
            key,
        }
    }

    fn load(&self) -> anyhow::Result<Vec<String>> {
        Ok(self.load_output()?.lines())
    }

    fn load_output(&self) -> anyhow::Result<Output> {
        if !self.database.try_exists()? {
            return Ok(Output::Lines(Vec::new()));
        }
        let db = Connection::open_with_flags(&self.database, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        if !db.table_exists(None,"transcriptions")? {
            return Ok(Output::Lines(Vec::new()));
        }
        let text = db
            .query_row(
                "SELECT lines FROM transcriptions WHERE recording=?1",
                [&self.key],
                |r| r.get::<_, String>(0),
            )
            .optional()?;
        Ok(text
            .map(|s| serde_json::from_str(&s))
            .transpose()?
            .unwrap_or_else(|| Output::Lines(Vec::new())))
    }

    fn save(&self, lines: &[String]) -> anyhow::Result<()> {
        self.store(&Output::Lines(lines.to_vec()))
    }

    fn store(&self, output: &Output) -> anyhow::Result<()> {
        let db = Connection::open(&self.database)?;
        db.execute_batch("CREATE TABLE IF NOT EXISTS transcriptions(recording BLOB PRIMARY KEY, lines TEXT NOT NULL)")?;
        if output.is_empty() {
            db.execute("DELETE FROM transcriptions WHERE recording=?1", [&self.key])?;
        } else {
            db.execute(
                "INSERT OR REPLACE INTO transcriptions VALUES(?1,?2)",
                rusqlite::params![self.key, serde_json::to_string(output)?],
            )?;
        }
        Ok(())
    }
}

#[derive(Default)]
pub(crate) struct DisplayLyrics {
    pub lines: Vec<String>,
    pub cues: Vec<Cue>,
}

pub(crate) fn for_display(settings: &super::Settings, path: &Path) -> DisplayLyrics {
    if let Some(lines)=crate::karaoke::saved_lines(settings,path) {
        return DisplayLyrics {lines,cues:Vec::new()};
    }
    let Ok(output) = Recording::new(settings, path).load_output() else {
        return DisplayLyrics::default();
    };
    let lines = output.lines();
    let cues = match output {
        Output::Timed(cues) if cues.iter().all(|cue| {
            cue.start.is_finite() && cue.end.is_finite() && cue.start >= 0.0 && cue.end > cue.start
        }) => cues,
        _ => Vec::new(),
    };
    DisplayLyrics { lines, cues }
}

#[derive(Default)]
pub(crate) struct Session {
    preview: Option<(PreviewTrack, State)>,
    // Both views share the same unsaved text, even when playback changes tracks.
    drafts: std::collections::HashMap<Recording, rune::TextEdit>,
}

impl Session {
    #[cfg(test)]
    pub(crate) fn simulate_translation(&mut self, lines: Vec<String>) {
        let (tx, rx) = mpsc::channel();
        tx.send(Some(Output::Lines(lines))).unwrap();
        self.preview.as_mut().unwrap().1.pending = Some(Job { rx, cancellation: Cancellation::default() });
    }

    #[cfg(test)]
    pub(crate) fn simulate_legacy_lyrics(&mut self,lines:Vec<String>) {
        let state=&mut self.preview.as_mut().unwrap().1;
        state.recording.as_ref().unwrap().save(&lines).unwrap();
        state.original=lines;
    }

    pub(crate) fn close(&mut self) {
        self.preview = None;
    }
}

struct Job {
    rx: Receiver<Option<Output>>,
    cancellation: Cancellation,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.cancellation.cancel();
    }
}

#[derive(Default)]
pub(super) struct State {
    recording: Option<Recording>,
    path: PathBuf,
    karaoke: bool,
    translation_options: bool,
    original: Vec<String>,
    translation: Vec<String>,
    pending: Option<Job>,
    message: Option<&'static str>,
}

impl State {
    fn load(settings: &super::Settings, path: &Path) -> Self {
        let recording = Recording::new(settings, path);
        let timed = crate::karaoke::saved_lines(settings,path);
        let karaoke=timed.is_some();
        let result = timed.map_or_else(||recording.load(),Ok);
        let message = result.is_err().then(|| {
            settings.language().tr(
                "Could not read saved lyrics.",
                "Lecture des paroles enregistrées impossible.",
                "No se pudo leer la letra guardada.",
            )
        });
        let original = result.unwrap_or_default();
        Self {
            recording: Some(recording),
            path: path.into(),
            karaoke,
            original,
            message,
            ..Self::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog;

    #[test]
    fn audience_lyrics_accept_old_text_and_keep_valid_cues_until_edited() {
        let directory = tempfile::tempdir().unwrap();
        let library = directory.path().join("library.sqlite");
        catalog::seed_user_tracks(&library, &[-2005925]).unwrap();
        let (_, settings) = catalog::open(&library).unwrap();
        let audio = directory.path().join("voice.wav");
        let recording = Recording::new(&settings, &audio);
        recording
            .store(&Output::Timed(vec![Cue {
                start: 5.0,
                end: 7.5,
                text: "Primera línea".into(),
            }]))
            .unwrap();
        let display = for_display(&settings, &audio);
        assert_eq!(display.lines, ["Primera línea"]);
        assert_eq!(display.cues[0].start, 5.0);
        recording.save(&["Primera línea corregida".into()]).unwrap();
        let display = for_display(&settings, &audio);
        assert_eq!(display.lines, ["Primera línea corregida"]);
        assert!(display.cues.is_empty());
    }

    #[test]
    fn legacy_lyrics_stay_private_and_available_without_karaoke() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("library.sqlite");
        catalog::seed_user_tracks(&path, &[-2005925]).unwrap();
        let app = App::new(catalog::open(&path));
        let audio = dir.path().join("voice.wav");
        let settings = &app.catalog.as_ref().unwrap().1;
        let state = State::load(settings, &audio);
        assert!(state.original.is_empty());
        let recording = state.recording.clone().unwrap();
        let lines = vec!["primera".to_owned(), "segunda".to_owned()];
        recording.save(&lines).unwrap();
        drop(app);
        let (_, settings) = catalog::open(&path).unwrap();
        assert!(!settings.db.table_exists(None, "transcriptions").unwrap());
        let mut loaded = State::load(&settings, &audio);
        assert_eq!(loaded.original, lines);
        assert!(!loaded.karaoke);
        loaded.translation.push("temporaire".into());
        drop(loaded);
        let form = State::load(&settings, &audio);
        assert_eq!(form.original, lines);
        assert!(form.translation.is_empty());
        assert!(State::load(&settings, &dir.path().join("other.wav")).original.is_empty());
        recording.save(&[]).unwrap();
        assert!(State::load(&settings, &audio).original.is_empty());
    }

    #[test]
    fn remove_legacy_lyrics_and_reopen_saved_original_without_translation() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("library.sqlite");
        catalog::seed_user_tracks(&path, &[-2005925]).unwrap();
        let (_, settings) = catalog::open(&path).unwrap();
        settings
            .db
            .execute_batch(
                "UPDATE tracks SET is_local=1, file_path='/music/voice.wav' WHERE id=-2005925;
             CREATE TABLE lyric_works(revision INTEGER PRIMARY KEY, verses TEXT);
             CREATE TABLE lyric_recordings(revision INTEGER REFERENCES lyric_works(revision));
             INSERT INTO lyric_works VALUES(1,'obsolete fixture');
             INSERT INTO lyric_recordings VALUES(1);
             INSERT INTO settings(key,value) VALUES('lyrics_version','1');",
            )
            .unwrap();
        let mut runtime = rune::App::new(ui::spec())
            .init(move || App::new(catalog::open(&path)))
            .headless_runtime((900., 700.), rune::Env::default());
        let reopened = &runtime.state.catalog.as_ref().unwrap().1.db;
        for table in ["lyric_recordings", "lyric_works"] {
            assert!(!reopened.table_exists(None, table).unwrap());
        }
        assert_eq!(
            settings
                .db
                .query_row(
                    "SELECT count(*) FROM settings WHERE key='lyrics_version'",
                    [],
                    |r| r.get::<_, i64>(0)
                )
                .unwrap(),
            0
        );
        super::super::open(&mut runtime.state, -2005925);
        runtime.frame(0.);
        let click = |rt: &mut rune::Runtime<App>, key| {
            let (x, y) = rt.find(key).unwrap();
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.3);
        };
        click(&mut runtime, "track-tab-lyrics");
        assert!(runtime.find("lyrics-transcribe").is_none());
        assert!(runtime.find("create-karaoke").is_some());
        let form = runtime.state.music.track_form.as_mut().unwrap();
        form.lyrics.original.push("test".into());
        let recording = form.lyrics.recording.clone().unwrap();
        recording.save(&form.lyrics.original).unwrap();
        form.lyrics.translation.push("test".into());
        assert!(!form.information_changed());
        click(&mut runtime, "track-tab-information");
        let state = &runtime.state.music.track_form.as_ref().unwrap().lyrics;
        assert!(state.original.is_empty() && state.translation.is_empty());
        click(&mut runtime, "track-tab-lyrics");
        let state = &runtime.state.music.track_form.as_ref().unwrap().lyrics;
        assert_eq!(state.original, ["test"]);
        assert!(state.translation.is_empty());
        let replace_text = |rt: &mut rune::Runtime<App>, value: &str| {
            click(rt, "lyrics-edit");
            click(rt, "lyrics-editor");
            rt.key(rune::KeyEvent {
                key: rune::Key::Command('a'),
                mods: rune::Mods { cmd: true, ..Default::default() },
            });
            rt.paste(value);
            rt.frame(0.3);
        };
        runtime.state.music.track_form.as_mut().unwrap().lyrics.translation.push("essai".into());
        replace_text(&mut runtime, "abandon");
        click(&mut runtime, "lyrics-edit-cancel");
        assert_eq!(recording.load().unwrap(), ["test"]);
        assert_eq!(runtime.state.music.track_form.as_ref().unwrap().lyrics.translation, ["essai"]);
        replace_text(&mut runtime, "Corazón\n\nsegunda línea");
        click(&mut runtime, "lyrics-save");
        let state = &runtime.state.music.track_form.as_ref().unwrap().lyrics;
        assert_eq!(state.original, ["Corazón", "", "segunda línea"]);
        assert_eq!(recording.load().unwrap(), state.original);
        assert!(state.translation.is_empty());
        click(&mut runtime, "lyrics-clear");
        assert!(recording.load().unwrap().is_empty());
        settings
            .db
            .execute(
                "UPDATE tracks SET instrumental_override=1 WHERE id=-2005925",
                [],
            )
            .unwrap();
        runtime.update(|app, _| super::super::open(app, -2005925));
        runtime.frame(0.3);
        assert!(runtime.find("track-tab-lyrics").is_none());
    }
}

fn views(app: &mut App) -> impl Iterator<Item = &mut State> {
    app.audio
        .lyrics
        .preview
        .iter_mut()
        .map(|(_, s)| s)
        .chain(app.music.track_form.iter_mut().map(|f| &mut f.lyrics))
}

fn busy(app: &App) -> bool {
    app
            .audio
            .lyrics
            .preview
            .as_ref()
            .is_some_and(|(_, s)| s.pending.is_some())
        || app
            .music
            .track_form
            .as_ref()
            .is_some_and(|f| f.lyrics.pending.is_some())
        || local_models::speech_installing(app)
}

fn start(app: &mut App, preview: bool, model: Speech) -> bool {
    if busy(app)
        || !app
            .catalog
            .as_ref()
            .is_ok_and(|(_, s)| s.local_ai() == Some(true))
        || !model.ready()
    {
        return false;
    }
    let wake = app.audio.waker.clone();
    let state = if preview {
        app.audio.lyrics.preview.as_mut().map(|(_, s)| s)
    } else {
        app.music.track_form.as_mut().map(|f| &mut f.lyrics)
    };
    let Some(state) = state else { return false };
    let path = state.path.clone();
    let input = state.original.clone();
    let (tx, rx) = mpsc::channel();
    let cancel = Cancellation::default();
    let job = Job {
        rx,
        cancellation: cancel.clone(),
    };
    state.message = None;
    state.pending = Some(job);
    std::thread::spawn(move || {
        // Never forward process output to diagnostics.
        let _ = tx.send(model.run(&path, &input, &cancel).ok());
        if let Some(wake) = wake {
            wake();
        }
    });
    true
}

pub(crate) fn refresh_karaoke(app:&mut App){
    let Ok((_,settings))=&app.catalog else{return};
    for state in app.audio.lyrics.preview.iter_mut().map(|(_,s)|s)
        .chain(app.music.track_form.iter_mut().map(|f|&mut f.lyrics)){
        if state.recording.is_none(){continue}
        let updated=State::load(settings,&state.path);
        if state.karaoke!=updated.karaoke || state.original!=updated.original {
            *state=updated;
        }
    }
    app.secondary_display.invalidate_lyrics();
}

pub(crate) fn poll(app: &mut App) -> bool {
    let lang = app.language();
    let mut changed = false;
    if app
        .audio
        .lyrics
        .preview
        .as_ref()
        .is_some_and(|(track, _)| app.audio.preview_track().map(|(t, _)| t) != Some(*track))
    {
        app.audio.lyrics.close();
        changed = true;
    }
    let mut automatic=None;
    if let (Ok((_, settings)), Some(form)) = (&app.catalog, &mut app.music.track_form) {
        if form.tab == SettingsTab::Lyrics && form.lyrics.recording.is_none() {
            if let Some(path) = form.replacement.as_ref().or(form.file_path.as_ref()) {
                form.lyrics = State::load(settings, path);
                if form.lyrics.original.is_empty() && form.lyrics.message.is_none() && form.replacement.is_none() {
                    automatic=Some(form.id);
                }
                changed = true;
            }
        }
    }
    if let Some(id)=automatic {
        crate::karaoke::load_lyrics(app,id);
    }
    let failed = lang.tr(
            "Processing failed. Check the audio and models, then retry when other analysis has finished.",
            "Échec du traitement. Vérifie le fichier et les modèles, puis réessaie après les autres analyses.",
            "Error de procesamiento. Revisa el archivo y los modelos e inténtalo al finalizar otros análisis.");
    for s in views(app) {
        let Some(job) = &s.pending else { continue };
        match job.rx.try_recv() {
            Err(TryRecvError::Empty) => continue,
            Ok(Some(output)) if !output.is_empty() => s.translation = output.lines(),
            _ => s.message = Some(failed),
        }
        s.pending = None;
        changed = true;
    }
    changed
}

pub(crate) fn button(app: &App, kit: &Kit) -> Option<El> {
    let (preview, _) = app.audio.preview_track()?;
    let track = app.catalog.as_ref().ok()?.0.find_track(preview.id)?;
    if track.is_instrumental() {
        return None;
    }
    let label = app.language().tr("Lyrics","Paroles","Letra");
    let open = app.audio.lyrics.preview.is_some();
    Some(
        IconButton::new(&ICON)
            .label(label)
            .help(label)
            .control_size(ControlSize::Large)
            .variant(if open {
                IconButtonVariant::Submit
            } else {
                IconButtonVariant::Ghost
            })
            .on_press(|app: &mut App| {
                if app.audio.lyrics.preview.is_some() {
                    app.audio.lyrics.close();
                    return;
                }
                let Some((preview, path)) = app.audio.preview_track() else {
                    return;
                };
                let Ok((db, settings)) = &app.catalog else {
                    return;
                };
                let Some(track) = db.find_track(preview.id) else {
                    return;
                };
                let state = State::load(settings, track.file_path.as_deref().unwrap_or(path));
                let automatic=state.original.is_empty() && state.message.is_none();
                app.audio.lyrics.preview = Some((preview, state));
                if automatic {crate::karaoke::load_lyrics(app,preview.id);}
                poll(app);
            })
            .build(kit)
            .key("preview-lyrics"),
    )
}

pub(crate) fn panel(app: &App, size: Option<[f32; 2]>, bottom: f32) -> Option<El> {
    let (preview, state) = app.audio.lyrics.preview.as_ref()?;
    if app.audio.preview_track()?.0 != *preview
        || app
            .music
            .track_form
            .as_ref()
            .is_some_and(|f| f.tab == SettingsTab::Lyrics)
    {
        return None;
    }
    let track = app.catalog.as_ref().ok()?.0.find_track(preview.id)?;
    if track.is_instrumental() {
        return None;
    }
    let lang = app.language();
    let kit = &app.panel_kit(crate::appearance::Role::Surface);
    let [width, height] = size.unwrap_or([640., 480.]);
    let label = lang.tr("Lyrics","Paroles","Letra");
    let credit = std::iter::once(&track.primary)
        .chain(&track.singers)
        .map(String::as_str)
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" · ");
    let header = row()
        .w_full()
        .items_center()
        .gap(8.)
        .padding(12.)
        .child(
            col()
                .grow(1.)
                .min_w(0.)
                .gap(4.)
                .child(
                    text(track.display_title(lang))
                        .font(kit.ty.body_medium)
                        .color(kit.c.text_base)
                        .truncate(),
                )
                .child(
                    text(credit)
                        .font(kit.ty.ui)
                        .color(kit.c.text_muted)
                        .truncate(),
                ),
        )
        .child(
            IconButton::new(kit.glyph.close)
                .label(lang.close())
                .help(lang.close())
                .variant(IconButtonVariant::Ghost)
                .on_press(|app: &mut App| app.audio.lyrics.close())
                .build(kit)
                .key("preview-lyrics-close"),
        );
    let body = col()
        .key("preview-lyrics-scroll")
        .w_full()
        .min_h(0.)
        .grow(1.)
        .shrink()
        .scroll(rune::ScrollSpec::default())
        .child(content(app, state, true, kit))
        .scroll_bar_styled(ScrollBarStyle::from_kit(kit));
    let panel = col()
        .key("preview-lyrics-panel")
        .role("region")
        .label(label)
        .pin(None, None, Some(0.), Some(bottom))
        .w(width.clamp(1., 420.))
        .h((height - bottom - 16.).clamp(1., 520.))
        .transition(rune::Transition::offset(0., 18.).combined(rune::Transition::opacity()))
        .transition_motion(crate::motion::ease(0.22), crate::motion::ease(0.14))
        .fill(kit.c.layer_01)
        .corners([10., 10., 0., 0.])
        .child(header)
        .child(app.divider(kit, rune_kit::Divider::horizontal()))
        .child(body);
    Some(kit.elevate(panel, &kit.elevation.md))
}

pub(crate) fn blue_button(button: Button, kit: &Kit) -> El {
    let mut palette = kit.clone();
    palette.c.bg_icon_button_contrast = rune::color::hex("#184DAF").unwrap();
    palette.c.submit_fg = rune::color::hex("#FFFFFF").unwrap();
    button.control_size(ControlSize::Large).variant(ButtonVariant::Submit).build(&palette)
}

pub(crate) fn action_button(button: Button, kit: &Kit) -> El {
    let mut button_kit = kit.clone();
    let fill = rune::color::hex("#E9E7F5").unwrap();
    button_kit.c.bg_button_neutral = fill;
    button_kit.c.text_base = rune::color::hex("#30285C").unwrap();
    let el = button.control_size(ControlSize::Large).build(&button_kit);
    if contrast(fill, kit.c.layer_01) < 3. {
        el.border(1., rune::color::hex("#827D9C").unwrap())
    } else {
        el
    }
}

pub(super) fn fields(app: &App, form: &TrackForm) -> El {
    content(app, &form.lyrics, false, &app.dialog_kit())
}

fn save_edit(app: &mut App, recording: &Recording) {
    let Some(draft) = app.audio.lyrics.drafts.get(recording) else {
        return;
    };
    if draft.text.trim().is_empty() {
        return;
    }
    let lines: Vec<String> = draft.text.lines().map(String::from).collect();
    let saved = recording.save(&lines).is_ok();
    let error = app.language().tr(
        "Could not save lyrics. Try again.",
        "Impossible d’enregistrer les paroles. Réessaie.",
        "No se pudo guardar la letra. Inténtalo de nuevo.",
    );
    if saved {
        app.audio.lyrics.drafts.remove(recording);
        app.secondary_display.invalidate_lyrics();
    }
    for state in views(app).filter(|s| s.recording.as_ref() == Some(recording)) {
        state.message = (!saved).then_some(error);
        if saved && state.original != lines {
            state.original.clone_from(&lines);
            state.pending = None;
            state.translation.clear();
        }
    }
}

pub(super) fn edit_actions(app: &App, state: &State, kit: &Kit) -> Option<El> {
    if state.karaoke {return None}
    let recording = state.recording.clone()?;
    let draft = app.audio.lyrics.drafts.get(&recording)?;
    let cancel = recording.clone();
    let lang = app.language();
    Some(
        row().gap(8.).flex_wrap().justify_center()
            .child(
                Button::new(lang.cancel())
                    .on_press(move |app: &mut App| {
                        app.audio.lyrics.drafts.remove(&cancel);
                        for s in views(app).filter(|s| s.recording.as_ref() == Some(&cancel)) {
                            s.message = None;
                        }
                    })
                    .build(kit)
                    .key("lyrics-edit-cancel"),
            )
            .child(
                Button::new(lang.tr("Save lyrics", "Enregistrer les paroles", "Guardar la letra"))
                    .variant(ButtonVariant::Submit)
                    .disabled(draft.text.trim().is_empty())
                    .on_press(move |app| save_edit(app, &recording))
                    .build(kit)
                    .default_button()
                    .key("lyrics-save"),
            ),
    )
}

fn content(app: &App, state: &State, preview: bool, kit: &Kit) -> El {
    let lang = app.language();
    let enabled = app
        .catalog
        .as_ref()
        .is_ok_and(|(_, s)| s.local_ai() == Some(true));
    let has_text = !state.original.is_empty();
    let processing = busy(app);
    let mut panel = col().w_full().padding(FIELDS_PADDING).gap(12.);
    let id = if preview {app.audio.lyrics.preview.as_ref().map(|p|p.0.id)}
        else {app.music.track_form.as_ref().map(|f|f.id)};
    let editing=state.recording.as_ref().is_some_and(|r|!state.karaoke && app.audio.lyrics.drafts.contains_key(r));
    if let Some(id) = id.filter(|_|!editing) {
        panel = panel.child(crate::karaoke::controls(app,id,preview,kit).key("karaoke-controls"));
        if has_text && state.karaoke {
            panel = panel
                .child(rune::el().w_full().h(1.).fill(kit.c.border_muted).key("karaoke-divider"))
                .child(text(lang.tr("Lyrics","Paroles","Letra"))
                    .font(kit.ty.body_medium).color(kit.c.text_base).key("lyrics-heading"));
        }
    }
    if let Some(message) = state.message {
        panel = panel.child(ui::copy(message, kit));
    }
    if let Some(recording) = state.recording.as_ref().filter(|_|!state.karaoke) {
        if let Some(draft) = app.audio.lyrics.drafts.get(recording) {
            let key = recording.clone();
            if preview {
                panel = panel.children(edit_actions(app, state, kit));
            }
            return panel.child(
                TextArea::new(draft)
                    .label(SettingsTab::Lyrics.label(lang))
                    .rows(if preview { 13 } else { 18 })
                    .width(None)
                    .on_edit(move |app: &mut App| app.audio.lyrics.drafts.get_mut(&key).unwrap())
                    .build(kit)
                    .key("lyrics-editor"),
            );
        }
    }
    if state.pending.is_some() {
        let status = lang.tr(
                "Translating with Marian",
                "Traduction avec Marian",
                "Traducción con Marian",
            );
        panel = panel
            .child(row().center_y().gap(8.)
                .child(crate::loading::dancers(kit).a11y_hidden())
                .child(ui::copy(status, kit).color(kit.c.text_base).key("lyrics-status")))
            .child(crate::loading::processing_bar(kit, status).key("translation-progress"))
            .child(ui::copy(lang.track_processing_time(), kit))
            .child(
                row().child(
                    Button::new(lang.cancel())
                        .on_press(move |app: &mut App| {
                            for s in views(app) {
                                s.pending = None;
                            }
                        })
                        .build(kit)
                        .key("lyrics-cancel"),
                ),
            );
    } else if has_text {
        let mut actions = row().gap(8.).flex_wrap();
        if let Some(recording) = state.recording.clone().filter(|_|!state.karaoke) {
            let original = state.original.join("\n");
            actions = actions.child(action_button(
                Button::new(lang.tr("Edit lyrics", "Modifier les paroles", "Editar la letra"))
                    .on_press(move |app: &mut App| {
                        app.audio.lyrics.drafts.insert(recording.clone(), rune::TextEdit::new(&original));
                    }),
                kit,
            ).key("lyrics-edit"));
        }
        let translation_button = |button| action_button(button, kit);
        for (model, label, key) in [
            (
                Speech::French,
                lang.tr(
                    "Translate into French",
                    "Traduire en français",
                    "Traducir al francés",
                ),
                "lyrics-fr",
            ),
            (
                Speech::English,
                lang.tr(
                    "Translate into English",
                    "Traduire en anglais",
                    "Traducir al inglés",
                ),
                "lyrics-en",
            ),
        ] {
            if enabled && model.ready() {
                actions = actions.child(
                    translation_button(Button::new(label)
                        .disabled(processing)
                        .on_press(move |app| {
                            start(app, preview, model);
                        }))
                        .key(key),
                );
            }
        }
        if preview && (!enabled || !Speech::French.ready() || !Speech::English.ready()) {
            let label = if state.translation_options {
                lang.tr("Hide options", "Masquer les options", "Ocultar opciones")
            } else if enabled && (Speech::French.ready() || Speech::English.ready()) {
                lang.tr("Other language", "Autre langue", "Otro idioma")
            } else {
                lang.tr("Translate", "Traduire", "Traducir")
            };
            actions = actions.child(
                translation_button(Button::new(label)
                    .on_press(|app: &mut App| {
                        if let Some((_, s)) = &mut app.audio.lyrics.preview {
                            s.translation_options = !s.translation_options;
                        }
                    }))
                    .key("lyrics-translation-options"),
            );
        }
        if !preview && !state.karaoke {
            actions = actions.child(
                Button::new(lang.tr("Clear", "Effacer", "Borrar"))
                    .disabled(processing)
                    .on_press(|app: &mut App| {
                        let lang = app.language();
                        let Some(recording) = app
                            .music
                            .track_form
                            .as_ref()
                            .and_then(|f| f.lyrics.recording.clone())
                        else {
                            return;
                        };
                        let deleted = recording.save(&[]).is_ok();
                        if deleted {
                            app.secondary_display.invalidate_lyrics();
                        }
                        for s in views(app).filter(|s| s.recording.as_ref() == Some(&recording)) {
                            if deleted {
                                s.original.clear();
                                s.translation.clear();
                                s.message = None;
                            } else {
                                s.message = Some(lang.tr(
                                    "Could not delete lyrics.",
                                    "Suppression impossible.",
                                    "No se pudo borrar la letra.",
                                ));
                            }
                        }
                    })
                    .build(kit)
                    .no_press_on_return()
                    .key("lyrics-clear"),
            );
        }
        panel = panel.child(actions);
        if preview && state.translation_options {
            panel = panel.child(local_models::speech_controls(
                app,
                kit,
                processing,
            ));
        }
    }
    let tint = if kit.c.text_base.luminance() > kit.c.layer_01.luminance() {
        "#71E5D1"
    } else {
        "#00695F"
    };
    let translation_color = readable_tint(rune::color::hex(tint).unwrap(), kit.c.layer_01);
    for (i, line) in state.original.iter().enumerate() {
        panel = panel.child(
            col()
                .gap(4.)
                .w_full()
                .child(
                    text(line.clone())
                        .font(kit.ty.body.lh(20.))
                        .color(kit.c.text_base)
                        .w_full()
                        .wrap(),
                )
                .children(state.translation.get(i).filter(|_| !line.trim().is_empty())
                    .map(|s| ui::copy(s, kit).color(translation_color))),
        );
    }
    if has_text && !preview {
        panel = panel.child(local_models::speech_controls(
            app,
            kit,
            processing,
        ));
    }
    panel
}
