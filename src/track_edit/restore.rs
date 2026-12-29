use super::*;
use restoration::{
    diagnostic,
    media::{self, music},
    models,
};
use std::time::Duration;
mod controls;
mod player;
use crate::restoration::{self, Render};
use rune_kit::SegmentedControl;
use std::{
    fs,
    sync::mpsc::{self, Receiver, TryRecvError},
};

pub(super) const SCROLL_KEY: &str = "music-restoration-scroll";

#[derive(Default)]
pub(super) struct State {
    copy: Option<PathBuf>,
    pub(super) prefer: bool,
    pub(super) saved_prefer: bool,
    replaced: bool,
    settings: music::Settings,
    analysis: Option<diagnostic::Analysis>,
    job: Option<(Task, Receiver<Result<Outcome, String>>)>,
    installation: crate::audio_ui::local_models::Progress,
    render: Option<Render>,
    selected: usize,
    player: player::Comparison,
    saved_preview: player::SavedPreview,
    confirm: bool,
    step: Step,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Step {
    #[default]
    Diagnosis,
    Settings,
    Restore,
    Versions,
}

impl Step {
    const ALL: [Self; 4] = [
        Self::Diagnosis,
        Self::Settings,
        Self::Restore,
        Self::Versions,
    ];

    fn label(self, l: Language) -> &'static str {
        match self {
            Self::Diagnosis => l.tr("Diagnosis", "Diagnostic", "Diagnóstico"),
            Self::Settings => l.tr("Settings", "Réglages", "Ajustes"),
            Self::Restore => l.tr("Restoration", "Restauration", "Restauración"),
            Self::Versions => l.tr("Versions", "Versions", "Versiones"),
        }
    }

    fn title(self, l: Language) -> &'static str {
        match self {
            Self::Diagnosis => l.tr(
                "Track diagnosis",
                "Diagnostic du morceau",
                "Diagnóstico del tema",
            ),
            Self::Settings => l.tr(
                "Choose the strength and fine-tune the effects",
                "Choisir l’intensité et ajuster les effets",
                "Elige la intensidad y ajusta los efectos",
            ),
            Self::Restore => l.tr(
                "Track restoration",
                "Restauration du morceau",
                "Restauración del tema",
            ),
            Self::Versions => l.tr(
                "Choose your version",
                "Choisir sa version",
                "Elige tu versión",
            ),
        }
    }
}

impl State {
    pub(super) fn stop_comparison(&mut self) {
        self.player.stop();
    }

    pub(super) fn has_unsaved_versions(&self) -> bool {
        self.render.is_some()
    }

    fn current_step(&self) -> Step {
        if self.render.is_some() {
            Step::Versions
        } else {
            self.step
        }
    }

    pub(super) fn playback_copy(&self, always_restored: bool) -> Option<&Path> {
        self.copy.as_deref().filter(|path| {
            (self.prefer || always_restored) && crate::audio::local_file_available(path)
        })
    }

    pub(super) fn read(row: &rusqlite::Row) -> rusqlite::Result<Self> {
        let version = restoration::Version::from_row(row, 12)?;
        Ok(Self {
            copy: version.copy,
            prefer: version.prefer,
            saved_prefer: version.prefer,
            replaced: version.replaced,
            ..Default::default()
        })
    }
}

#[derive(Clone, Copy)]
enum Task {
    Diagnose,
    Install,
    Render,
}
enum Outcome {
    Analysis(diagnostic::Analysis),
    Installed,
    Render(Render),
}
impl Task {
    fn status(self, l: Language) -> &'static str {
        match self {
            Self::Diagnose => l.tr(
                "Analyzing excerpts",
                "Analyse des passages en cours",
                "Analizando los fragmentos",
            ),
            Self::Install => l.tr(
                "Installing local models",
                "Installation des modèles locaux",
                "Instalando los modelos locales",
            ),
            Self::Render => l.tr(
                "Restoring the track and preparing versions for comparison.",
                "Restauration du morceau et préparation des versions à comparer.",
                "Restaurando el tema y preparando las versiones para comparar.",
            ),
        }
    }
}
impl State {
    fn preset(&self, level: music::Strength) -> music::Settings {
        self.analysis.as_ref().map_or_else(
            || music::Settings::new(level),
            |a| a.music[diagnostic::level_index(level)],
        )
    }
}

