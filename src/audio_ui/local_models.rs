use crate::{
    catalog::Settings,
    diagnostics,
    i18n::Language,
    restoration::models::{self, Model},
    restoration::speech::Speech,
    ui::{self, App},
};
use models::Stage;
use rune::{col, row, text, El, Waker};
use rune_kit::{ButtonVariant, Divider, Kit, Switch};
use std::{sync::mpsc, thread};

#[derive(Default)]
pub(super) struct Panel {
    job: Option<mpsc::Receiver<anyhow::Result<()>>>,
    progress: Progress,
    selection: Option<Selection>,
    details: Option<String>,
    expanded: bool,
    confirm: Option<Model>,
    error: Option<String>,
}

#[derive(Clone, Copy)]
enum Selection {
    Music,
    Restoration,
    Engines { music: bool, restoration: bool },
    Speech(Speech),
}

#[derive(Default)]
pub(crate) struct Progress {
    stage: Stage,
    receiver: Option<mpsc::Receiver<Stage>>,
}

impl Progress {
    pub(crate) fn start(&mut self, wake: Option<Waker>) -> impl Fn(Stage) + Send + 'static {
        let (sender, receiver) = mpsc::channel();
        self.stage = Stage::Prepare;
        self.receiver = Some(receiver);
        move |stage| {
            if sender.send(stage).is_ok() {
                if let Some(wake) = &wake {
                    wake();
                }
            }
        }
    }

    pub(crate) fn poll(&mut self) -> bool {
        let Some(stage) = self.receiver.as_ref().and_then(|r| r.try_iter().last()) else {
            return false;
        };
        self.stage = stage;
        true
    }

    pub(crate) fn ready(&self) -> bool {
        self.stage == Stage::Ready
    }

    pub(crate) fn view(&self, lang: Language, kit: &Kit) -> El {
        let label = ui::copy(self.label(lang), kit).wrap();
        let value = match self.stage {
            Stage::Ready => return label,
            Stage::Engine(p) | Stage::Model(_, p) => Some(p as f32 / 100.),
            _ => None,
        };
        col()
            .w_full()
            .gap(6.)
            .child(label)
            .child(rune_kit::Progress::new(value).build(kit))
    }

    fn label(&self, l: Language) -> String {
        match self.stage {
            Stage::Prepare => l.tr(
                "Preparing installation",
                "Préparation de l’installation",
                "Preparando la instalación",
            ),
            Stage::Engine(p) => {
                return format!(
                    "{} · {p} %",
                    l.tr(
                        "Downloading analysis engine",
                        "Téléchargement du moteur d’analyse",
                        "Descargando el motor de análisis"
                    )
                )
            }
            Stage::Components => l.tr(
                "Installing components. This may take a few minutes.",
                "Installation des composants. Cette étape peut prendre quelques minutes.",
                "Instalando componentes. Puede tardar unos minutos.",
            ),
            Stage::Model(name, p) => {
                return format!(
                    "{} {name} · {p} %",
                    l.tr("Downloading", "Téléchargement de", "Descargando")
                )
            }
            Stage::Check => l.tr(
                "Checking files",
                "Vérification des fichiers",
                "Verificando archivos",
            ),
            Stage::Ready => l.tr(
                "The selected models are ready.",
                "Les modèles sélectionnés sont prêts.",
                "Los modelos seleccionados están listos.",
            ),
        }
        .into()
    }
}

pub(crate) fn size(bytes: u64, lang: Language) -> String {
    let unit = lang.tr("MB", "Mo", "MB");
    let value = format!("{:.1}", bytes as f64 / 1_000_000.0);
    let value = if lang == Language::English {
        value
    } else {
        value.replace('.', ",")
    };
    format!("{value} {unit}")
}

impl Panel {
    pub(super) fn poll(&mut self, lang: Language) -> bool {
        let Some(job) = &self.job else { return false };
        match job.try_recv() {
            Ok(Ok(())) => {
                self.error = None;
                self.progress.stage = Stage::Ready;
            }
            Ok(Err(error)) => {
                let detail = format!("{error:#}");
                diagnostics::error("local_models.install", &detail);
                self.error = Some(install_error(lang, &error).into());
                self.details = Some(detail);
            }
            Err(mpsc::TryRecvError::Empty) => return self.progress.poll(),
            Err(mpsc::TryRecvError::Disconnected) => self.error = Some(failed(lang).into()),
        }
        self.job = None;
        true
    }

    pub(super) fn clear_confirmation(&mut self) {
        self.confirm = None;
    }

