use super::{action, copy, AudioDialog, ButtonVariant, Dialog, El, Kit};
use crate::{
    catalog::{Catalog, Settings},
    diagnostics,
    i18n::Language,
    library::{self, BpmScanReport},
    ui::{notification_card, App, NoticeKind, NOTIFICATION_DURATION},
};
use rune::{col, row, text, Tx};
use std::{
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
    time::{Duration, Instant},
};

#[derive(Clone, Copy)]
pub(super) enum Operation {
    Scan,
    Missing,
    Reset,
}

pub(super) enum Report {
    Scanned(BpmScanReport),
    Reset,
}

#[derive(Default)]
pub(super) enum Scan {
    #[default]
    Idle,
    Offered,
    Running {
        operation: Operation,
        receiver: Receiver<Update>,
        progress: Option<(usize, usize)>,
    },
    Finished {
        operation: Operation,
        result: Result<Report, String>,
        toast_until: Option<Instant>,
    },
}

pub(super) enum Update {
    Progress(usize, usize),
    Finished(Result<Report, String>),
}

impl Scan {
    pub(super) fn running(&self) -> bool {
        matches!(self, Self::Running { .. })
    }

    // Some(true) indicates the catalog was refreshed. Other updates only redraw the settings.
    pub(super) fn poll(
        &mut self,
        settings: &Settings,
        catalog: &mut Catalog,
        tx: &mut Tx,
    ) -> Option<bool> {
        if let Self::Finished { toast_until, .. } = self {
            let deadline = (*toast_until)?;
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                *toast_until = None;
                return Some(false);
            }
            tx.wake_after(remaining);
            return None;
        }
        let Self::Running {
            operation,
            receiver,
            progress,
        } = self
        else {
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
                            "The operation was interrupted.",
                            "L’opération a été interrompue.",
                            "La operación se interrumpió.",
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
        *self = Self::Finished {
            operation: *operation,
            result,
            toast_until: Some(Instant::now() + NOTIFICATION_DURATION),
        };
        tx.wake_after(NOTIFICATION_DURATION);
        Some(refreshed)
    }

    pub(super) fn toast(&self, lang: Language, app: &App) -> Option<El> {
        if matches!(self, Self::Offered) && app.audio.can_reset(app)
            && (app.audio.dialog.is_none() || app.audio.management_open())
        {
            let kit = &app.dialog_kit();
            return Some(col().key("bpm-offer").w_full().max_w(420.).gap(8.)
                .radius(8.).fill(kit.c.layer_01).border(1., kit.c.text_base.alpha(0.65))
                .padding(12.)
                .child(copy(lang.tr(
                    "Scan complete. Analyze missing BPM now?",
                    "Recensement terminé. Calculer les BPM manquants ?",
                    "Exploración terminada. ¿Calcular los BPM que faltan?",
                ), kit).wrap())
                .child(row().gap(8.).justify_end()
                    .child(action(lang.tr("Later", "Plus tard", "Más tarde"))
                        .variant(ButtonVariant::Outline)
                        .on_press(|app: &mut App| app.audio.bpm_scan = Self::Idle)
                        .build(kit).key("bpm-later"))
                    .child(action(lang.tr("Analyze BPM", "Analyser les BPM", "Analizar BPM"))
                        .on_press_tx(|app: &mut App, tx| {
                            app.audio.settings(Some(super::SettingsSection::Management));
                            start(Operation::Missing, app, tx);
                        }).build(kit).key("bpm-missing")))
                .into());
        }
        let Self::Finished {
            operation,
            result,
            toast_until: Some(_),
        } = self
        else {
            return None;
        };
        let (title, detail) = completion_message(*operation, result, lang);
        let kind = if result.is_err() { NoticeKind::Error } else { NoticeKind::Success };
        Some(notification_card(
            "bpm-scan-completion",
            title,
            Some(&detail),
            lang,
            &kind.kit(app),
            None,
            |app| {
                if let Self::Finished { toast_until, .. } = &mut app.audio.bpm_scan {
                    *toast_until = None;
                }
            },
        ))
    }

