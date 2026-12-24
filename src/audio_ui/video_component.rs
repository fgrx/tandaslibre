use super::local_models::{size, Progress};
use crate::{
    catalog::Settings,
    diagnostics,
    i18n::Language,
    restoration::ffmpeg,
    ui::{self, App, OperationNotices},
};
use rune::{col, row, text, El, Waker};
use rune_kit::{ButtonVariant, Dialog, Kit};
use std::{sync::mpsc, thread};

const DEFERRED: &str = "ffmpeg_offer_deferred";

#[derive(Default)]
pub(crate) struct Panel {
    requested: bool,
    open: bool,
    available: Option<(bool, bool)>,
    checking: Option<mpsc::Receiver<(bool, bool)>>,
    installing: Option<mpsc::Receiver<anyhow::Result<()>>>,
    progress: Progress,
    failed: bool,
}

impl Panel {
    pub(crate) fn video_ready(&self) -> bool {
        self.available.is_some_and(|(video, _)| video)
    }

    pub(crate) fn request(&mut self) {
        self.requested = true;
    }

    pub(super) fn poll(
        &mut self,
        settings: &Settings,
        visible: bool,
        wake: Option<Waker>,
        notices: &mut OperationNotices,
    ) -> bool {
        let l = settings.language();
        if let Some(rx) = &self.installing {
            let result = match rx.try_recv() {
                Ok(result) => result,
                Err(mpsc::TryRecvError::Empty) => return self.progress.poll(),
                Err(_) => Err(anyhow::anyhow!("FFmpeg installation interrupted")),
            };
            self.installing = None;
            self.failed = result.is_err();
            if let Err(error) = result {
                diagnostics::error("ffmpeg.install", format!("{error:#}"));
                notices.push_notice(
                    failure(l).into(),
                    Some(retry_hint(l).into()),
                    ui::NoticeKind::Warning,
                );
            } else {
                self.available = Some((true, true));
                self.open = false;
                notices.push(
                    l.tr("FFmpeg installed", "FFmpeg installé", "FFmpeg instalado"),
                    None,
                );
            }
            return true;
        }
        if let Some(rx) = &self.checking {
            self.available = Some(match rx.try_recv() {
                Ok(status) => status,
                Err(mpsc::TryRecvError::Empty) => return false,
                Err(_) => (false, false),
            });
            self.checking = None;
        } else if self.available.is_none() && (visible || self.requested) {
            let (tx, rx) = mpsc::channel();
            self.checking = Some(rx);
            thread::spawn(move || {
                let _ = tx.send(ffmpeg::available());
                if let Some(wake) = wake {
                    wake();
                }
            });
            return true;
        } else if !self.requested {
            return false;
        }
        if std::mem::take(&mut self.requested)
            && !self.video_ready()
            && ffmpeg::download_bytes().is_some()
            && !settings
                .db
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM settings WHERE key=?1 AND value='1')",
                    [DEFERRED],
                    |row| row.get::<_, bool>(0),
                )
                .unwrap_or(false)
        {
            self.open = true;
        }
        true
    }

    fn action(&self, l: Language, kit: &Kit) -> El {
        ui::action(if self.failed {
            l.tr("Retry", "Réessayer", "Reintentar")
        } else {
            l.tr(
                "Download and install",
                "Télécharger et installer",
                "Descargar e instalar",
            )
        })
        .variant(ButtonVariant::Submit)
        .on_press(install)
        .build(kit)
        .key("ffmpeg-install")
    }

    fn status(&self, l: Language, kit: &Kit) -> El {
        if self.installing.is_some() {
            return self.progress.view(l, kit);
        }
        if self.failed {
            return ui::copy(failure(l), kit).color(kit.c.danger.fg).wrap();
        }
        let label = match self.available {
            None => l.tr(
                "Checking availability",
                "Vérification en cours",
                "Comprobando disponibilidad",
            ),
            Some((true, true)) => l.tr(
                "FFmpeg and FFprobe are available",
                "FFmpeg et FFprobe sont disponibles",
                "FFmpeg y FFprobe están disponibles",
            ),
            Some((true, false)) => l.tr(
                "Video ready. FFprobe is missing for restoration.",
                "Vidéo disponible. FFprobe manque pour la restauration.",
                "Vídeo disponible. Falta FFprobe para la restauración.",
            ),
            Some((false, _)) => l.tr(
                "Video unavailable",
                "Vidéo indisponible",
                "Vídeo no disponible",
            ),
        };
        ui::copy(label, kit).wrap()
    }

    pub(super) fn view(&self, l: Language, kit: &Kit) -> El {
        let mut item = col()
            .w_full()
            .gap(4.)
            .child(
                text("FFmpeg")
                    .font(kit.ty.body_medium)
                    .color(kit.c.text_base),
            )
            .child(
                ui::copy(
                    l.tr(
                        "MP4, AVI and MOV video, karaoke and audio restoration.",
                        "Vidéos MP4, AVI et MOV, karaoké et restauration audio.",
                        "Vídeos MP4, AVI y MOV, karaoke y restauración de audio.",
                    ),
                    kit,
                )
                .wrap(),
            )
            .child(self.status(l, kit));
        if self.available.is_some_and(|pair| pair != (true, true)) && self.installing.is_none() {
            if let Some(bytes) = ffmpeg::download_bytes() {
                item = item.child(
                    row()
                        .center_y()
                        .gap(8.)
                        .flex_wrap()
                        .child(self.action(l, kit))
                        .child(ui::copy(size(bytes, l), kit)),
                );
            } else {
                item = item.child(
                    ui::copy(
                        l.tr(
                            "Install FFmpeg and FFprobe on your system.",
                            "Installez FFmpeg et FFprobe sur votre système.",
                            "Instala FFmpeg y FFprobe en tu sistema.",
                        ),
                        kit,
                    )
                    .wrap(),
                );
            }
        }
        item.key("ffmpeg-component")
    }

    pub(crate) fn dialog(&self, app: &App, layers: &mut Vec<El>) {
        if !self.open {
            return;
        }
        let l = app.language();
        let kit = &app.dialog_kit();
        let busy = self.installing.is_some();
        let description = if busy {
            l.tr(
                "You can close this window. Installation will continue in the background.",
                "Vous pouvez fermer cette fenêtre. L’installation continuera en arrière-plan.",
                "Puedes cerrar esta ventana. La instalación continuará en segundo plano.",
            )
            .to_owned()
        } else {
            format!("{} ({})\n{}",l.tr("Install FFmpeg to display MP4 video and play AVI and MOV files?",
                "Installer FFmpeg pour afficher les vidéos MP4 et lire les fichiers AVI et MOV ?",
                "¿Instalar FFmpeg para mostrar vídeos MP4 y reproducir archivos AVI y MOV?"),
                size(ffmpeg::download_bytes().unwrap_or_default(),l),
                l.tr("You can install FFmpeg later in Settings → Local models.",
                     "Vous pourrez installer FFmpeg plus tard dans Paramètres → Modèles locaux.",
                     "Puedes instalar FFmpeg más tarde en Ajustes → Modelos locales."))
        };
        Dialog::new(
            "video-playback",
            l.tr(
                "MP4, AVI and MOV playback",
                "Lecture des vidéos MP4, AVI et MOV",
                "Reproducción de vídeos MP4, AVI y MOV",
            ),
        )
        .open(true)
        .fit()
        .width(510.)
        .description(description)
        .close_label(l.close())
        .on_close(close)
        .child(
            col()
                .padding(12.)
                .gap(12.)
                .children((busy || self.failed).then(|| self.status(l, kit)))
                .child(
                    row()
                        .flex_wrap()
                        .gap(8.)
                        .child(
                            ui::action(if busy {
                                l.close()
                            } else {
                                l.tr("Later", "Plus tard", "Más tarde")
                            })
                            .on_press(close)
                            .build(kit)
                            .key("ffmpeg-later"),
                        )
                        .children((!busy).then(|| self.action(l, kit))),
                ),
        )
        .build(kit, layers);
    }
}

