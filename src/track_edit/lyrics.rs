use super::{ui, App, Button, ButtonVariant, TrackForm, FIELDS_PADDING};
use crate::audio_ui::local_models;
use crate::{
    audio::local_file_available,
    restoration::speech::{Cancellation, Speech},
};
use rune::{col, row, text, El, Icon};
use std::sync::mpsc::{self, Receiver, TryRecvError};

pub(super) const ICON: Icon = Icon::svg(
    "track-lyrics",
    r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"><path d="M3 5h18M3 10h12M3 15h18M3 20h12"/></svg>"#,
);

// Owned solely by the open track dialog. Never include these fields in TrackInformation.
#[derive(Default)]
pub(super) struct State {
    original: Vec<String>,
    translation: Vec<String>,
    pending: Option<(Speech, Receiver<Option<Vec<String>>>)>,
    message: Option<&'static str>,
    cancellation: Cancellation,
}

impl Drop for State {
    fn drop(&mut self) {
        self.cancellation.cancel();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog;

    #[test]
    fn remove_legacy_lyrics_and_discard_text_on_tab_change() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("library.sqlite");
        catalog::seed_user_tracks(&path, &[-2005925]).unwrap();
        let (_, settings) = catalog::open(&path).unwrap();
        settings
            .db
            .execute_batch(
                "UPDATE tracks SET is_local=1 WHERE id=-2005925;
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
        form.lyrics.translation.push("test".into());
        assert!(!form.information_changed());
        click(&mut runtime, "track-tab-information");
        let state = &runtime.state.music.track_form.as_ref().unwrap().lyrics;
        assert!(state.original.is_empty() && state.translation.is_empty());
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

fn start(app: &mut App, model: Speech) {
    let (Ok((_, settings)), Some(form)) = (&app.catalog, &mut app.music.track_form) else {
        return;
    };
    if settings.local_ai() != Some(true) || !model.ready() || form.lyrics.pending.is_some() {
        return;
    }
    let Some(path) = form
        .replacement
        .as_ref()
        .or(form.file_path.as_ref())
        .cloned()
    else {
        return;
    };
    let state = &mut form.lyrics;
    let input = if model == Speech::Whisper {
        Vec::new()
    } else {
        state.original.clone()
    };
    let wake = app.audio.waker.clone();
    let (tx, rx) = mpsc::channel();
    state.pending = Some((model, rx));
    state.message = None;
    let cancel = state.cancellation.clone();
    std::thread::spawn(move || {
        // Never forward process output to diagnostics.
        let _ = tx.send(model.run(&path, &input, &cancel).ok());
        if let Some(wake) = wake {
            wake();
        }
    });
}

pub(crate) fn poll(app: &mut App) -> bool {
    let lang = app.language();
    let Some(form) = &mut app.music.track_form else {
        return false;
    };
    let state = &mut form.lyrics;
    let Some((model, rx)) = &state.pending else {
        return false;
    };
    match rx.try_recv() {
        Err(TryRecvError::Empty) => return false,
        Ok(Some(lines)) if lines.is_empty() => state.message = Some(lang.tr(
            "No vocals detected.", "Aucune voix détectée.", "No se detectó ninguna voz.")),
        Ok(Some(lines)) if *model == Speech::Whisper => {
            state.original = lines;
            state.translation.clear();
        }
        Ok(Some(lines)) => state.translation = lines,
        _ => state.message = Some(lang.tr(
            "Processing failed. Check the audio and models, then retry when other analysis has finished.",
            "Échec du traitement. Vérifie le fichier et les modèles, puis réessaie après les autres analyses.",
            "Error de procesamiento. Revisa el archivo y los modelos e inténtalo al finalizar otros análisis.")),
    }
    state.pending = None;
    true
}

pub(super) fn fields(app: &App, form: &TrackForm) -> El {
    let kit = &app.dialog_kit();
    let lang = app.language();
    let state = &form.lyrics;
    let enabled = app
        .catalog
        .as_ref()
        .is_ok_and(|(_, s)| s.local_ai() == Some(true));
    let mut panel = col().w_full().padding(FIELDS_PADDING).gap(12.)
        .child(ui::copy(lang.tr(
            "Audio is processed locally. For copyright reasons, lyrics and translations are never saved. They disappear when you leave this tab.",
            "Le traitement est local. Pour des raisons de droit d’auteur, les paroles et leurs traductions ne sont jamais enregistrées. Elles disparaissent en quittant cet onglet.",
            "El procesamiento es local. Por motivos de derechos de autor, nunca se guardan la letra ni sus traducciones. Desaparecen al salir de esta pestaña.",
        ),kit))
        .child(local_models::speech_controls(app, kit, state.pending.is_some()));
    if !enabled || !Speech::Whisper.ready() {
        return panel;
    }
    if !form
        .replacement
        .as_deref()
        .or(form.file_path.as_deref())
        .is_some_and(local_file_available)
    {
        return panel.child(ui::copy(
            lang.tr(
                "Audio file unavailable.",
                "Fichier audio indisponible.",
                "Archivo de audio no disponible.",
            ),
            kit,
        ));
    }
    if let Some((model, _)) = &state.pending {
        let status = if *model == Speech::Whisper {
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
            .child(ui::copy(status, kit))
            .child(rune_kit::Progress::new(None).build(kit))
            .child(
                row().child(
                    Button::new(lang.cancel())
                        .on_press(|app: &mut App| {
                            if let Some(form) = &mut app.music.track_form {
                                form.lyrics.cancellation.cancel();
                                form.lyrics.pending = None;
                                form.lyrics.cancellation = Cancellation::default();
                            }
                        })
                        .build(kit)
                        .key("lyrics-cancel"),
                ),
            );
    } else if state.original.is_empty() {
        panel = panel.child(
            row().child(
                Button::new(lang.tr(
                    "Transcribe lyrics",
                    "Transcrire les paroles",
                    "Transcribir la letra",
                ))
                .variant(ButtonVariant::Contrast)
                .disabled(local_models::speech_installing(app))
                .on_press(|app| start(app, Speech::Whisper))
                .build(kit)
                .key("lyrics-transcribe"),
            ),
        );
    } else {
        let mut actions = row().gap(8.).flex_wrap();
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
            if model.ready() {
                actions = actions.child(
                    Button::new(label)
                        .variant(ButtonVariant::Outline)
                        .disabled(local_models::speech_installing(app))
                        .on_press(move |app| start(app, model))
                        .build(kit)
                        .key(key),
                );
            }
        }
        panel = panel.child(
            actions.child(
                Button::new(lang.tr("Clear", "Effacer", "Borrar"))
                    .on_press(|app: &mut App| {
                        if let Some(form) = &mut app.music.track_form {
                            form.lyrics = State::default();
                        }
                    })
                    .build(kit)
                    .key("lyrics-clear"),
            ),
        );
    }
    if let Some(message) = state.message {
        panel = panel.child(ui::copy(message, kit));
    }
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
                .children(state.translation.get(i).map(|s| ui::copy(s, kit))),
        );
    }
    panel
}
