use super::{ui, App, Button, ButtonVariant, TrackForm, FIELDS_PADDING};
use super::{IconButton, ScrollBar, ScrollBarStyle, SettingsTab};
use crate::audio_ui::local_models::SpeechControls;
use crate::audio_ui::{local_models, PreviewTrack};
use crate::{
    appearance::{contrast, readable_tint},
    audio::local_file_available,
    restoration::speech::{Cancellation, Cue, Output, Speech},
};
use rune::{col, row, text, El, Icon};
use rune_kit::{ControlSize, IconButtonVariant, Kit};
use rusqlite::{Connection, OptionalExtension};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};

pub(super) const ICON: Icon = Icon::svg(
    "track-lyrics",
    r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><rect x="9" y="2" width="6" height="12" rx="3"/><path d="M5 10v1a7 7 0 0 0 14 0v-1M12 18v4M9 22h6"/></svg>"#,
);

// The catalog is exported and backed up. Keep private text in a separate database.
pub(crate) fn database_path(catalog: &Path) -> PathBuf {
    catalog.with_extension("lyrics.sqlite")
}

#[derive(Clone, PartialEq, Eq)]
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
    transcription: Option<(Recording, Job)>,
}

impl Session {
    #[cfg(test)]
    pub(crate) fn simulate_translation(&mut self, lines: Vec<String>) {
        let (tx, rx) = mpsc::channel();
        tx.send(Some(Output::Lines(lines))).unwrap();
        self.preview.as_mut().unwrap().1.pending = Some(Job { rx, cancellation: Cancellation::default() });
    }

