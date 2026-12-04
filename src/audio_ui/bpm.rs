use super::{action, copy, AudioDialog, ButtonVariant, Dialog, El, Kit, Spinner};
use crate::{
    catalog::{Catalog, Settings},
    diagnostics,
    i18n::Language,
    library::{self, BpmScanReport},
    ui::App,
};
use rune::{col, row, text, Tx};
use std::{
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
    time::{Duration, Instant},
};

#[derive(Default)]
pub(super) enum Scan {
    #[default]
    Idle,
    Running {
        receiver: Receiver<Update>,
        progress: Option<(usize, usize)>,
    },
    Finished(Result<BpmScanReport, String>),
}

pub(super) enum Update {
    Progress(usize, usize),
    Finished(Result<BpmScanReport, String>),
}

impl Scan {
    pub(super) fn running(&self) -> bool {
        matches!(self, Self::Running { .. })
    }

    // Some(true) indicates the catalog was refreshed. Other updates only redraw the settings.
    pub(super) fn poll(&mut self, settings: &Settings, catalog: &mut Catalog) -> Option<bool> {
        let Self::Running { receiver, progress } = self else {
            return None;
        };
        let mut changed = false;
        let result = loop {
            match receiver.try_recv() {
                Ok(Update::Progress(done, total)) => {
                    *progress = Some((done, total));
                    changed = true;
                }
                Ok(Update::Finished(result)) => break result,
                Err(TryRecvError::Empty) => return changed.then_some(false),
                Err(TryRecvError::Disconnected) => {
                    break Err(settings
                        .language()
                        .tr(
                            "The scan was interrupted.",
                            "L’analyse a été interrompue.",
                            "El análisis se interrumpió.",
                        )
                        .into());
                }
            }
        };
        let result = result.and_then(|report| {
            settings.refresh_bpms(catalog).map_err(|error| {
                diagnostics::failure("library", "Could not reload BPM values", &error);
                error.to_string()
            })?;
            Ok(report)
        });
        let refreshed = result.is_ok();
        *self = Self::Finished(result);
        Some(refreshed)
    }

    pub(super) fn view(&self, lang: Language, kit: &Kit, available: bool) -> El {
        let mut section = col()
            .gap(8.0)
            .child(text("BPM").font(kit.ty.body_medium).color(kit.c.text_base))
            .child(copy(
                lang.tr(
                    "Read the tempo from each linked audio file’s tags or estimate it from the audio.",
                    "Récupérez le tempo dans les tags de chaque fichier audio associé ou estimez-le à partir du son.",
                    "Lee el tempo en las etiquetas de cada archivo de audio vinculado o estímalo a partir del sonido.",
                ),
                kit,
            ))
            .child(row().child(
                action(lang.tr("Update BPM…", "Mettre à jour les BPM…", "Actualizar BPM…"))
                    .disabled(!available)
                    .on_press(|app: &mut App| set_confirmation(app, true))
                    .build(kit)
                    .key("scan-bpm"),
            ));

        match self {
            Self::Idle => {}
            Self::Running { progress, .. } => {
                let message = if let Some((done, total)) = progress {
                    match lang {
                        Language::English => format!("Analyzing tracks: {done} / {total}"),
                        Language::French => format!("Analyse des morceaux : {done} / {total}"),
                        Language::Spanish => format!("Analizando temas: {done} / {total}"),
                    }
                } else {
                    lang.tr(
                        "Preparing scan…",
                        "Préparation de l’analyse…",
                        "Preparando el análisis…",
                    )
                    .into()
                };
                section = section.child(
                    row()
                        .center_y()
                        .gap(8.0)
                        .child(Spinner::new().build(kit))
                        .child(copy(message, kit))
                        .key("bpm-scan-status"),
                );
            }
            Self::Finished(Ok(BpmScanReport {
                tagged,
                estimated,
                skipped,
            })) => {
                let message = if *tagged == 0 && *estimated == 0 && *skipped == 0 {
                    lang.tr(
                        "No tracks have a linked audio file.",
                        "Aucun morceau n’a de fichier audio associé.",
                        "Ningún tema tiene un archivo de audio vinculado.",
                    )
                    .into()
                } else {
                    match lang {
                        Language::English => format!(
                            "Scan complete. BPM from tags: {tagged} · Estimated: {estimated} · Skipped: {skipped}"
                        ),
                        Language::French => format!(
                            "Analyse terminée. BPM lus dans les tags : {tagged} · Estimés : {estimated} · Non traités : {skipped}"
                        ),
                        Language::Spanish => format!(
                            "Análisis terminado. BPM leídos de las etiquetas: {tagged} · Estimados: {estimated} · Omitidos: {skipped}"
                        ),
                    }
                };
                section = section.child(copy(message, kit).key("bpm-scan-status"));
            }
            Self::Finished(Err(error)) => {
                let message = lang.tr(
                    "Could not update BPM",
                    "Impossible de mettre à jour les BPM",
                    "No se pudieron actualizar los BPM",
                );
                section = section.child(
                    copy(format!("{message}: {error}"), kit)
                        .color(kit.c.danger.fg)
                        .key("bpm-scan-status"),
                );
            }
        }
        section.into()
    }
}