pub(crate) fn poll(app: &mut App, tx: &mut Tx) -> bool {
    let Some(f) = &mut app.music.track_form else {
        return false;
    };
    if f.tab != SettingsTab::Restoration {
        f.restoration.player.stop();
    } else if f.restoration.render.is_none() {
        player::prepare_saved(f);
    }
    let state = &mut f.restoration;
    let ticking = state.player.tick(tx);
    let Some((_, rx)) = &state.job else {
        return ticking;
    };
    match rx.try_recv() {
        Err(TryRecvError::Empty) => return state.installation.poll() || ticking,
        Err(TryRecvError::Disconnected) => {
            f.error = Some(
                app.catalog
                    .as_ref()
                    .unwrap()
                    .1
                    .language()
                    .tr(
                        "Processing interrupted",
                        "Traitement interrompu",
                        "Proceso interrumpido",
                    )
                    .into(),
            )
        }
        Ok(Err(err)) => f.error = Some(err),
        Ok(Ok(Outcome::Installed)) => {}
        Ok(Ok(Outcome::Analysis(a))) => {
            let old = state.preset(state.settings.cleanup.strength);
            let level = if state.settings == old {
                a.music_recommended
            } else {
                state.settings.cleanup.strength
            };
            let proposed = a.music[diagnostic::level_index(level)];
            controls::apply_recommendation(&mut state.settings, old, proposed);
            state.analysis = Some(a);
        }
        Ok(Ok(Outcome::Render(render))) => {
            state.player.stop();
            state.selected = render
                .versions
                .iter()
                .position(|v| v.kind == media::VersionKind::Faithful)
                .unwrap_or(0);
            state.render = Some(render);
            tx.scroll_to_instant(SCROLL_KEY, 0., 0.);
        }
    }
    state.job = None;
    true
}
fn start(app: &mut App, task: Task) {
    let lang = app.language();
    let ai = app
        .catalog
        .as_ref()
        .is_ok_and(|(_, settings)| settings.local_ai() == Some(true));
    if matches!(task, Task::Install) && !ai {
        return;
    }
    let Some(form) = &mut app.music.track_form else {
        return;
    };
    let Some(path) = form.file_path.clone() else {
        return;
    };
    let state = &mut form.restoration;
    if state.job.is_some() {
        return;
    }
    state.player.stop();
    state.confirm = false;
    if matches!(task, Task::Render) {
        state.step = Step::Restore;
    }
    let settings = state.settings;
    let (sender, receiver) = mpsc::channel();
    state.job = Some((task, receiver));
    form.error = None;
    let wake = app.audio.waker.clone();
    let progress = state.installation.start(wake.clone());
    std::thread::spawn(move || {
        let result = match task {
            Task::Diagnose => media::inspect(&path)
                .and_then(|track| diagnostic::analyze(&track, ai && models::installed(), lang, |_| {}))
                .map(Outcome::Analysis),
            Task::Install => models::install(false, progress).map(|()| Outcome::Installed),
            Task::Render => restoration::render(&path, settings).map(Outcome::Render),
        }.map_err(|e|{
            crate::diagnostics::error("audio.restoration",format!("{e:#}"));
            match task {
                Task::Install => crate::audio_ui::local_models::install_error(lang, &e),
                _ => lang.tr("Audio processing failed. Check FFmpeg and the source file. See the log for details.","Échec du traitement audio. Vérifiez FFmpeg et le fichier source. Consultez le journal pour les détails.","Error al procesar el audio. Comprueba FFmpeg y el archivo de origen. Consulta el registro para más detalles.")
            }.to_owned()
        });
        let _ = sender.send(result);
        if let Some(wake) = wake {
            wake();
        }
    });
}
fn section_title(kit: &Kit, label: &str) -> El {
    text(label)
        .font(rune::TextStyle {
            size: kit.ty.body_medium.size * 1.2,
            line_height: 0.,
            ..kit.ty.body_medium
        })
        .color(kit.c.text_base)
        .wrap()
}

pub(super) fn version_field(app: &App, form: &TrackForm) -> Option<El> {
    let kit = &app.dialog_kit();
    let lang = app.language();
    let state = &form.restoration;
    let path = state.copy.as_ref()?;
    let label = lang.tr(
        "Playback version",
        "Version à lire",
        "Versión para reproducir",
    );
    let mut field = col()
        .gap(6.)
        .key("track-restored-version")
        .child(if form.tab == SettingsTab::Restoration {
            section_title(kit, label)
        } else {
            text(label)
                .font(kit.ty.body_medium)
                .color(kit.c.text_base)
                .wrap()
        })
        .child(
            SegmentedControl::new(&player::saved_labels(lang), Some(usize::from(state.prefer)))
                .label(label)
                .fit()
                .on_pick(|app: &mut App, index, _| {
                    if let Some(form) = &mut app.music.track_form {
                        form.restoration.prefer = index == 1;
                    }
                })
                .build(kit)
                .key("track-playback-version-picker"),
        );
    if !crate::audio::local_file_available(path) {
        field = field.child(
            ui::copy(
                lang.tr(
                    "Restored file unavailable. Playing the original.",
                    "Fichier restauré indisponible. Lecture de l’original.",
                    "Archivo restaurado no disponible. Se usará el original.",
                ),
                kit,
            )
            .wrap(),
        );
    } else if app.catalog.as_ref().is_ok_and(|(_, s)| s.always_restored) {
        field = field.child(
            ui::copy(
                lang.tr(
                    "The global setting gives the restored version priority.",
                    "Le réglage global donne priorité à la version restaurée.",
                    "El ajuste global da prioridad a la versión restaurada.",
                ),
                kit,
            )
            .wrap(),
        );
    }
    Some(field.into())
}