    pub(super) fn view(&self, app: &App, settings: &Settings, kit: &Kit) -> El {
        let lang = settings.language();
        let preference = settings.local_ai();
        let enabled = preference == Some(true);
        let busy = self.job.is_some();
        let mut body = col().w_full().padding(16.0).gap(10.0)
            .child(text(lang.tr("Local models", "Modèles locaux", "Modelos locales"))
                .font(kit.ty.body_medium).color(kit.c.text_base))
            .child(Switch::new(enabled)
                .label(lang.tr("Use local AI", "Utiliser l’IA locale", "Usar IA local"))
                .standard().on_toggle(toggle).build(kit).key("local-models-enable"))
            .child(ui::copy(lang.tr(
                "Local AI can detect tempo, singing and musical type, suggest tags and assist sound restoration. Audio stays on this device.",
                "L’IA locale peut détecter le tempo, le chant et le type musical, suggérer des étiquettes et aider à restaurer le son. L’audio reste sur cet appareil.",
                "La IA local puede detectar el tempo, el canto y el tipo musical, sugerir etiquetas y ayudar a restaurar el sonido. El audio se queda en este dispositivo.",
            ), kit).wrap())
            .children(preference.is_none().then(|| ui::copy(lang.tr(
                "Tandas Libre will ask at your first import that needs analysis.",
                "Tandas Libre te proposera l’IA au premier import qui nécessite une analyse.",
                "Tandas Libre te ofrecerá la IA en la primera importación que necesite análisis.",
            ), kit).wrap()))
            .child(ui::copy(lang.tr(
                "Sizes cover models only. The analysis engine downloads automatically during setup.",
                "Les tailles indiquées concernent les modèles seuls. Le moteur d’analyse est téléchargé automatiquement à la première installation.",
                "Los tamaños solo incluyen los modelos. El motor de análisis se descarga automáticamente en la primera instalación.",
            ), kit).wrap());
        if let Some(error) = &self.error {
            body = body.child(ui::copy(error, kit).wrap().color(kit.c.danger.fg));
            if let Some(detail) = &self.details {
                let selection = self.selection;
                body = body.child(
                    row()
                        .gap(8.)
                        .flex_wrap()
                        .children(selection.filter(|_| enabled).map(|selection| {
                            ui::action(lang.tr("Retry", "Réessayer", "Reintentar"))
                                .on_press(move |app| install(app, selection))
                                .build(kit)
                        }))
                        .child(
                            ui::action(if self.expanded {
                                lang.tr("Hide details", "Masquer les détails", "Ocultar detalles")
                            } else {
                                lang.tr(
                                    "Technical details",
                                    "Détails techniques",
                                    "Detalles técnicos",
                                )
                            })
                            .on_press(|app: &mut App| {
                                let panel = &mut app.audio.local_models;
                                panel.expanded = !panel.expanded;
                            })
                            .build(kit),
                        ),
                );
                if self.expanded {
                    body = body.child(ui::copy(detail, kit).wrap());
                }
            }
        } else if busy || self.progress.stage == Stage::Ready {
            body = body.child(self.progress.view(lang, kit));
        }
        body = body.child(app.divider(kit, Divider::horizontal()));
        for model in Model::ALL {
            let installed = model.installed_bytes();
            let usage = match model {
                Model::Speech(Speech::Whisper) => lang.tr(
                    "Transcribe Spanish vocals",
                    "Transcrire le chant en espagnol",
                    "Transcribir voces en español",
                ),
                Model::Speech(Speech::French) => lang.tr(
                    "Translate Spanish lyrics into French",
                    "Traduire les paroles espagnoles en français",
                    "Traducir letras del español al francés",
                ),
                Model::Speech(Speech::English) => lang.tr(
                    "Translate Spanish lyrics into English",
                    "Traduire les paroles espagnoles en anglais",
                    "Traducir letras del español al inglés",
                ),
                Model::Beats => lang.tr(
                    "Singing, musical types and sound diagnosis",
                    "Chant, types musicaux et diagnostic sonore",
                    "Canto, tipos musicales y diagnóstico de sonido",
                ),
                Model::BeatThis => lang.tr(
                    "BPM and musical types",
                    "BPM et types musicaux",
                    "BPM y tipos musicales",
                ),
                Model::Squim => lang.tr(
                    "Sound restoration",
                    "Restauration du son",
                    "Restauración del sonido",
                ),
            };
            let downloaded = installed.map_or_else(
                || {
                    lang.tr("Not installed", "Non installé", "No instalado")
                        .to_owned()
                },
                |bytes| {
                    format!(
                        "{}: {}",
                        lang.tr("On disk", "Sur le disque", "En disco"),
                        size(bytes, lang)
                    )
                },
            );
            let details = format!(
                "{}: {} · {downloaded}",
                lang.tr("Download", "Téléchargement", "Descarga"),
                size(model.download_bytes(), lang)
            );
            let mut item = col()
                .w_full()
                .gap(4.0)
                .child(
                    text(model.name())
                        .font(kit.ty.body_medium)
                        .color(kit.c.text_base),
                )
                .child(ui::copy(usage, kit).wrap())
                .child(ui::copy(details, kit).wrap());
            if let Model::Speech(speech) = model {
                if enabled && !model.ready() && self.confirm != Some(model) {
                    item = item.child(
                        row().child(
                            ui::action(&speech_action(speech, lang))
                                .disabled(busy)
                                .on_press(move |app| install(app, Selection::Speech(speech)))
                                .build(kit)
                                .key(format!("download-{}", model.name())),
                        ),
                    );
                }
            }
            if self.confirm == Some(model) {
                item = item
                    .child(ui::copy(if matches!(model, Model::Speech(_)) {
                        lang.tr("Remove this model? Its function will be unavailable until reinstalled.",
                            "Supprimer ce modèle ? Sa fonction restera indisponible jusqu’à sa réinstallation.",
                            "¿Eliminar este modelo? Su función no estará disponible hasta que lo reinstales.")
                    } else { lang.tr(
                        "The listed features will use classic analysis until this model is reinstalled. Models shared with PerfectSound are removed from both apps.",
                        "Les fonctions indiquées utiliseront l’analyse classique jusqu’à la réinstallation. Un modèle partagé avec PerfectSound est supprimé pour les deux apps.",
                        "Las funciones indicadas usarán el análisis clásico hasta que reinstales el modelo. Si se comparte con PerfectSound, se elimina de ambas apps.",
                    ) }, kit).wrap())
                    .child(row().gap(8.0).flex_wrap()
                        .child(ui::action(lang.tr("Confirm removal", "Confirmer la suppression", "Confirmar eliminación"))
                            .variant(ButtonVariant::Danger)
                            .on_press(move |app| remove(app, model)).build(kit))
                        .child(ui::action(lang.cancel())
                            .on_press(|app: &mut App| app.audio.local_models.confirm = None).build(kit)));
            } else if installed.is_some() {
                let remove_label = format!(
                    "{} {}",
                    lang.tr("Remove", "Supprimer", "Eliminar"),
                    model.name()
                );
                item = item.child(
                    row().child(
                        ui::action(&remove_label)
                            .disabled(busy)
                            .on_press(move |app: &mut App| {
                                app.audio.local_models.confirm = Some(model);
                                app.audio.local_models.error = None;
                            })
                            .build(kit),
                    ),
                );
            }
            body = body
                .child(item.key(model.name()))
                .child(app.divider(kit, Divider::horizontal()));
        }
        if !busy && enabled {
            let music = [Model::Beats, Model::BeatThis]
                .into_iter()
                .all(Model::ready);
            let restoration = [Model::Beats, Model::Squim].into_iter().all(Model::ready);
            let repair_music = music && !models::music_installed();
            let repair_restoration = restoration && !models::installed();
            body = body.child(
                row()
                    .gap(8.0)
                    .flex_wrap()
                    .children((!music).then(|| {
                        ui::action(lang.tr(
                            "Install music models",
                            "Installer les modèles musicaux",
                            "Instalar modelos musicales",
                        ))
                        .on_press(|app| install(app, Selection::Music))
                        .build(kit)
                    }))
                    .children((!restoration).then(|| {
                        ui::action(lang.tr(
                            "Install restoration models",
                            "Installer les modèles de restauration",
                            "Instalar modelos de restauración",
                        ))
                        .on_press(|app| install(app, Selection::Restoration))
                        .build(kit)
                    }))
                    .children((repair_music || repair_restoration).then(|| {
                        ui::action(lang.tr(
                            "Set up analysis engines",
                            "Configurer les moteurs d’analyse",
                            "Configurar motores de análisis",
                        ))
                        .on_press(move |app| {
                            install(
                                app,
                                Selection::Engines {
                                    music: repair_music,
                                    restoration: repair_restoration,
                                },
                            )
                        })
                        .build(kit)
                    })),
            );
        }
        body.into()
    }
}