fn set_confirmation(app: &mut App, open: bool) {
    if let Some(AudioDialog::Settings {
        confirm_bpm_scan, ..
    }) = &mut app.audio.dialog
    {
        *confirm_bpm_scan = open;
        app.open_select = None;
    }
}

pub(super) fn confirmation(app: &App, kit: &Kit, lang: Language, layers: &mut Vec<El>) {
    let cancel = |app: &mut App| set_confirmation(app, false);
    Dialog::new(
        "bpm-scan-confirmation",
        lang.tr("Update BPM?", "Mettre à jour les BPM ?", "¿Actualizar los BPM?"),
    )
    .width(540.0)
    .fit()
    .open(true)
    .close_label(lang.close())
    .on_close(cancel)
    .child(
        col()
            .padding(16.0)
            .gap(12.0)
            .child(copy(
                lang.tr(
                    "Any BPM found will replace the saved value, including manually entered values. Tracks whose tempo cannot be determined keep their current BPM. Audio files are left untouched.",
                    "Chaque BPM trouvé remplacera la valeur enregistrée, y compris si elle a été saisie à la main. Si le tempo ne peut pas être déterminé, le BPM actuel sera conservé. Les fichiers audio ne seront pas modifiés.",
                    "Cada valor de BPM encontrado sustituirá al guardado, incluso si se introdujo a mano. Si no se puede determinar el tempo, se conservará el valor actual. Los archivos de audio no se modificarán.",
                ),
                kit,
            ))
            .child(
                row()
                    .gap(8.0)
                    .justify_end()
                    .child(
                        action(lang.cancel())
                            .variant(ButtonVariant::Outline)
                            .on_press(cancel)
                            .build(kit)
                            .key("cancel-bpm-scan"),
                    )
                    .child(
                        action(lang.tr("Update BPM", "Mettre à jour les BPM", "Actualizar BPM"))
                            .disabled(!app.audio.can_reset(app))
                            .on_press_tx(start)
                            .build(kit)
                            .key("confirm-bpm-scan"),
                    ),
            ),
    )
    .build(kit, layers);
}

fn start(app: &mut App, tx: &mut Tx) {
    set_confirmation(app, false);
    if !app.audio.can_reset(app) {
        return;
    }
    let Ok((_, settings)) = &app.catalog else {
        return;
    };
    let database = settings.database_path().to_owned();
    let wake = app.audio.waker.clone();
    let (sender, receiver) = mpsc::channel();
    let worker = thread::Builder::new()
        .name("library-bpm-scan".into())
        .spawn(move || {
            let publish = |update| {
                let _ = sender.send(update);
                if let Some(wake) = &wake {
                    wake();
                }
            };
            let mut last_update = Instant::now();
            let result = library::scan_bpms(&database, |done, total| {
                if done == 0 || done == total || last_update.elapsed() >= Duration::from_millis(100)
                {
                    publish(Update::Progress(done, total));
                    last_update = Instant::now();
                }
            })
            .map_err(|error| {
                diagnostics::failure("library", "BPM scan failed", &error);
                error.to_string()
            });
            publish(Update::Finished(result));
        });
    app.audio.bpm_scan = match worker {
        Ok(_) => Scan::Running {
            receiver,
            progress: None,
        },
        Err(error) => {
            diagnostics::failure("library", "Could not start BPM scan worker", &error);
            Scan::Finished(Err(error.to_string()))
        }
    };
    tx.scroll_into_view("bpm-scan-status");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{catalog, ui};
    use rune::Env;

    #[test]
    fn management_bpm_scan_requires_confirmation_and_runs_without_a_library_folder() {
        let directory = tempfile::tempdir().unwrap();
        let database = directory.path().join("catalog.sqlite");
        std::fs::write(&database, catalog::SHIPPED_DATABASE).unwrap();
        let mut rt = rune::App::new(ui::spec())
            .init(move || App::new(catalog::open(&database)))
            .headless_runtime((640.0, 480.0), Env::default());
        rt.frame(0.0);
        let click = |rt: &mut rune::Runtime<App>, key| {
            let (x, y) = rt
                .find(key)
                .unwrap_or_else(|| panic!("Missing control: {key}"));
            rt.pointer_move(x, y);
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.3);
        };
        click(&mut rt, "settings");
        click(&mut rt, "t-management");
        rt.update(|_, tx| tx.scroll_into_view("scan-bpm"));
        rt.frame(0.3);

        click(&mut rt, "scan-bpm");
        assert!(matches!(rt.state.audio.bpm_scan, Scan::Idle));
        click(&mut rt, "cancel-bpm-scan");
        assert!(matches!(rt.state.audio.bpm_scan, Scan::Idle));
        click(&mut rt, "scan-bpm");
        click(&mut rt, "confirm-bpm-scan");

        let deadline = Instant::now() + Duration::from_secs(2);
        while rt.state.audio.bpm_scan.running() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(5));
            rt.frame(0.01);
        }
        assert!(matches!(
            rt.state.audio.bpm_scan,
            Scan::Finished(Ok(BpmScanReport {
                tagged: 0,
                estimated: 0,
                skipped: 0
            }))
        ));
        rt.frame(0.3);
        assert!(rt.elements().iter().any(|item| {
            !item.exiting
                && item.visible[3] > 0.0
                && item.text.as_deref() == Some("No tracks have a linked audio file.")
        }));
    }
}
