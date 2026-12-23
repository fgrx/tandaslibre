use super::{App, Settings, TrackForm};
use crate::{
    audio::local_file_available,
    diagnostics,
    i18n::Language,
    restoration::{
        self,
        diagnostic::{self, EqualizerCorrection},
        media, models,
    },
    track_audio_ui::equalizer_labels,
    ui,
};
use rune::{col, row, El};
use rune_kit::{ButtonVariant, ControlSize};
use std::{
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, TryRecvError},
    time::SystemTime,
};

#[derive(Default)]
pub(super) struct State {
    job: Option<Job>,
    feedback: Option<Feedback>,
    previous_gains: [Option<i8>; 3],
}

impl State {
    fn invalidate_analysis(&mut self) {
        self.feedback = None;
        if let Some(job) = &mut self.job {
            job.edited = true;
        }
    }
}

struct Job {
    path: PathBuf,
    edited: bool,
    receiver: Receiver<Result<Recommendation, Failure>>,
}

struct Recommendation {
    stamp: (u64, SystemTime),
    bands: [Option<EqualizerCorrection>; 3],
}

enum Failure {
    Audio,
    Models,
    SourceChanged,
}

enum Feedback {
    Applied(Vec<String>),
    Message(&'static str),
    Error(&'static str),
}

fn source<'a>(form: &'a TrackForm, settings: &Settings) -> Option<&'a Path> {
    form.replacement
        .as_deref()
        .or_else(|| form.restoration.playback_copy(settings.always_restored))
        .or(form.file_path.as_deref())
        .filter(|path| local_file_available(path))
}

pub(super) fn controls(app: &App, form: &TrackForm) -> El {
    let lang = app.language();
    let kit = &app.dialog_kit();
    let state = &form.eq_diagnostic;
    let busy = state.job.is_some();
    let unavailable = app.catalog.as_ref().ok().and_then(|(_, settings)| {
        if source(form, settings).is_none() {
            Some(lang.tr(
                "The local audio file is unavailable.",
                "Le fichier audio local est indisponible.",
                "El archivo de audio local no está disponible.",
            ))
        } else if settings.local_ai() != Some(true) {
            Some(lang.tr(
                "Enable local AI in Settings → Local models.",
                "Activez l’IA locale dans Paramètres → Modèles locaux.",
                "Activa la IA local en Ajustes → Modelos locales.",
            ))
        } else if !models::installed() {
            Some(lang.tr(
                "Install the restoration models in Settings → Local models.",
                "Installez les modèles de restauration dans Paramètres → Modèles locaux.",
                "Instala los modelos de restauración en Ajustes → Modelos locales.",
            ))
        } else {
            None
        }
    });

    let mut panel = col().w_full().gap(6.0).child(
        row()
            .flex_wrap()
            .gap(8.0)
            .child(
                ui::action(lang.tr(
                    "Diagnose with AI",
                    "Diagnostiquer avec l’IA",
                    "Diagnosticar con IA",
                ))
                .control_size(ControlSize::Regular)
                .variant(ButtonVariant::Outline)
                .disabled(busy || unavailable.is_some() || app.catalog.is_err())
                .on_press(start)
                .build(kit)
                .key("track-eq-diagnose"),
            )
            .children(state.previous_gains.iter().any(Option::is_some).then(|| {
                ui::action(lang.tr(
                    "Undo correction",
                    "Annuler la correction",
                    "Deshacer la corrección",
                ))
                .control_size(ControlSize::Regular)
                .variant(ButtonVariant::Ghost)
                .on_press(undo)
                .build(kit)
                .key("track-eq-undo")
            })),
    );
    if busy {
        panel = panel.child(
            ui::copy(
                lang.tr(
                    "Analyzing the track with local AI",
                    "Analyse du morceau par l’IA locale en cours",
                    "Analizando el tema con IA local",
                ),
                kit,
            )
            .wrap()
            .role("status"),
        );
        panel = panel.child(ui::copy(lang.track_processing_time(), kit));
    } else {
        if let Some(message) = unavailable {
            panel = panel.child(ui::copy(message, kit).wrap());
        }
        match &state.feedback {
            Some(Feedback::Applied(details)) => {
                panel = panel.child(
                    col()
                        .gap(4.0)
                        .role("status")
                        .child(ui::copy(
                            lang.tr(
                                "Correction applied to the sliders. Save to keep it.",
                                "Correction appliquée aux curseurs. Enregistrez pour la conserver.",
                                "Corrección aplicada a los controles. Guarda para conservarla.",
                            ),
                            kit,
                        ))
                        .children(details.iter().map(|detail| ui::copy(detail, kit))),
                );
            }
            Some(Feedback::Message(message)) => {
                panel = panel.child(ui::copy(*message, kit).wrap().role("status"));
            }
            Some(Feedback::Error(message)) => {
                panel = panel.child(
                    ui::copy(*message, kit)
                        .color(kit.c.danger.fg)
                        .role("status"),
                );
            }
            None => {}
        }
    }
    panel.into()
}