pub(super) fn fields(app: &App, form: &TrackForm, cx: &rune::Cx<App>) -> El {
    let kit = &app.dialog_kit();
    let lang = app.language();
    let state = &form.restoration;
    let mut fields = col().padding(FIELDS_PADDING).gap(12.);
    if state.render.is_none() {
        for section in [version_field(app, form), player::saved_view(app, form, cx)]
            .into_iter()
            .flatten()
        {
            fields = fields
                .child(section)
                .child(app.divider(kit, Divider::horizontal()));
        }
    }
    fields = fields.child(section_title(
        kit,
        lang.tr("Audio repair", "Réparation audio", "Reparación de audio"),
    ));
    let Some(source) = form.file_path.as_deref().filter(|p| p.is_file()) else {
        return fields
            .child(ui::copy(
                lang.tr(
                    "The source file is unavailable.",
                    "Le fichier source est indisponible.",
                    "El archivo de origen no está disponible.",
                ),
                kit,
            ))
            .into();
    };
    let step = state.current_step();
    fields = fields
        .child(
            row()
                .gap(10.)
                .flex_wrap()
                .children(Step::ALL.into_iter().enumerate().map(|(i, item)| {
                    let active = item == step;
                    text(format!("{}. {}", i + 1, item.label(lang)))
                        .font(if active {
                            kit.ty.body_medium
                        } else {
                            kit.ty.body
                        })
                        .color(if active {
                            kit.c.text_base
                        } else {
                            kit.c.text_muted
                        })
                })),
        )
        .child(
            text(step.title(lang))
                .font(kit.ty.body_medium)
                .color(kit.c.text_base)
                .wrap(),
        );

    if let Some((task, _)) = &state.job {
        if matches!(task, Task::Install) {
            return fields.child(state.installation.view(lang, kit));
        }
        return fields
            .child(
                row()
                    .gap(10.)
                    .center_y()
                    .key("restoration-loading")
                    .child(crate::loading::dancers(kit).a11y_hidden())
                    .child(ui::copy(task.status(lang), kit).shrink()),
            )
            .child(crate::loading::processing_bar(kit, task.status(lang)).key("restoration-progress"))
            .child(ui::copy(lang.track_processing_time(), kit))
            .into();
    }

    let Some(render) = &state.render else {
        let back = lang.tr("Back", "Retour", "Atrás");
        let back_to =
            |step| step_button(kit, back, step, ButtonVariant::Outline, "restoration-back");
        let render_button = |label, key| {
            ui::action(label)
                .variant(ButtonVariant::Submit)
                .on_press_tx(|app, tx| {
                    start(app, Task::Render);
                    tx.scroll_to_instant(SCROLL_KEY, 0., 0.);
                })
                .build(kit)
                .key(key)
        };
        let (content, actions) = match step {
            Step::Diagnosis => {
                let action = if state.analysis.is_some() {
                    step_button(
                        kit,
                        lang.tr("Continue", "Continuer", "Continuar"),
                        Step::Settings,
                        ButtonVariant::Neutral,
                        "restoration-next",
                    )
                } else {
                    step_button(
                        kit,
                        lang.tr(
                            "Manual calibration",
                            "Étalonnage manuel",
                            "Calibración manual",
                        ),
                        Step::Settings,
                        ButtonVariant::Outline,
                        "restoration-manual",
                    )
                };
                (Some(controls::diagnosis(app, state)), vec![action])
            }
            Step::Settings => (
                Some(controls::settings(app, state, cx)),
                vec![
                    back_to(Step::Diagnosis),
                    render_button(
                        lang.tr(
                            "Run restoration",
                            "Lancer la restauration",
                            "Iniciar la restauración",
                        ),
                        "restoration-run",
                    ),
                ],
            ),
            Step::Restore => (
                None,
                vec![
                    back_to(Step::Settings),
                    render_button(
                        lang.tr(
                            "Retry restoration",
                            "Réessayer la restauration",
                            "Reintentar la restauración",
                        ),
                        "restoration-retry",
                    ),
                ],
            ),
            Step::Versions => unreachable!("versions require a render"),
        };
        return fields
            .children(content)
            .children(matches!(step, Step::Settings | Step::Restore).then(|| {
                ui::copy(lang.track_processing_time(), kit)
            }))
            .child(row().gap(8.).flex_wrap().children(actions))
            .into();
    };

    fields = fields
        .child(
            ui::copy(
                lang.tr(
                    "Save a restored version before going back to settings or leaving this window, or you’ll lose the restoration.",
                    "Enregistrez une version restaurée avant de revenir aux réglages ou de quitter cette fenêtre, sinon vous perdrez la restauration.",
                    "Guarda una versión restaurada antes de volver a los ajustes o salir de esta ventana. Si no, perderás la restauración.",
                ),
                kit,
            )
            .wrap()
            .key("restoration-unsaved-warning"),
        )
        .child(player::view(app, state, cx))
        .child(
            row().child(
                ui::action(lang.tr(
                    "Back to settings",
                    "Retour aux réglages",
                    "Volver a los ajustes",
                ))
                .variant(ButtonVariant::Outline)
                .on_press(|app| {
                    TrackExit::RestorationSettings.request(app);
                })
                .build(kit)
                .key("restoration-back"),
            ),
        );
    let version = &render.versions[state.selected];
    if version.master.is_none() {
        return fields.into();
    }
    fields = fields.child(
        row()
            .gap(8.)
            .flex_wrap()
            .child(
                ui::action(lang.tr(
                    "Save MP3 (320 kb/s)",
                    "Enregistrer en MP3 (320 kb/s)",
                    "Guardar en MP3 (320 kb/s)",
                ))
                .disabled(version.mp3.is_none())
                .on_press_tx(|app, tx| pick_destination(app, tx, "mp3"))
                .build(kit)
                .key("restoration-save-mp3"),
            )
            .child(
                ui::action(lang.tr(
                    "Save WAV (24-bit)",
                    "Enregistrer en WAV (24 bits)",
                    "Guardar en WAV (24 bits)",
                ))
                .on_press_tx(|app, tx| pick_destination(app, tx, "wav"))
                .build(kit)
                .key("restoration-save-wav"),
            )
            .child(
                ui::action(lang.tr(
                    "Replace original",
                    "Remplacer l’original",
                    "Reemplazar el original",
                ))
                .disabled(version.replacement.is_none())
                .on_press(|app: &mut App| {
                    if let Some(f) = &mut app.music.track_form {
                        f.restoration.confirm = true;
                    }
                })
                .build(kit),
            ),
    );
    if version.mp3.is_none() {
        fields = fields.child(ui::copy(lang.tr(
            "MP3 export is unavailable. Check that FFmpeg includes the libmp3lame encoder.",
            "L’export MP3 est indisponible. Vérifiez que FFmpeg inclut l’encodeur libmp3lame.",
            "La exportación MP3 no está disponible. Comprueba que FFmpeg incluya el codificador libmp3lame.",
        ), kit).wrap());
    }
    if state.confirm {
        fields = fields
            .child(
                ui::copy(
                    format!(
                        "{} {}",
                        lang.tr(
                            "Permanently replace this file?",
                            "Remplacer définitivement ce fichier ?",
                            "¿Reemplazar este archivo definitivamente?"
                        ),
                        source.display()
                    ),
                    kit,
                )
                .wrap(),
            )
            .child(
                row()
                    .gap(8.)
                    .child(
                        ui::action(lang.cancel())
                            .on_press(|app: &mut App| {
                                if let Some(f) = &mut app.music.track_form {
                                    f.restoration.confirm = false;
                                }
                            })
                            .build(kit),
                    )
                    .child(
                        ui::action(lang.tr(
                            "Confirm replacement",
                            "Confirmer le remplacement",
                            "Confirmar el reemplazo",
                        ))
                        .variant(ButtonVariant::Danger)
                        .on_press(|app: &mut App| publish(app, None))
                        .build(kit)
                        .no_press_on_return(),
                    ),
            );
    }
    fields.into()
}