fn speech_action(model: Speech, lang: Language) -> String {
    let verb = if model.downloaded() {
        lang.tr("Repair", "Réparer", "Reparar")
    } else {
        lang.tr("Download", "Télécharger", "Descargar")
    };
    format!("{verb} {}", model.name())
}

pub(crate) fn speech_installing(app: &App) -> bool {
    app.audio.local_models.job.is_some()
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum SpeechControls {
    All,
    Transcription,
    Translation,
}

pub(crate) fn speech_controls(app: &App, kit: &Kit, processing: bool, scope: SpeechControls) -> El {
    let panel = &app.audio.local_models;
    let lang = app.language();
    let enabled = app
        .catalog
        .as_ref()
        .is_ok_and(|(_, s)| s.local_ai() == Some(true));
    let busy = speech_installing(app);
    let mut body = col().w_full().gap(10.);
    if !enabled {
        body = body.child(
            Switch::new(false)
                .label(lang.tr("Use local AI", "Utiliser l’IA locale", "Usar IA local"))
                .standard()
                .on_toggle(toggle)
                .build(kit)
                .key("lyrics-enable-ai"),
        );
    }
    if busy {
        body = body.child(panel.progress.view(lang, kit));
    } else if let Some(error) = &panel.error {
        if !enabled || matches!(panel.selection, Some(Selection::Speech(_))) {
            body = body.child(ui::copy(error, kit).color(kit.c.danger.fg));
        }
    }
    let mut missing = false;
    for (model, label, key) in [
        (
            Speech::Whisper,
            lang.tr(
                "Spanish transcription",
                "Transcription en espagnol",
                "Transcripción en español",
            ),
            "lyrics-install-whisper",
        ),
        (
            Speech::French,
            lang.tr(
                "French translation",
                "Traduction française",
                "Traducción al francés",
            ),
            "lyrics-install-fr",
        ),
        (
            Speech::English,
            lang.tr(
                "English translation",
                "Traduction anglaise",
                "Traducción al inglés",
            ),
            "lyrics-install-en",
        ),
    ] {
        if (scope == SpeechControls::Translation && model == Speech::Whisper)
            || (scope == SpeechControls::Transcription && model != Speech::Whisper)
            || model.ready()
        {
            continue;
        }
        missing = true;
        let caption = format!(
            "{label} · {}",
            size(Model::Speech(model).download_bytes(), lang)
        );
        let action = speech_action(model, lang);
        body = body.child(
            row()
                .gap(8.)
                .flex_wrap()
                .items_center()
                .child(
                    text(caption)
                        .font(kit.ty.ui_medium)
                        .color(kit.c.text_base)
                        .grow(1.0),
                )
                .child(
                    ui::action(&action)
                        .disabled(!enabled || busy || processing)
                        .on_press(move |app| install(app, Selection::Speech(model)))
                        .build(kit)
                        .key(key),
                ),
        );
    }
    if missing && scope == SpeechControls::Transcription {
        body = body.child(ui::copy(lang.tr(
            "After installation, transcription starts on this device. Lyrics are saved locally.",
            "Après l’installation, la transcription démarre sur cet appareil. Les paroles sont enregistrées localement.",
            "Tras la instalación, la transcripción comienza en este dispositivo. La letra se guarda localmente.",
        ),kit));
    } else if missing && scope == SpeechControls::Translation {
        body = body.child(ui::copy(lang.tr(
            "Translations are temporary.",
            "Les traductions sont temporaires.",
            "Las traducciones son temporales.",
        ),kit));
    } else if missing {
        body = body.child(ui::copy(lang.tr(
            "Whisper transcribes vocals. Marian translations are optional. The first download also installs the local engine.",
            "Whisper transcrit le chant. Les traductions avec Marian sont facultatives. Le premier téléchargement installe aussi le moteur local.",
            "Whisper transcribe la voz. Las traducciones con Marian son opcionales. La primera descarga también instala el motor local.",
        ),kit));
    }
    body
}

fn toggle(app: &mut App) {
    let Ok((_, settings)) = &app.catalog else {
        return;
    };
    let enabled = settings.local_ai() != Some(true);
    app.audio.local_models.error = settings
        .set_local_ai(enabled)
        .err()
        .map(|error| error.to_string());
}

fn remove(app: &mut App, model: Model) {
    let lang = app.language();
    let panel = &mut app.audio.local_models;
    if panel.confirm != Some(model) || panel.job.is_some() {
        return;
    }
    panel.confirm = None;
    panel.progress = Progress::default();
    panel.details = None;
    panel.error = model.remove().err().map(|error| {
        diagnostics::error("local_models.remove", error);
        lang.tr(
            "Could not remove the model. Try again when analysis has finished.",
            "Impossible de supprimer le modèle. Réessaie quand l’analyse est terminée.",
            "No se pudo eliminar el modelo. Inténtalo cuando termine el análisis.",
        )
        .into()
    });
}

fn install(app: &mut App, selection: Selection) {
    let lang = app.language();
    let Ok((_, settings)) = &app.catalog else {
        return;
    };
    let panel = &mut app.audio.local_models;
    if settings.local_ai() != Some(true) || panel.job.is_some() {
        return;
    }
    panel.confirm = None;
    panel.error = None;
    panel.selection = Some(selection);
    panel.details = None;
    panel.expanded = false;
    let wake = app.audio.waker.clone();
    let progress = panel.progress.start(wake.clone());
    let (sender, receiver) = mpsc::channel();
    match thread::Builder::new()
        .name("install-local-models".into())
        .spawn(move || {
            let _ = sender.send(match selection {
                Selection::Speech(model) => model.install(progress),
                Selection::Music => models::install(true, progress),
                Selection::Restoration => models::install(false, progress),
                Selection::Engines { music, restoration } => {
                    models::prepare_engines(music, restoration, progress)
                }
            });
            if let Some(wake) = wake {
                wake();
            }
        }) {
        Ok(_) => panel.job = Some(receiver),
        Err(_) => panel.error = Some(failed(lang).into()),
    }
}

fn failed(lang: Language) -> &'static str {
    lang.tr(
        "Installation interrupted. See the log for details.",
        "Installation interrompue. Consulte le journal pour les détails.",
        "Instalación interrumpida. Consulta el registro para más detalles.",
    )
}