fn start(app: &mut App) {
    let (Some(form), Ok((_, settings))) = (&mut app.music.track_form, &app.catalog) else {
        return;
    };
    if form.eq_diagnostic.job.is_some() || settings.local_ai() != Some(true) || !models::installed()
    {
        return;
    }
    let Some(path) = source(form, settings).map(Path::to_owned) else {
        return;
    };
    let lang = settings.language();
    let wake = app.audio.waker.clone();
    let (sender, receiver) = mpsc::channel();
    form.eq_diagnostic.job = Some(Job {
        path: path.clone(),
        edited: false,
        receiver,
    });
    form.eq_diagnostic.feedback = None;
    std::thread::spawn(move || {
        let _ = sender.send(analyze(&path, lang));
        if let Some(wake) = wake {
            wake();
        }
    });
}

fn analyze(path: &Path, lang: Language) -> Result<Recommendation, Failure> {
    let result = (|| {
        let stamp = restoration::stamp(path)?;
        let track = media::inspect(path)?;
        let analysis = diagnostic::analyze(&track, true, lang, |_| {})?;
        Ok::<_, anyhow::Error>((stamp, analysis))
    })();
    let (stamp, analysis) = result.map_err(|error| {
        diagnostics::error("audio.equalizer", format!("{error:#}"));
        Failure::Audio
    })?;
    if !analysis.used_models {
        if let Some(error) = analysis.model_error {
            diagnostics::error("audio.equalizer", error);
        }
        return Err(Failure::Models);
    }
    Ok(Recommendation {
        stamp,
        bands: analysis.equalizer,
    })
}

pub(crate) fn poll(app: &mut App) -> bool {
    let (Some(form), Ok((_, settings))) = (&mut app.music.track_form, &app.catalog) else {
        return false;
    };
    let Some(job) = &form.eq_diagnostic.job else {
        return false;
    };
    let result = match job.receiver.try_recv() {
        Ok(result) => result,
        Err(TryRecvError::Empty) => return false,
        Err(TryRecvError::Disconnected) => Err(Failure::Audio),
    };
    let job = form.eq_diagnostic.job.take().unwrap();
    if job.edited || settings.local_ai() != Some(true) {
        return true;
    }
    let lang = settings.language();
    let result = result.and_then(|recommendation| {
        if source(form, settings) == Some(job.path.as_path())
            && restoration::stamp(&job.path).ok() == Some(recommendation.stamp)
        {
            Ok(recommendation)
        } else {
            Err(Failure::SourceChanged)
        }
    });
    let feedback = match result {
        Ok(recommendation) => apply(form, recommendation.bands, lang),
        Err(Failure::Models) => Feedback::Error(lang.tr(
            "Local AI analysis failed. Check the restoration models in Settings → Local models, then try again.",
            "L’analyse par l’IA locale a échoué. Vérifiez les modèles de restauration dans Paramètres → Modèles locaux, puis réessayez.",
            "El análisis con IA local falló. Comprueba los modelos de restauración en Ajustes → Modelos locales y vuelve a intentarlo.",
        )),
        Err(Failure::Audio) => Feedback::Error(lang.tr(
            "The audio could not be analyzed. Check the file and FFmpeg, then try again.",
            "L’audio n’a pas pu être analysé. Vérifiez le fichier et FFmpeg, puis réessayez.",
            "No se pudo analizar el audio. Comprueba el archivo y FFmpeg y vuelve a intentarlo.",
        )),
        Err(Failure::SourceChanged) => Feedback::Error(lang.tr(
            "The audio version changed during analysis. Run the diagnosis again.",
            "La version audio a changé pendant l’analyse. Relancez le diagnostic.",
            "La versión del audio cambió durante el análisis. Vuelve a ejecutar el diagnóstico.",
        )),
    };
    form.eq_diagnostic.feedback = Some(feedback);
    super::update_preview_audio(app);
    true
}