fn step_button(
    kit: &rune_kit::Kit,
    label: &str,
    step: Step,
    variant: ButtonVariant,
    key: &'static str,
) -> El {
    ui::action(label)
        .variant(variant)
        .on_press_tx(move |app: &mut App, tx| {
            if let Some(form) = &mut app.music.track_form {
                form.restoration.step = step;
                form.error = None;
                tx.scroll_to_instant(SCROLL_KEY, 0., 0.);
            }
        })
        .build(kit)
        .key(key)
}

pub(super) fn back_to_settings(form: &mut TrackForm) {
    let state = &mut form.restoration;
    state.player.stop();
    state.render = None;
    state.confirm = false;
    state.step = Step::Settings;
    form.error = None;
}

fn pick_destination(app: &mut App, tx: &mut Tx, extension: &'static str) {
    let lang = app.language();
    let Some(form) = &app.music.track_form else {
        return;
    };
    let Some(path) = &form.file_path else { return };
    let id = form.id;
    let selected = form.restoration.selected;
    tx.save_file(
        FileDialogOptions {
            title: lang
                .tr(
                    "Save restored audio",
                    "Enregistrer le son restauré",
                    "Guardar el audio restaurado",
                )
                .into(),
            directory: path.parent().map(Path::to_owned),
            file_name: Some(format!(
                "{} - restored.{extension}",
                path.file_stem().unwrap_or_default().to_string_lossy()
            )),
            ..Default::default()
        }
        .filter(if extension == "mp3" { "MP3" } else { "WAV" }, &[extension]),
        move |app: &mut App, result, _| {
            if !app
                .music
                .track_form
                .as_ref()
                .is_some_and(|f| f.id == id && f.restoration.selected == selected)
            {
                return;
            }
            match result {
                Ok(Some(path)) => publish(app, Some(path)),
                Err(e) => app.music.track_form.as_mut().unwrap().error = Some(e.to_string()),
                Ok(None) => {}
            }
        },
    );
}