pub(crate) fn install_error(l: Language, e: &anyhow::Error) -> &'static str {
    let detail = format!("{e:#}").to_lowercase();
    let has = |terms: &[&str]| terms.iter().any(|term| detail.contains(term));
    if e.downcast_ref::<std::io::Error>()
        .is_some_and(|e| e.kind() == std::io::ErrorKind::StorageFull)
        || has(&["no space left", "disk full", "not enough space"])
    {
        l.tr(
            "Free up disk space and try again.",
            "Libère de l’espace sur le disque puis réessaie.",
            "Libera espacio en disco y vuelve a intentarlo.",
        )
    } else if has(&["sha256 mismatch", "unexpected file size"]) {
        l.tr(
            "Damaged download. Try again.",
            "Un fichier téléchargé est endommagé. Réessaie.",
            "Un archivo está dañado. Vuelve a intentarlo.",
        )
    } else if has(&["unsupported platform", "not a supported wheel"]) {
        l.tr(
            "Local AI is unavailable on this system.",
            "L’IA locale est indisponible sur ce système.",
            "La IA local no está disponible en este sistema.",
        )
    } else if matches!(
        e.downcast_ref::<ureq::Error>(),
        Some(ureq::Error::StatusCode(_))
    ) {
        l.tr(
            "The download server is unavailable. Try again later.",
            "Le serveur de téléchargement est indisponible. Réessaie plus tard.",
            "El servidor de descarga no está disponible. Inténtalo más tarde.",
        )
    } else if e.is::<ureq::Error>()
        || has(&[
            "network read",
            "timed out",
            "connection",
            "could not fetch url",
            "network is unreachable",
        ])
    {
        l.tr(
            "Download interrupted. Try again when online.",
            "Téléchargement interrompu. Réessaie quand tu es en ligne.",
            "Descarga interrumpida. Vuelve a intentarlo cuando tengas conexión.",
        )
    } else {
        failed(l)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_uses_latest_event_and_resets_on_retry() {
        let mut progress = Progress::default();
        let report = progress.start(None);
        report(Stage::Components);
        report(Stage::Model("BEATs", 38));
        assert!(progress.poll());
        assert!(progress.label(Language::French).contains("BEATs · 38 %"));
        let _retry = progress.start(None);
        report(Stage::Ready);
        assert!(!progress.poll());
        assert_eq!(progress.stage, Stage::Prepare);
    }

    #[test]
    fn installation_errors_distinguish_recovery_actions() {
        for lang in Language::ALL {
            let errors = [
                anyhow::anyhow!("SHA256 mismatch"),
                anyhow::anyhow!("Unsupported platform"),
                anyhow::anyhow!("Network read failed"),
                anyhow::Error::new(std::io::Error::from(std::io::ErrorKind::StorageFull)),
                anyhow::Error::new(ureq::Error::StatusCode(503)),
                anyhow::anyhow!("unexpected"),
            ];
            let labels: std::collections::HashSet<_> = errors
                .iter()
                .map(|error| install_error(lang, error))
                .collect();
            assert_eq!(labels.len(), errors.len());
        }
    }
}