fn apply(
    form: &mut TrackForm,
    bands: [Option<EqualizerCorrection>; 3],
    lang: Language,
) -> Feedback {
    let previous = form.playback.audio().gains;
    let mut gains = previous;
    let mut details = Vec::new();
    let recommended = bands.iter().any(Option::is_some);
    let labels = equalizer_labels(lang);
    for (band, correction) in bands.into_iter().enumerate() {
        if let Some(correction) = correction.filter(|correction| correction.gain < previous[band]) {
            gains[band] = correction.gain;
            let label = labels[band];
            details.push(format!(
                "{label} : {:+} dB · {}",
                correction.gain, correction.reason
            ));
        }
    }
    if !details.is_empty() {
        form.playback.set_eq_gains(gains);
        form.eq_diagnostic.previous_gains =
            std::array::from_fn(|band| (gains[band] != previous[band]).then_some(previous[band]));
        Feedback::Applied(details)
    } else if recommended {
        Feedback::Message(lang.tr(
            "The current settings already apply the recommended cuts.",
            "Les réglages actuels atténuent déjà les fréquences signalées.",
            "Los ajustes actuales ya atenúan las frecuencias señaladas.",
        ))
    } else {
        Feedback::Message(lang.tr(
            "No equalizer correction recommended for this track.",
            "Aucune correction d’égaliseur recommandée pour ce morceau.",
            "No se recomienda ningún ajuste de ecualización para este tema.",
        ))
    }
}

fn undo(app: &mut App) {
    if let Some(form) = &mut app.music.track_form {
        let current = form.playback.audio().gains;
        let previous = form.eq_diagnostic.previous_gains;
        form.playback.set_eq_gains(std::array::from_fn(|band| {
            previous[band].unwrap_or(current[band])
        }));
        clear(form);
        super::update_preview_audio(app);
    }
}

pub(crate) fn edit_band(app: &mut App, band: usize, gain: i8, _: bool) {
    if let Some(form) = &mut app.music.track_form {
        let mut gains = form.playback.audio().gains;
        if gains[band] != gain {
            gains[band] = gain;
            form.playback.set_eq_gains(gains);
            form.eq_diagnostic.previous_gains[band] = None;
            form.eq_diagnostic.invalidate_analysis();
            super::update_preview_audio(app);
        }
    }
}