fn publish(app: &mut App, destination: Option<PathBuf>) {
    let lang = app.language();
    let (Some(form), Ok((catalog, settings))) = (&mut app.music.track_form, &mut app.catalog)
    else {
        return;
    };
    let (Some(source), Some(render)) = (&form.file_path, &form.restoration.render) else {
        return;
    };
    let version = &render.versions[form.restoration.selected];
    let target = destination.as_ref().unwrap_or(source);
    let replace = destination.is_none();
    let result = (|| -> Result<_, Box<dyn std::error::Error>> {
        let changed = lang.tr(
            "Source changed. Analyze again.",
            "La source a changé. Relancez l’analyse.",
            "El origen cambió. Vuelve a analizarlo.",
        );
        if restoration::stamp(source)? != render.stamp {
            return Err(changed.into());
        }
        let extension = target.extension().and_then(|e| e.to_str());
        let mp3 = extension.is_some_and(|e| e.eq_ignore_ascii_case("mp3"));
        if !replace
            && (target.exists() || !extension.is_some_and(|e| mp3 || e.eq_ignore_ascii_case("wav")))
        {
            return Err(lang
                .tr(
                    "Choose a new MP3 or WAV filename.",
                    "Choisissez un nouveau nom de fichier MP3 ou WAV.",
                    "Elige un nombre de archivo MP3 o WAV nuevo.",
                )
                .into());
        }
        let parent = target
            .parent()
            .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::InvalidInput))?;
        let output = if replace {
            version.replacement.as_ref()
        } else if mp3 {
            version.mp3.as_ref()
        } else {
            version.master.as_ref()
        }
        .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::Unsupported))?;
        let staged = tempfile::NamedTempFile::new_in(parent)?;
        fs::copy(output, staged.path())?;
        staged.as_file().sync_all()?;
        let tx = settings
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let source_name = source
            .to_str()
            .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::InvalidInput))?;
        let target_name = target
            .to_str()
            .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::InvalidInput))?;
        if replace && tx.query_row("SELECT EXISTS(SELECT 1 FROM tracks WHERE id!=?1 AND (file_path=?2 OR restored_file_path=?2))",params![form.id,source_name],|r|r.get::<_,bool>(0))? {
            return Err(lang.tr("Other tracks use this file. Keep both files instead.","D’autres pistes utilisent ce fichier. Gardez les deux fichiers.","Otros temas usan este archivo. Conserva ambos archivos.").into());
        }
        let count = tx.execute("UPDATE tracks SET restored_file_path=?1, prefer_restored=?2,
            original_restored=original_restored OR ?3 WHERE id=?4 AND file_path=?5 AND restored_file_path IS ?6",
            params![(!replace).then_some(target_name),!replace,replace,form.id,source_name,form.restoration.copy.as_deref().and_then(Path::to_str)])?;
        if count != 1 || restoration::stamp(source)? != render.stamp {
            return Err(changed.into());
        }
        let tracks = catalog::read_tracks(&tx, true)?;
        let backup = if replace {
            let backup = tempfile::NamedTempFile::new_in(parent)?;
            fs::copy(source, backup.path())?;
            fs::set_permissions(staged.path(), fs::metadata(source)?.permissions())?;
            library_repair::save_fingerprint(
                &tx,
                source_name,
                library_repair::fingerprint(staged.path()),
            )?;
            staged.persist(target)?;
            Some(backup)
        } else {
            staged.persist_noclobber(target)?;
            None
        };
        if let Err(e) = tx.commit() {
            if let Some(backup) = backup {
                backup.persist(target)?;
            } else {
                fs::remove_file(target)?;
            }
            return Err(e.into());
        }
        Ok(tracks)
    })();
    match result {
        Ok(tracks) => {
            catalog.music_tracks = tracks;
            form.restoration.player.stop();
            form.restoration = State {
                copy: destination,
                prefer: !replace,
                saved_prefer: !replace,
                replaced: form.restoration.replaced || replace,
                ..State::default()
            };
            form.tab = SettingsTab::Information;
            form.error = None;
            app.audio.broadcast.refresh(settings);
            app.audio.invalidate_durations();
            app.tracks_updated();
            app.notify_tracks_saved(1);
        }
        Err(e) => form.error = Some(e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restoration_steps_and_selected_version_are_visible_in_all_languages() {
        let work = tempfile::tempdir().unwrap();
        let database = work.path().join("library.sqlite");
        let source = work.path().join("sample.wav");
        fs::write(&source, []).unwrap();
        crate::catalog::seed_user_tracks(&database, &[1]).unwrap();
        let (_, mut settings) = catalog::open(&database).unwrap();
        let restored = work.path().join("sample - restored.wav");
        fs::write(&restored, []).unwrap();
        settings.db.execute("UPDATE tracks SET is_local=1,file_path=?1,restored_file_path=?2 WHERE id=1",
            [source.to_str(), restored.to_str()]).unwrap();
        for lang in Language::ALL {
            settings.set_language(lang).unwrap();
            settings
                .db
                .execute("UPDATE tracks SET prefer_restored=1 WHERE id=1", [])
                .unwrap();
            let path = database.clone();
            let mut runtime = rune::App::new(ui::spec())
                .init(move || App::new(catalog::open(&path)))
                .headless_runtime((900., 700.), rune::Env::default());
            open(&mut runtime.state, 1);
            runtime.frame(0.);
            let (x, y) = runtime.find("track-tab-restoration").unwrap();
            runtime.pointer_down(x, y);
            runtime.pointer_up(x, y);
            runtime.frame(0.3);
            for label in [
                SettingsTab::Restoration.label(lang),
                lang.tr(
                    "Track diagnosis",
                    "Diagnostic du morceau",
                    "Diagnóstico del tema",
                ),
                lang.tr("Original", "Originale", "Original"),
                lang.tr("Restored", "Restaurée", "Restaurada"),
            ] {
                assert!(
                    runtime
                        .elements()
                        .iter()
                        .any(|e| e.text.as_deref() == Some(label) && e.visible[3] > 0.),
                    "{label}"
                );
            }
            assert!(!runtime.elements().iter().any(|e| {
                e.text
                    .as_deref()
                    .is_some_and(|text| text.contains(work.path().to_str().unwrap()))
            }));

            let click = |runtime: &mut rune::Runtime<App>, key| {
                let (x, y) = runtime.find(key).unwrap_or_else(|| panic!("{key}"));
                runtime.pointer_down(x, y);
                runtime.pointer_up(x, y);
                runtime.frame(0.3);
            };
            assert!(runtime.find("restoration-diagnose").is_some());
            click(&mut runtime, "restoration-manual");
            assert_eq!(
                runtime
                    .state
                    .music
                    .track_form
                    .as_ref()
                    .unwrap()
                    .restoration
                    .current_step(),
                Step::Settings
            );
            assert!(runtime.find("restoration-strength").is_some());
            assert!(runtime.find("restore-declip").is_some());
            let (x, y) = runtime.find(SCROLL_KEY).unwrap();
            runtime.wheel(x, y, -2000.);
            runtime.frame(0.3);
            click(&mut runtime, "restoration-run");

            let (sender, receiver) = mpsc::channel();
            runtime.update(|app, _| {
                let form = app.music.track_form.as_mut().unwrap();
                let state = &mut form.restoration;
                assert_eq!(state.current_step(), Step::Restore);
                assert!(matches!(state.job, Some((Task::Render, _))) || form.error.is_some());
                state.job = Some((Task::Render, receiver));
                form.error = None;
            });
            runtime.frame(0.3);
            assert!(runtime.find("restoration-loading").is_some());
            assert!(runtime.find("restoration-progress").is_some());
            assert!(runtime.elements().iter().any(|e| {
                e.text.as_deref() == Some(runtime.state.language().track_processing_time())
                    && !e.text_cut && e.visible[3] > 0.
            }));
            assert!(runtime.find("restoration-run").is_none());
            assert!(runtime.find("restoration-retry").is_none());
            sender.send(Err("Render failed".into())).unwrap();
            runtime.frame(0.3);
            assert!(runtime.find("restoration-loading").is_none());
            assert!(runtime.find("restoration-progress").is_none());
            assert!(runtime.find("restoration-retry").is_some());
            click(&mut runtime, "restoration-back");
            assert!(runtime.find("restore-declip").is_some());
            let (x, y) = runtime.find(SCROLL_KEY).unwrap();
            runtime.wheel(x, y, -2000.);
            runtime.frame(0.3);
            click(&mut runtime, "restoration-back");

            let (sender, receiver) = mpsc::channel();
            runtime.update(|app, _| {
                app.music.track_form.as_mut().unwrap().restoration.job =
                    Some((Task::Diagnose, receiver));
            });
            sender
                .send(Ok(Outcome::Analysis(diagnostic::Analysis {
                    findings: Vec::new(),
                    music: diagnostic::LEVELS.map(music::Settings::new),
                    music_recommended: music::Strength::Medium,
                    used_models: true,
                    model_error: None,
                    equalizer: [None, None, None],
                })))
                .unwrap();
            runtime.frame(0.3);
            assert!(runtime.find("restoration-diagnose").is_none());
            assert!(runtime.find("restoration-next").is_some());

            let (x, y) = runtime.find("track-tab-playback").unwrap();
            runtime.pointer_down(x, y);
            runtime.pointer_up(x, y);
            runtime.frame(0.3);
            let elements = runtime.elements();
            let tabs = elements
                .iter()
                .find(|e| e.key.as_deref() == Some("track-settings-tabs"))
                .unwrap();
            let version = elements
                .iter()
                .find(|e| e.key.as_deref() == Some("track-restored-version"))
                .unwrap();
            assert!(version.rect[0] >= tabs.rect[0] + tabs.rect[2] + FIELDS_PADDING - 0.5);
            assert!(version.rect[1] >= tabs.rect[1]);

            click(&mut runtime, "track-tab-restoration");
            let prefer = |runtime: &rune::Runtime<App>| {
                runtime.state.music.track_form.as_ref().unwrap().restoration.prefer
            };
            assert!(prefer(&runtime));
            click(&mut runtime, "track-playback-version-picker/segment0");
            assert!(!prefer(&runtime));
            click(&mut runtime, "track-playback-version-picker/segment1");
            assert!(prefer(&runtime));
            click(&mut runtime, "track-playback-version-picker/segment0");
            click(&mut runtime, "music-track-save");
            assert!(runtime.state.music.track_form.is_none());
            let (catalog, _) = catalog::open(&database).unwrap();
            assert_eq!(catalog.find_track(1).unwrap().playback_path(), Some(source.as_path()));
        }
    }

    #[test]
    #[ignore = "requires FFmpeg and ffprobe"]
    fn restores_a_real_file_and_switches_versions_without_duplicating_the_track() {
        let work = tempfile::tempdir().unwrap();
        let database = work.path().join("library.sqlite");
        let source = work.path().join("Tango.wav");
        let copy = work.path().join("Tango - restored.mp3");
        crate::catalog::seed_user_tracks(&database, &[1]).unwrap();
        let samples: Vec<_> = (0..16000)
            .flat_map(|i| ((i as f32 * 0.3).sin().mul_add(8000., 0.) as i16).to_le_bytes())
            .collect();
        let mut wav = b"RIFF".to_vec();
        wav.extend((36 + samples.len() as u32).to_le_bytes());
        wav.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1f\0\0\x80\x3e\0\0\x02\0\x10\0data");
        wav.extend((samples.len() as u32).to_le_bytes());
        wav.extend(&samples);
        fs::write(&source, &wav).unwrap();
        let mut app = App::new(catalog::open(&database));
        let (catalog, settings) = app.catalog.as_mut().unwrap();
        settings
            .db
            .execute(
                "UPDATE tracks SET is_local=1,file_path=?1 WHERE id=1",
                [source.to_str()],
            )
            .unwrap();
        settings.refresh_local_tracks(catalog).unwrap();
        open_restoration(&mut app, 1);
        let prepare = |app: &mut App| {
            let render = restoration::render(&source, music::Settings::default()).unwrap();
            assert!(render.versions[1].replacement.is_some());
            app.music.track_form.as_mut().unwrap().restoration.selected = 1;
            app.music.track_form.as_mut().unwrap().restoration.render = Some(render);
        };
        let adjusted = music::Settings::new(music::Strength::Strong);
        let render = restoration::render(&source, adjusted).unwrap();
        let (sender, receiver) = mpsc::channel();
        let state = &mut app.music.track_form.as_mut().unwrap().restoration;
        state.settings = adjusted;
        state.step = Step::Restore;
        state.job = Some((Task::Render, receiver));
        sender.send(Ok(Outcome::Render(render))).unwrap();
        let mut runtime = rune::App::new(ui::spec())
            .init(move || app)
            .headless_runtime((640., 480.), rune::Env::default());
        runtime.frame(0.);
        runtime.frame(0.3);
        assert!(runtime.elements().iter().any(|e| {
            e.text.as_deref() == Some(Step::Versions.title(runtime.state.language()))
                && e.visible[3] > 0.
        }));
        assert!(runtime.find("restoration-unsaved-warning").is_some());
        let ([viewport_x, _, viewport_width, _], _) =
            runtime.presented("music-restoration-scroll").unwrap();
        let ([wave_x, _, wave_width, _], _) = runtime.presented("restoration-waveform").unwrap();
        let ([seek_x, _, seek_width, _], _) = runtime.presented("restoration-position").unwrap();
        assert!((wave_x - viewport_x - FIELDS_PADDING).abs() <= 1.0);
        assert!((wave_width - (viewport_width - 2.0 * FIELDS_PADDING)).abs() <= 1.0);
        assert!((seek_x - wave_x).abs() <= 1.0 && (seek_width - wave_width).abs() <= 1.0);

        let click = |runtime: &mut rune::Runtime<App>, key| {
            let (x, y) = runtime.find(key).unwrap_or_else(|| panic!("{key}"));
            runtime.pointer_down(x, y);
            runtime.pointer_up(x, y);
            runtime.frame(0.3);
        };
        click(&mut runtime, "music-track-edit-dialog/header/close");
        assert!(runtime.find("restoration-confirm-exit-dialog").is_some());
        click(&mut runtime, "restoration-keep-editing");
        assert!(runtime.find("restoration-confirm-exit-dialog").is_none());
        assert!(runtime.find("restoration-waveform").is_some());
        click(&mut runtime, "music-track-save");
        assert!(runtime.find("restoration-confirm-exit-dialog").is_some());
        click(&mut runtime, "restoration-keep-editing");
        let (x, y) = runtime.find(SCROLL_KEY).unwrap();
        runtime.wheel(x, y, -2000.);
        runtime.frame(0.3);
        click(&mut runtime, "restoration-back");
        assert!(runtime.find("restoration-confirm-exit-dialog").is_some());
        click(&mut runtime, "restoration-keep-editing");
        assert!(runtime
            .state
            .music
            .track_form
            .as_ref()
            .unwrap()
            .restoration
            .has_unsaved_versions());

        let app = &mut runtime.state;
        publish(app, Some(source.clone()));
        let form = app.music.track_form.as_ref().unwrap();
        assert!(form.error.is_some());
        assert!(form.tab == SettingsTab::Restoration);
        assert_eq!(form.restoration.current_step(), Step::Versions);

        publish(app, Some(copy.clone()));
        let form = app.music.track_form.as_ref().unwrap();
        assert!(form.error.is_none());
        assert!(form.tab == SettingsTab::Information);
        assert_eq!(form.restoration.current_step(), Step::Diagnosis);
        assert!(form.restoration.settings == music::Settings::default());
        assert_eq!(form.restoration.copy.as_deref(), Some(copy.as_path()));
        assert_eq!(fs::read(&source).unwrap(), wav);
        assert!(crate::audio::track_duration(&copy).is_some());
        let track = app.catalog.as_ref().unwrap().0.find_track(1).unwrap();
        assert_eq!(track.playback_path(), Some(copy.as_path()));
        assert!(track
            .display_title(Language::Spanish)
            .ends_with("Restaurado"));
        let (_, settings) = app.catalog.as_mut().unwrap();
        app.audio.broadcast.add(settings, 1, &source).unwrap();
        let entry = &app.audio.broadcast.entries[0];
        assert_eq!(entry.path.as_deref(), Some(copy.as_path()));
        settings
            .db
            .execute("UPDATE tracks SET prefer_restored=0 WHERE id=1", [])
            .unwrap();
        app.audio.broadcast.refresh(settings);
        assert_eq!(
            app.audio.broadcast.entries[0].path.as_deref(),
            Some(source.as_path())
        );
        settings.write("always_restored", "true").unwrap();
        app.audio.broadcast.refresh(settings);
        assert_eq!(
            app.audio.broadcast.entries[0].path.as_deref(),
            Some(copy.as_path())
        );
        fs::remove_file(&copy).unwrap();
        app.audio.broadcast.refresh(settings);
        assert_eq!(
            app.audio.broadcast.entries[0].path.as_deref(),
            Some(source.as_path())
        );
        prepare(app);
        let wav_copy = work.path().join("Tango - restored.wav");
        publish(app, Some(wav_copy.clone()));
        assert!(fs::read(&wav_copy).unwrap().starts_with(b"RIFF"));
        prepare(app);
        publish(app, None);
        let (catalog, _) = catalog::open(&database).unwrap();
        let track = catalog.find_track(1).unwrap();
        assert!(track.version.replaced && track.version.copy.is_none());
        assert_ne!(fs::read(&source).unwrap(), wav);
        assert!(crate::audio::track_duration(&source).is_some());

        runtime.update(|app, _| {
            app.music.track_form.as_mut().unwrap().tab = SettingsTab::Restoration;
            prepare(app);
        });
        let (x, y) = runtime.find(SCROLL_KEY).unwrap();
        runtime.wheel(x, y, -2000.);
        runtime.frame(0.3);
        click(&mut runtime, "restoration-back");
        click(&mut runtime, "restoration-confirm-close");
        let state = &runtime.state.music.track_form.as_ref().unwrap().restoration;
        assert_eq!(state.current_step(), Step::Settings);
        assert!(!state.has_unsaved_versions());
        assert!(runtime.find("restoration-unsaved-warning").is_none());
        click(&mut runtime, "music-track-cancel");
        assert!(runtime.state.music.track_form.is_none());
    }
}