    pub(super) fn view(&self, lang: Language, kit: &Kit, available: bool) -> El {
        let mut section = col()
            .gap(8.0)
            .child(text("BPM").font(kit.ty.body_medium).color(kit.c.text_base))
            .child(copy(
                lang.tr(
                    "Analyze all linked tracks using tags or audio. This can replace saved BPM values.",
                    "L’analyse de tous les morceaux associés lit les tags ou estime le tempo à partir du son. Elle peut remplacer les BPM enregistrés.",
                    "El análisis de todos los temas vinculados lee las etiquetas o estima el tempo del audio. Puede sustituir los BPM guardados.",
                ),
                kit,
            ).wrap())
            .child(
                row()
                    .gap(8.0)
                    .child(
                        action(lang.tr("Analyze BPM", "Analyser les BPM", "Analizar BPM"))
                            .disabled(!available)
                            .on_press(|app: &mut App| set_confirmation(app, Some(Operation::Scan)))
                            .build(kit)
                            .key("scan-bpm"),
                    )
                    .child(
                        action(lang.tr(
                            "Reset BPM",
                            "Réinitialiser les BPM",
                            "Restablecer los BPM",
                        ))
                        .variant(ButtonVariant::Outline)
                        .disabled(!available)
                        .on_press(|app: &mut App| set_confirmation(app, Some(Operation::Reset)))
                        .build(kit)
                        .key("reset-bpm"),
                    ),
            );

        if let Some(status) = self.progress_view(lang, kit) {
            section = section.child(status);
        }
        section.into()
    }

    pub(super) fn progress_view(&self, lang: Language, kit: &Kit) -> Option<El> {
        match self {
            Self::Idle | Self::Offered => None,
            Self::Running {
                operation,
                progress,
                ..
            } => {
                let message = if matches!(operation, Operation::Reset) {
                    lang.tr(
                        "Resetting BPM…",
                        "Réinitialisation des BPM…",
                        "Restableciendo los BPM…",
                    )
                    .into()
                } else if let Some((done, total)) = progress.filter(|&(_, total)| total > 0) {
                    let percent = done * 100 / total;
                    match lang {
                        Language::English => format!("Analyzing tracks: {done} / {total} · {percent}%"),
                        Language::French => format!("Analyse des morceaux : {done} / {total} · {percent} %"),
                        Language::Spanish => format!("Analizando temas: {done} / {total} · {percent} %"),
                    }
                } else {
                    lang.tr(
                        "Preparing scan…",
                        "Préparation de l’analyse…",
                        "Preparando el análisis…",
                    )
                    .into()
                };
                let mut status = col().w_full().gap(6.0).key("bpm-scan-status").child(
                    row()
                        .center_y()
                        .gap(8.0)
                        .child(crate::loading::dancers(kit))
                        .child(copy(message, kit).wrap()),
                );
                if !matches!(operation, Operation::Reset) {
                    let value = progress.filter(|&(_, total)| total > 0)
                        .map(|(done, total)| done as f32 / total as f32);
                    status = status.child(rune_kit::Progress::new(value).build(kit).key("bpm-progress"));
                }
                Some(status.into())
            }
            Self::Finished {
                operation, result, ..
            } => {
                let (title, detail) = completion_message(*operation, result, lang);
                let mut status = copy(format!("{title} — {detail}"), kit).key("bpm-scan-status");
                if result.is_err() {
                    status = status.color(kit.c.danger.fg);
                }
                Some(status)
            }
        }
    }
}