pub(crate) fn clear(form: &mut TrackForm) {
    form.eq_diagnostic.previous_gains = [None; 3];
    form.eq_diagnostic.invalidate_analysis();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{catalog, track_edit};
    use rune::{Env, Runtime};
    use std::fs;

    #[test]
    fn diagnosis_updates_the_draft_with_undo_and_ignores_stale_results() {
        let work = tempfile::tempdir().unwrap();
        let database = work.path().join("library.sqlite");
        let original = work.path().join("original.wav");
        let restored = work.path().join("restored.wav");
        crate::catalog::seed_user_tracks(&database, &[1]).unwrap();
        fs::write(&original, b"original").unwrap();
        fs::write(&restored, b"restored").unwrap();
        let mut app = App::new(catalog::open(&database));
        let (catalog, settings) = app.catalog.as_mut().unwrap();
        settings.set_local_ai(false).unwrap();
        settings.set_language(Language::French).unwrap();
        settings
            .db
            .execute(
                "UPDATE tracks SET is_local = 1, file_path = ?1,
                    restored_file_path = ?2, prefer_restored = 1, eq_bass = 4,
                    eq_mid = 1, eq_treble = -5, playback_gain_db = 3 WHERE id = 1",
                [original.to_str(), restored.to_str()],
            )
            .unwrap();
        settings.refresh_local_tracks(catalog).unwrap();
        track_edit::open(&mut app, 1);
        let mut runtime = rune::App::new(ui::spec())
            .init(move || app)
            .headless_runtime((900.0, 700.0), Env::default());
        runtime.frame(0.0);
        let click = |runtime: &mut Runtime<App>, key| {
            let (x, y) = runtime.find(key).unwrap_or_else(|| panic!("missing {key}"));
            runtime.pointer_down(x, y);
            runtime.pointer_up(x, y);
            runtime.frame(0.3);
        };
        click(&mut runtime, "track-tab-playback");
        let diagnose = runtime
            .elements()
            .into_iter()
            .find(|el| el.key.as_deref() == Some("track-eq-diagnose"))
            .unwrap();
        assert!(diagnose.visible[3] >= diagnose.rect[3] - 0.5);
        start(&mut runtime.state);
        let form = runtime.state.music.track_form.as_ref().unwrap();
        assert!(form.eq_diagnostic.job.is_none());
        let (_, settings) = runtime.state.catalog.as_ref().unwrap();
        settings.set_local_ai(true).unwrap();

        let complete_job = |app: &mut App, path: &Path| {
            let (sender, receiver) = mpsc::channel();
            app.music.track_form.as_mut().unwrap().eq_diagnostic.job = Some(Job {
                path: path.to_owned(),
                edited: false,
                receiver,
            });
            let result = Recommendation {
                stamp: restoration::stamp(path).unwrap(),
                bands: [
                    Some(EqualizerCorrection {
                        gain: -2,
                        reason: "Grondement persistant",
                    }),
                    None,
                    Some(EqualizerCorrection {
                        gain: -2,
                        reason: "Bruit dans les aigus",
                    }),
                ],
            };
            assert!(sender.send(Ok(result)).is_ok());
        };
        let draft = |app: &App| app.music.track_form.as_ref().unwrap().playback.audio();
        let saved = |app: &App| app.catalog.as_ref().unwrap().1.track_audio(1).unwrap();
        let initial = saved(&runtime.state);

        complete_job(&mut runtime.state, &original);
        assert!(poll(&mut runtime.state));
        assert_eq!(draft(&runtime.state), initial);
        let form = runtime.state.music.track_form.as_ref().unwrap();
        assert!(matches!(
            form.eq_diagnostic.feedback,
            Some(Feedback::Error(_))
        ));

        complete_job(&mut runtime.state, &restored);
        runtime.frame(0.3);
        assert_eq!(draft(&runtime.state).gains, [-2, 1, -5]);
        assert_eq!(saved(&runtime.state), initial);
        assert!(runtime.elements().iter().any(|el| {
            el.text.as_deref() == Some("Graves : -2 dB · Grondement persistant")
                && el.visible[3] >= el.rect[3] - 0.5
        }));
        edit_band(&mut runtime.state, 1, 3, true);
        click(&mut runtime, "track-eq-undo");
        assert_eq!(draft(&runtime.state).gains, [4, 3, -5]);

        complete_job(&mut runtime.state, &restored);
        edit_band(&mut runtime.state, 1, 2, true);
        assert!(poll(&mut runtime.state));
        assert_eq!(draft(&runtime.state).gains, [4, 2, -5]);

        complete_job(&mut runtime.state, &restored);
        runtime.frame(0.3);
        click(&mut runtime, "music-track-save");
        assert_eq!(saved(&runtime.state).gains, [-2, 2, -5]);
        assert_eq!(saved(&runtime.state).gain_db, initial.gain_db);
    }
}