fn failure(l: Language) -> &'static str {
    l.tr(
        "FFmpeg installation failed",
        "Échec de l’installation de FFmpeg",
        "Error al instalar FFmpeg",
    )
}

fn retry_hint(l: Language) -> &'static str {
    l.tr(
        "Retry in Settings → Local models.",
        "Réessayez dans Paramètres → Modèles locaux.",
        "Reintenta en Ajustes → Modelos locales.",
    )
}

fn close(app: &mut App) {
    let panel = &mut app.audio.video_component;
    panel.open = false;
    if panel.installing.is_none() {
        if let Ok((_, settings)) = &app.catalog {
            if let Err(error) = settings.write(DEFERRED, "1") {
                diagnostics::error("ffmpeg.defer", error);
            }
        }
    }
}

fn install(app: &mut App) {
    let panel = &mut app.audio.video_component;
    if panel.installing.is_some() {
        return;
    }
    panel.failed = false;
    let wake = app.audio.waker.clone();
    let progress = panel.progress.start(wake.clone());
    let (tx, rx) = mpsc::channel();
    panel.installing = Some(rx);
    thread::spawn(move || {
        let _ = tx.send(ffmpeg::install(progress));
        if let Some(wake) = wake {
            wake();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{catalog, reference_ui::SettingsSection};

    #[test]
    fn ffmpeg_offer_is_optional_and_independent_of_ai() {
        if ffmpeg::download_bytes().is_none() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("settings.sqlite");
        catalog::seed_user_tracks(&db, &[]).unwrap();
        let (catalog, settings) = catalog::open(&db).unwrap();
        settings.set_local_ai(false).unwrap();
        let mut rt = rune::App::new(ui::spec())
            .init(move || App::new(Ok((catalog, settings))))
            .headless_runtime((900., 650.), rune::Env::default());
        rt.frame(0.3);
        rt.update(|app, _| {
            let panel = &mut app.audio.video_component;
            panel.available = Some((true, false));
            panel.request();
        });
        rt.frame(0.3);
        assert!(rt.find("ffmpeg-install").is_none());
        rt.update(|app, _| {
            let panel = &mut app.audio.video_component;
            panel.available = Some((false, false));
            panel.request();
        });
        rt.frame(0.3);
        assert!(rt.find("ffmpeg-install").is_some());
        let (x, y) = rt.find("ffmpeg-later").unwrap();
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.3);
        rt.update(|app, _| app.audio.video_component.request());
        rt.frame(0.3);
        assert!(rt.find("ffmpeg-install").is_none());
        rt.update(|app, _| app.audio.settings(Some(SettingsSection::LocalModels)));
        rt.frame(0.3);
        assert!(rt.find("ffmpeg-install").is_some());
        assert_eq!(rt.state.catalog.as_ref().unwrap().1.local_ai(), Some(false));
    }

    #[test]
    fn ffmpeg_background_install_can_retry_after_interruption() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("settings.sqlite");
        catalog::seed_user_tracks(&db, &[]).unwrap();
        let (_, settings) = catalog::open(&db).unwrap();
        let mut notices = OperationNotices::default();
        let mut panel = Panel {
            available: Some((false, false)),
            ..Default::default()
        };
        let (sender, receiver) = mpsc::channel();
        panel.installing = Some(receiver);
        drop(sender);
        assert!(panel.poll(&settings, false, None, &mut notices));
        assert!(panel.failed && !panel.video_ready());
        let (sender, receiver) = mpsc::channel();
        panel.installing = Some(receiver);
        sender.send(Ok(())).unwrap();
        assert!(panel.poll(&settings, false, None, &mut notices));
        assert!(panel.video_ready() && !panel.failed && !panel.open);
    }
}