fn completion_message(
    operation: Operation,
    result: &Result<Report, String>,
    lang: Language,
) -> (&'static str, String) {
    let report = match result {
        Ok(Report::Scanned(report)) => report,
        Ok(Report::Reset) => {
            return (
                lang.tr("BPM reset", "BPM réinitialisés", "BPM restablecidos"),
                lang.tr(
                    "All saved BPM values were cleared.",
                    "Tous les BPM enregistrés ont été effacés.",
                    "Se borraron todos los valores de BPM guardados.",
                )
                .into(),
            );
        }
        Err(error) => {
            return (
                match operation {
                    Operation::Scan | Operation::Missing => lang.tr(
                        "Could not update BPM",
                        "Impossible de mettre à jour les BPM",
                        "No se pudieron actualizar los BPM",
                    ),
                    Operation::Reset => lang.tr(
                        "Could not reset BPM",
                        "Impossible de réinitialiser les BPM",
                        "No se pudieron restablecer los BPM",
                    ),
                },
                error.clone(),
            );
        }
    };
    let BpmScanReport {
        tagged,
        estimated,
        skipped,
    } = report;
    let detail = if *tagged == 0 && *estimated == 0 && *skipped == 0 {
        lang.tr(
            "No tracks have a linked audio file.",
            "Aucun morceau n’a de fichier audio associé.",
            "Ningún tema tiene un archivo de audio vinculado.",
        )
        .into()
    } else {
        match lang {
            Language::English => format!(
                "BPM from tags: {tagged} · Estimated: {estimated} · Skipped: {skipped}"
            ),
            Language::French => format!(
                "BPM lus dans les tags : {tagged} · Estimés : {estimated} · Non traités : {skipped}"
            ),
            Language::Spanish => format!(
                "BPM leídos de las etiquetas: {tagged} · Estimados: {estimated} · Omitidos: {skipped}"
            ),
        }
    };
    (
        lang.tr(
            "BPM analysis complete",
            "Analyse des BPM terminée",
            "Análisis de BPM terminado",
        ),
        detail,
    )
}

fn set_confirmation(app: &mut App, operation: Option<Operation>) {
    if let Some(AudioDialog::Settings { confirm_bpm, .. }) = &mut app.audio.dialog {
        if matches!(app.audio.bpm_scan, Scan::Offered) {
            app.audio.bpm_scan = Scan::Idle;
        }
        *confirm_bpm = operation;
        app.open_select = None;
    }
}

pub(super) fn confirmation(
    operation: Operation,
    app: &App,
    kit: &Kit,
    lang: Language,
    layers: &mut Vec<El>,
) {
    let cancel = |app: &mut App| set_confirmation(app, None);
    let (id, title, description, label, variant, cancel_key, confirm_key) = match operation {
        Operation::Missing => return,
        Operation::Scan => (
            "bpm-scan-confirmation",
            lang.tr("Analyze BPM?", "Analyser les BPM ?", "¿Analizar BPM?"),
            lang.tr(
                "Any BPM found will replace the saved value, including manually entered values. Tracks whose tempo cannot be determined keep their current BPM. Audio files are left untouched.",
                "Chaque BPM trouvé remplacera la valeur enregistrée, y compris si elle a été saisie à la main. Si le tempo ne peut pas être déterminé, le BPM actuel sera conservé. Les fichiers audio ne seront pas modifiés.",
                "Cada valor de BPM encontrado sustituirá al guardado, incluso si se introdujo a mano. Si no se puede determinar el tempo, se conservará el valor actual. Los archivos de audio no se modificarán.",
            ),
            lang.tr("Analyze BPM", "Analyser les BPM", "Analizar BPM"),
            ButtonVariant::Neutral,
            "cancel-bpm-scan",
            "confirm-bpm-scan",
        ),
        Operation::Reset => (
            "bpm-reset-confirmation",
            lang.tr("Reset BPM?", "Réinitialiser les BPM ?", "¿Restablecer los BPM?"),
            lang.tr(
                "This will clear all saved BPM values, including manually entered values. Audio files are left untouched.",
                "Tous les BPM enregistrés seront effacés, y compris les valeurs saisies à la main. Les fichiers audio ne seront pas modifiés.",
                "Se borrarán todos los valores de BPM guardados, incluidos los introducidos a mano. Los archivos de audio no se modificarán.",
            ),
            lang.tr("Reset BPM", "Réinitialiser les BPM", "Restablecer los BPM"),
            ButtonVariant::Danger,
            "cancel-bpm-reset",
            "confirm-bpm-reset",
        ),
    };
    let scan_note = lang.tr(
        "You can close Settings while the analysis runs. A notification will appear when it finishes.",
        "Vous pouvez fermer les réglages pendant l’analyse. Une notification s’affichera à la fin.",
        "Puedes cerrar los ajustes durante el análisis. Recibirás una notificación cuando termine.",
    );
    Dialog::new(id, title)
        .width(540.0)
        .fit()
        .open(true)
        .close_label(lang.close())
        .on_close(cancel)
        .child(
            col()
                .padding(16.0)
                .gap(12.0)
                .child(copy(description, kit))
                .children(matches!(operation, Operation::Scan).then(|| copy(scan_note, kit)))
                .child(
                    row()
                        .gap(8.0)
                        .justify_end()
                        .child(
                            action(lang.cancel())
                                .variant(ButtonVariant::Outline)
                                .on_press(cancel)
                                .build(kit)
                                .key(cancel_key),
                        )
                        .child(
                            action(label)
                                .variant(variant)
                                .disabled(!app.audio.can_reset(app))
                                .on_press_tx(move |app, tx| start(operation, app, tx))
                                .build(kit)
                                .no_press_on_return()
                                .key(confirm_key),
                        ),
                ),
        )
        .build(kit, layers);
}

