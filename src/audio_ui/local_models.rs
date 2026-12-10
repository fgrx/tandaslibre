use crate::{
    catalog::Settings,
    diagnostics,
    i18n::Language,
    restoration::models::{self, Model},
    ui::{self, App},
};
use rune::{col, row, text, El};
use rune_kit::{ButtonVariant, Divider, Kit, Switch};
use std::{sync::mpsc, thread};

#[derive(Default)]
pub(super) struct Panel {
    job: Option<mpsc::Receiver<Result<(), String>>>,
    confirm: Option<Model>,
    error: Option<String>,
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
            Ok(Ok(())) => self.error = None,
            Ok(Err(error)) => {
                diagnostics::error("local_models.install", error);
                self.error = Some(install_error(lang).into());
            }
            Err(mpsc::TryRecvError::Empty) => return false,
            Err(mpsc::TryRecvError::Disconnected) => self.error = Some(install_error(lang).into()),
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
                "Sizes below are for model files. Python dependencies are installed separately.",
                "Les tailles affichées concernent les fichiers des modèles. Les dépendances Python sont installées séparément.",
                "Los tamaños corresponden a los archivos de los modelos. Las dependencias de Python se instalan por separado.",
            ), kit).wrap());
        if let Some(error) = &self.error {
            body = body.child(ui::copy(error, kit).wrap().color(kit.c.danger.fg));
        }
        body = body.child(app.divider(kit, Divider::horizontal()));
        for model in Model::ALL {
            let installed = model.installed_bytes();
            let usage = match model {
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
            if self.confirm == Some(model) {
                item = item
                    .child(ui::copy(lang.tr(
                        "The listed features will use classic analysis until this model is reinstalled. Models shared with PerfectSound are removed from both apps.",
                        "Les fonctions indiquées utiliseront l’analyse classique jusqu’à la réinstallation. Un modèle partagé avec PerfectSound est supprimé pour les deux apps.",
                        "Las funciones indicadas usarán el análisis clásico hasta que reinstales el modelo. Si se comparte con PerfectSound, se elimina de ambas apps.",
                    ), kit).wrap())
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
        if busy {
            body = body.child(ui::copy(
                lang.tr(
                    "Installing local models",
                    "Installation des modèles locaux",
                    "Instalación de modelos locales",
                ),
                kit,
            ));
        } else if enabled {
            body = body.child(
                row()
                    .gap(8.0)
                    .flex_wrap()
                    .children((!models::music_installed()).then(|| {
                        ui::action(lang.tr(
                            "Install music models",
                            "Installer les modèles musicaux",
                            "Instalar modelos musicales",
                        ))
                        .on_press(|app| install(app, true))
                        .build(kit)
                    }))
                    .children((!models::installed()).then(|| {
                        ui::action(lang.tr(
                            "Install restoration models",
                            "Installer les modèles de restauration",
                            "Instalar modelos de restauración",
                        ))
                        .on_press(|app| install(app, false))
                        .build(kit)
                    })),
            );
        }
        body.into()
    }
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

fn install(app: &mut App, music: bool) {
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
    let wake = app.audio.waker.clone();
    let (sender, receiver) = mpsc::channel();
    match thread::Builder::new()
        .name("install-local-models".into())
        .spawn(move || {
            let result = if music {
                models::install_music()
            } else {
                models::install(|_| {})
            };
            let _ = sender.send(result.map_err(|error| format!("{error:#}")));
            if let Some(wake) = wake {
                wake();
            }
        }) {
        Ok(_) => panel.job = Some(receiver),
        Err(_) => panel.error = Some(install_error(lang).into()),
    }
}

fn install_error(lang: Language) -> &'static str {
    lang.tr(
        "Installation failed. Check your internet connection and Python installation (3.10–3.13 for music analysis).",
        "Échec de l’installation. Vérifie la connexion Internet et l’installation de Python (3.10 à 3.13 pour l’analyse musicale).",
        "Falló la instalación. Comprueba la conexión a Internet y la instalación de Python (3.10 a 3.13 para el análisis musical).",
    )
}