    #[cfg(test)]
    pub(crate) fn simulate_transcription(&mut self) -> mpsc::Sender<Option<Output>> {
        let recording = self.preview.as_ref().unwrap().1.recording.clone().unwrap();
        let (tx, rx) = mpsc::channel();
        self.transcription = Some((recording, Job { rx, cancellation: Cancellation::default() }));
        tx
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
    automatic: bool,
    translation_options: bool,
    original: Vec<String>,
    translation: Vec<String>,
    pending: Option<Job>,
    message: Option<&'static str>,
}

impl State {
    fn load(settings: &super::Settings, path: &Path, preview: bool) -> Self {
        let recording = Recording::new(settings, path);
        let result = recording.load();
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
            automatic: preview && original.is_empty() && message.is_none(),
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
    fn background_transcription_persists_only_original_outside_catalog() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("library.sqlite");
        catalog::seed_user_tracks(&path, &[-2005925]).unwrap();
        let mut app = App::new(catalog::open(&path));
        let audio = dir.path().join("voice.wav");
        let settings = &app.catalog.as_ref().unwrap().1;
        let state = State::load(settings, &audio, true);
        assert!(state.automatic);
        let recording = state.recording.clone().unwrap();
        let (tx, rx) = mpsc::channel();
        app.audio.lyrics.transcription = Some((
            recording.clone(),
            Job {
                rx,
                cancellation: Cancellation::default(),
            },
        ));
        let lines = vec!["primera".to_owned(), "segunda".to_owned()];
        tx.send(Some(Output::Lines(lines.clone()))).unwrap();
        assert!(poll(&mut app));
        drop(app);
        let (_, settings) = catalog::open(&path).unwrap();
        assert!(!settings.db.table_exists(None, "transcriptions").unwrap());
        let mut loaded = State::load(&settings, &audio, true);
        assert_eq!(loaded.original, lines);
        assert!(!loaded.automatic);
        loaded.translation.push("temporaire".into());
        drop(loaded);
        let form = State::load(&settings, &audio, false);
        assert_eq!(form.original, lines);
        assert!(form.translation.is_empty());
        assert!(State::load(&settings, &dir.path().join("other.wav"), true).automatic);
        recording.save(&[]).unwrap();
        assert!(State::load(&settings, &audio, true).automatic);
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
        for (model, key) in [
            (Speech::Whisper, "lyrics-install-whisper"),
            (Speech::French, "lyrics-install-fr"),
            (Speech::English, "lyrics-install-en"),
        ] {
            assert_eq!(runtime.find(key).is_some(), !model.ready(), "{key}");
        }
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
    app.audio.lyrics.transcription.is_some()
        || app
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
    let Some(recording) = state.recording.clone() else {
        return false;
    };
    let path = state.path.clone();
    if model == Speech::Whisper && !local_file_available(&path) {
        return false;
    }
    let input = state.original.clone();
    let (tx, rx) = mpsc::channel();
    let cancel = Cancellation::default();
    let job = Job {
        rx,
        cancellation: cancel.clone(),
    };
    state.message = None;
    if model == Speech::Whisper {
        for s in views(app).filter(|s| s.recording.as_ref() == Some(&recording)) {
            s.automatic = false;
            s.message = None;
        }
        app.audio.lyrics.transcription = Some((recording, job));
    } else {
        state.pending = Some(job);
    }
    std::thread::spawn(move || {
        // Never forward process output to diagnostics.
        let _ = tx.send(model.run(&path, &input, &cancel).ok());
        if let Some(wake) = wake {
            wake();
        }
    });
    true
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
    if let (Ok((_, settings)), Some(form)) = (&app.catalog, &mut app.music.track_form) {
        if form.tab == SettingsTab::Lyrics && form.lyrics.recording.is_none() {
            if let Some(path) = form.replacement.as_ref().or(form.file_path.as_ref()) {
                form.lyrics = State::load(settings, path, false);
                changed = true;
            }
        }
    }
    let failed = lang.tr(
            "Processing failed. Check the audio and models, then retry when other analysis has finished.",
            "Échec du traitement. Vérifie le fichier et les modèles, puis réessaie après les autres analyses.",
            "Error de procesamiento. Revisa el archivo y los modelos e inténtalo al finalizar otros análisis.");
    if let Some((recording, job)) = &app.audio.lyrics.transcription {
        let result = job.rx.try_recv();
        if !matches!(result, Err(TryRecvError::Empty)) {
            let recording = recording.clone();
            app.audio.lyrics.transcription = None;
            let output = result.ok().flatten();
            let lines = output.as_ref().map(Output::lines);
            let message = match &lines {
                None => Some(failed),
                Some(lines) if lines.is_empty() => Some(lang.tr(
                    "No vocals detected.",
                    "Aucune voix détectée.",
                    "No se detectó ninguna voz.",
                )),
                Some(_) if output.as_ref().is_some_and(|output| recording.store(output).is_err()) => Some(lang.tr(
                    "Could not save lyrics.",
                    "Impossible d’enregistrer les paroles.",
                    "No se pudo guardar la letra.",
                )),
                _ => None,
            };
            for s in views(app).filter(|s| s.recording.as_ref() == Some(&recording)) {
                s.automatic = false;
                s.message = message;
                s.original = lines.clone().unwrap_or_default();
                s.translation.clear();
            }
            changed = true;
            app.secondary_display.invalidate_lyrics();
        }
    }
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
    if app
        .audio
        .lyrics
        .preview
        .as_ref()
        .is_some_and(|(_, s)| s.automatic)
    {
        changed |= start(app, true, Speech::Whisper);
    }
    changed
}

pub(crate) fn button(app: &App, kit: &Kit) -> Option<El> {
    let (preview, _) = app.audio.preview_track()?;
    let track = app.catalog.as_ref().ok()?.0.find_track(preview.id)?;
    if track.is_instrumental() {
        return None;
    }
    let label = SettingsTab::Lyrics.label(app.language());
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
                let mut state =
                    State::load(settings, track.file_path.as_deref().unwrap_or(path), true);
                // A restored version shares the original recording's lyrics.
                state.path = path.into();
                app.audio.lyrics.preview = Some((preview, state));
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
    let label = SettingsTab::Lyrics.label(lang);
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
        .transition(rune::Transition::offset(0., 24.))
        .fill(kit.c.layer_01)
        .corners([10., 10., 0., 0.])
        .child(header)
        .child(app.divider(kit, rune_kit::Divider::horizontal()))
        .child(body);
    Some(kit.elevate(panel, &kit.elevation.md))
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

fn content(app: &App, state: &State, preview: bool, kit: &Kit) -> El {
    let lang = app.language();
    let enabled = app
        .catalog
        .as_ref()
        .is_ok_and(|(_, s)| s.local_ai() == Some(true));
    let has_text = !state.original.is_empty();
    let processing = busy(app);
    let transcribing = app
        .audio
        .lyrics
        .transcription
        .as_ref()
        .is_some_and(|(r, _)| Some(r) == state.recording.as_ref());
    let mut panel = col().w_full().padding(FIELDS_PADDING).gap(12.);
    if let Some(message) = state.message {
        panel = panel.child(ui::copy(message, kit));
    }
    if !has_text && !transcribing {
        let scope = if preview {
            SpeechControls::Transcription
        } else {
            SpeechControls::All
        };
        panel = panel.child(local_models::speech_controls(app, kit, processing, scope));
    }
    if !has_text && !transcribing && (!enabled || !Speech::Whisper.ready()) {
        return panel;
    }
    if !has_text && !transcribing && !local_file_available(&state.path) {
        return panel.child(ui::copy(
            lang.tr(
                "Audio file unavailable.",
                "Fichier audio indisponible.",
                "Archivo de audio no disponible.",
            ),
            kit,
        ));
    }
    if transcribing || state.pending.is_some() {
        let status = if transcribing {
            lang.tr(
                "Transcribing with Whisper",
                "Transcription avec Whisper",
                "Transcripción con Whisper",
            )
        } else {
            lang.tr(
                "Translating with Marian",
                "Traduction avec Marian",
                "Traducción con Marian",
            )
        };
        panel = panel
            .child(ui::copy(status, kit).color(kit.c.text_base).key("lyrics-status"))
            .child(rune_kit::Progress::new(None).build(kit))
            .child(
                row().child(
                    Button::new(lang.cancel())
                        .on_press(move |app: &mut App| {
                            if transcribing {
                                if let Some((recording, _)) = app.audio.lyrics.transcription.take()
                                {
                                    for s in views(app)
                                        .filter(|s| s.recording.as_ref() == Some(&recording))
                                    {
                                        s.automatic = false;
                                    }
                                }
                            } else {
                                for s in views(app) {
                                    s.pending = None;
                                }
                            }
                        })
                        .build(kit)
                        .key("lyrics-cancel"),
                ),
            );
    } else if state.automatic && processing {
        panel = panel.child(ui::copy(
            lang.tr(
                "Transcription will start when the current task finishes.",
                "La transcription démarrera à la fin du traitement en cours.",
                "La transcripción comenzará al finalizar la tarea actual.",
            ),
            kit,
        ));
    } else if state.original.is_empty() {
        panel = panel.child(
            row().child(
                Button::new(lang.tr(
                    "Transcribe lyrics",
                    "Transcrire les paroles",
                    "Transcribir la letra",
                ))
                .variant(ButtonVariant::Contrast)
                .disabled(processing)
                .on_press(move |app| {
                    start(app, preview, Speech::Whisper);
                })
                .build(kit)
                .key("lyrics-transcribe"),
            ),
        );
    } else {
        let mut actions = row().gap(8.).flex_wrap();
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
        if !preview {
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
                    .key("lyrics-clear"),
            );
        }
        panel = panel.child(actions);
        if preview && state.translation_options {
            panel = panel.child(local_models::speech_controls(
                app,
                kit,
                processing,
                SpeechControls::Translation,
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
                .children(state.translation.get(i).map(|s| ui::copy(s, kit).color(translation_color))),
        );
    }
    if has_text && !preview {
        panel = panel.child(local_models::speech_controls(
            app,
            kit,
            processing,
            SpeechControls::Translation,
        ));
    }
    panel
}