fn start(operation: Operation, app: &mut App, tx: &mut Tx) {
    set_confirmation(app, None);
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
        .name("library-bpm".into())
        .spawn(move || {
            let publish = |update| {
                let _ = sender.send(update);
                if let Some(wake) = &wake {
                    wake();
                }
            };
            let result = match operation {
                Operation::Scan | Operation::Missing => {
                    let mut last_update = Instant::now();
                    library::scan_bpms(&database, matches!(operation, Operation::Missing), |done, total| {
                        if done == 0
                            || done == total
                            || last_update.elapsed() >= Duration::from_millis(100)
                        {
                            publish(Update::Progress(done, total));
                            last_update = Instant::now();
                        }
                    })
                    .map(Report::Scanned)
                }
                Operation::Reset => library::reset_bpms(&database).map(|()| Report::Reset),
            }
            .map_err(|error| {
                diagnostics::failure("library", "BPM operation failed", &error);
                error.to_string()
            });
            publish(Update::Finished(result));
        });
    app.audio.bpm_scan = match worker {
        Ok(_) => Scan::Running {
            operation,
            receiver,
            progress: None,
        },
        Err(error) => {
            diagnostics::failure("library", "Could not start BPM worker", &error);
            Scan::Finished {
                operation,
                result: Err(error.to_string()),
                toast_until: Some(Instant::now() + NOTIFICATION_DURATION),
            }
        }
    };
    tx.scroll_into_view("bpm-scan-status");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{catalog, ui};
    use rune::Env;

    fn click(rt: &mut rune::Runtime<App>, key: &str) {
        let (x, y) = rt
            .find(key)
            .unwrap_or_else(|| panic!("Missing control: {key}"));
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.3);
    }

    #[test]
    fn management_shows_bpm_progress() {
        let directory = tempfile::tempdir().unwrap();
        let database = directory.path().join("catalog.sqlite");
        std::fs::write(&database, catalog::SHIPPED_DATABASE).unwrap();
        let mut rt = rune::App::new(ui::spec())
            .init(move || App::new(catalog::open(&database)))
            .headless_runtime((640.0, 480.0), Env::default());
        rt.frame(0.0);
        click(&mut rt, "settings");
        click(&mut rt, "t-management");
        let (sender, receiver) = mpsc::channel();
        rt.update(move |app, tx| {
            app.audio.bpm_scan = Scan::Running {
                operation: Operation::Scan,
                receiver,
                progress: None,
            };
            tx.scroll_into_view("bpm-scan-status");
        });
        rt.frame(0.3);
        assert!(rt.find("bpm-progress").is_some());
        sender.send(Update::Progress(1, 4)).unwrap();
        rt.frame(0.3);
        assert!(rt.find("bpm-progress").is_some());
        assert!(rt.elements().iter().any(|item| {
            !item.exiting && item.visible[3] > 0.0
                && item.text.as_deref() == Some("Analyzing tracks: 1 / 4 · 25%")
        }));
    }

    #[test]
    fn management_bpm_scan_requires_confirmation_and_runs_without_a_library_folder() {
        let directory = tempfile::tempdir().unwrap();
        let database = directory.path().join("catalog.sqlite");
        std::fs::write(&database, catalog::SHIPPED_DATABASE).unwrap();
        let mut rt = rune::App::new(ui::spec())
            .init(move || App::new(catalog::open(&database)))
            .headless_runtime((640.0, 480.0), Env::default());
        rt.frame(0.0);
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
        click(&mut rt, "audio-settings-dialog/header/close");
        assert!(rt.state.audio.dialog.is_none());
        click(&mut rt, "t-music");
        assert!(rt.state.active_tab.is_music_library());

        let deadline = Instant::now() + Duration::from_secs(2);
        while rt.state.audio.bpm_scan.running() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(5));
            rt.frame(0.01);
        }
        assert!(matches!(
            rt.state.audio.bpm_scan,
            Scan::Finished {
                result: Ok(Report::Scanned(BpmScanReport {
                    tagged: 0,
                    estimated: 0,
                    skipped: 0
                })),
                 toast_until: Some(_),
                ..
            }
        ));
        rt.frame(0.3);
        assert!(rt.elements().iter().any(|item| {
            !item.exiting
                && item.visible[3] > 0.0
                && item.text.as_deref() == Some("No tracks have a linked audio file.")
        }));
        click(&mut rt, "toast-region/bpm-scan-completion/top/close");
        assert!(matches!(
            rt.state.audio.bpm_scan,
            Scan::Finished {
                 toast_until: None,
                ..
            }
        ));
    }

    #[test]
    fn management_bpm_reset_clears_linked_and_unlinked_tracks_only_after_confirmation() {
        let directory = tempfile::tempdir().unwrap();
        let database = directory.path().join("catalog.sqlite");
        let audio = directory.path().join("recording.mp3");
        catalog::seed_user_tracks(&database, &[1, 6649]).unwrap();
        catalog::open(&database).unwrap();
        std::fs::write(&audio, b"recording").unwrap();
        let db = catalog::connect(&database).unwrap();
        db.execute(
            "UPDATE tracks SET bpm = 120, file_path = ?1 WHERE id = 6649",
            [audio.to_str().unwrap()],
        )
        .unwrap();
        db.execute(
            "UPDATE tracks SET bpm = 95, file_path = NULL WHERE id = (
                 SELECT min(id) FROM tracks WHERE id != 6649
             )",
            [],
        )
        .unwrap();
        let saved_bpms = || {
            db.query_row(
                "SELECT count(*) FROM tracks WHERE bpm IS NOT NULL",
                [],
                |row| row.get::<_, usize>(0),
            )
            .unwrap()
        };
        let original_count = saved_bpms();
        assert!(original_count >= 2);

        let mut rt = rune::App::new(ui::spec())
            .init(move || {
                let (catalog, mut settings) = catalog::open(&database).unwrap();
                settings.set_language(Language::French).unwrap();
                App::new(Ok((catalog, settings)))
            })
            .headless_runtime((640.0, 480.0), Env::default());
        rt.frame(0.0);
        click(&mut rt, "settings");
        click(&mut rt, "t-management");
        rt.update(|_, tx| tx.scroll_into_view("reset-bpm"));
        rt.frame(0.3);
        click(&mut rt, "reset-bpm");
        assert!(matches!(rt.state.audio.bpm_scan, Scan::Idle));
        assert_eq!(saved_bpms(), original_count);
        click(&mut rt, "cancel-bpm-reset");
        assert!(matches!(rt.state.audio.bpm_scan, Scan::Idle));
        assert_eq!(saved_bpms(), original_count);

        click(&mut rt, "reset-bpm");
        click(&mut rt, "confirm-bpm-reset");
        let deadline = Instant::now() + Duration::from_secs(2);
        while rt.state.audio.bpm_scan.running() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(5));
            rt.frame(0.01);
        }
        assert!(matches!(
            rt.state.audio.bpm_scan,
            Scan::Finished {
                result: Ok(Report::Reset),
                ..
            }
        ));
        assert_eq!(saved_bpms(), 0);
        let (catalog, _) = rt.state.catalog.as_ref().unwrap();
        assert!(catalog.tracks.iter().all(|track| track.bpm.is_none()));
        assert_eq!(std::fs::read(audio).unwrap(), b"recording");
    }
}
