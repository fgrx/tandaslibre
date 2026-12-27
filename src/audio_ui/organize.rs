use super::{action, backup, copy, ButtonVariant, Dialog, El, Kit, ScrollSpec};
use crate::{
    catalog::{Catalog, Settings},
    diagnostics,
    i18n::Language,
    library_organize::{self, Plan, Report, Skip},
    ui::App,
};
use rune::{col, row, text, Tx, Waker};
use std::{
    path::PathBuf,
    sync::{
        mpsc::{self, Receiver, TryRecvError},
        Arc,
    },
    thread,
};

const DETAILS_PER_PAGE: usize = 30;

#[derive(Default)]
pub(super) enum Organize {
    #[default]
    Idle,
    Analyzing(Receiver<Result<Plan, String>>),
    Review {
        plan: Arc<Plan>,
        page: Option<usize>,
        choosing: bool,
        error: Option<String>,
    },
    Running {
        receiver: Receiver<Update>,
        progress: Option<usize>,
        total: usize,
        with_backup: bool,
    },
    Finished(Result<(Option<PathBuf>, Report), String>),
}

pub(super) enum Update {
    Progress(usize),
    Finished(Result<(Option<PathBuf>, Report), String>),
}

impl Organize {
    pub(super) fn open(&self) -> bool {
        !matches!(self, Self::Idle)
    }

    pub(super) fn running(&self) -> bool {
        matches!(self, Self::Running { .. })
    }

    pub(super) fn poll(&mut self, settings: &Settings, catalog: &mut Catalog) -> Option<bool> {
        let lang = settings.language();
        let interrupted = || {
            lang.tr(
                "The operation was interrupted.",
                "L’opération a été interrompue.",
                "La operación se interrumpió.",
            )
            .to_owned()
        };
        match self {
            Self::Analyzing(receiver) => {
                *self = match receiver.try_recv() {
                    Ok(Ok(plan)) => Self::Review {
                        plan: Arc::new(plan),
                        page: None,
                        choosing: false,
                        error: None,
                    },
                    Ok(Err(error)) => Self::Finished(Err(error)),
                    Err(TryRecvError::Empty) => return None,
                    Err(TryRecvError::Disconnected) => Self::Finished(Err(interrupted())),
                };
                Some(false)
            }
            Self::Running {
                receiver, progress, ..
            } => {
                let mut changed = false;
                let result = loop {
                    match receiver.try_recv() {
                        Ok(Update::Progress(done)) => {
                            *progress = Some(done);
                            changed = true;
                        }
                        Ok(Update::Finished(result)) => break result,
                        Err(TryRecvError::Empty) => return changed.then_some(false),
                        Err(TryRecvError::Disconnected) => break Err(interrupted()),
                    }
                };
                let committed = result.is_ok();
                *self = Self::Finished(result.and_then(|report| {
                    settings.refresh_local_tracks(catalog).map_err(|error| {
                        format!("{}: {error}", lang.tr(
                        "Library organized. Restart the app to reload the tracks",
                        "Bibliothèque rangée. Relancez l’application pour recharger les pistes",
                        "Biblioteca organizada. Reinicia la aplicación para recargar los temas",
                    ))
                    })?;
                    Ok(report)
                }));
                Some(committed)
            }
            _ => None,
        }
    }

    fn move_warning(lang: Language, kit: &Kit) -> El {
        copy(lang.tr(
            "Organizing the library will move audio files. Links to their old locations in other apps will break.",
            "Le rangement déplacera vos fichiers audio. Les liens vers leurs anciens emplacements dans d’autres applications ne fonctionneront plus.",
            "Al organizar la biblioteca se moverán los archivos de audio. Los enlaces a sus ubicaciones anteriores en otras aplicaciones dejarán de funcionar.",
        ), kit)
    }

    pub(super) fn section(&self, lang: Language, kit: &Kit, enabled: bool) -> El {
        col().gap(8.0)
            .child(text(title(lang)).font(kit.ty.body_medium).color(kit.c.text_base))
            .child(Self::move_warning(lang, kit))
            .child(copy(lang.tr(
                "Preview the new paths and review duplicates before organizing your audio files.",
                "Vérifiez les nouveaux chemins et les doublons avant de ranger vos fichiers audio.",
                "Revisa las nuevas rutas y los duplicados antes de organizar tus archivos de audio.",
            ), kit))
            .child(row().child(action(lang.tr("Organize library", "Ranger la bibliothèque", "Organizar biblioteca"))
                .disabled(!enabled).on_press(start).build(kit).key("organize-library")))
    }

    pub(super) fn dialog(
        &self,
        app: &App,
        kit: &Kit,
        size: Option<[f32; 2]>,
        layers: &mut Vec<El>,
    ) {
        let lang = app.language();
        let [width, height] = size.unwrap_or([640.0, 480.0]);
        let mut body = col().gap(12.0).padding(16.0);
        let mut footer = row().gap(8.0).justify_end().px(16.0).py(12.0);
        match self {
            Self::Idle => return,
            Self::Analyzing(_) => {
                body = body.child(spinner(
                    kit,
                    lang.tr(
                        "Analyzing files…",
                        "Analyse des fichiers…",
                        "Analizando archivos…",
                    ),
                ));
            }
            Self::Review {
                plan,
                page,
                choosing,
                error,
            } => {
                let duplicates = plan
                    .files
                    .iter()
                    .filter(|item| item.duplicate_of.is_some())
                    .count();
                let tagged = plan.files.len() - duplicates;
                let moved = plan
                    .files
                    .iter()
                    .filter(|item| item.duplicate_of.is_none() && item.source != item.target)
                    .count();
                let versions = plan.files.iter().filter(|item| item.versioned).count();
                let skipped = plan.skipped.len();
                body = body.child(Self::move_warning(lang, kit)).child(copy(lang.tr(
                    "Tanda Libre will rename files, rewrite their tags, and update the database, playlists, tandas and broadcast queue.",
                    "Tanda Libre renommera les fichiers, réécrira leurs tags et actualisera la base, les playlists, les tandas et la file de diffusion.",
                    "Tanda Libre renombrará los archivos, reescribirá sus etiquetas y actualizará la base, las listas, las tandas y la cola de difusión.",
                ), kit)).child(copy(lang.tr(
                        "Files with matching track details, format and size are merged. The newest copy goes to the Trash. Other versions are numbered. Playback stops when you start organizing.",
                        "Les fichiers de même morceau, format et taille sont fusionnés. Le dernier ajouté part à la corbeille. Les autres versions sont numérotées. La lecture s’arrête au lancement du rangement.",
                        "Los archivos del mismo tema, formato y tamaño se fusionan. El último añadido va a la papelera. Las demás versiones se numeran. La reproducción se detiene al iniciar la organización.",
                ), kit)).child(copy(match lang {
                    Language::English => format!("{moved} moves or renames · {tagged} tags to rewrite · {duplicates} merges · {versions} numbered versions · {skipped} skipped"),
                    Language::French => format!("{moved} déplacements ou renommages · {tagged} fichiers à retaguer · {duplicates} fusions · {versions} versions numérotées · {skipped} ignorés"),
                    Language::Spanish => format!("{moved} movimientos o renombrados · {tagged} archivos por etiquetar · {duplicates} fusiones · {versions} versiones numeradas · {skipped} omitidos"),
                }, kit));
                if tagged > 0 {
                    body = body.child(copy(lang.tr(
                        "We recommend backing up the database and music folder to a new ZIP outside the music folder before organizing.",
                        "Avant le rangement, nous vous conseillons de sauvegarder la base et le dossier musique dans un nouveau ZIP hors de ce dossier.",
                        "Antes de organizar, te recomendamos guardar la base de datos y la carpeta de música en un ZIP nuevo fuera de esa carpeta.",
                    ), kit));
                }
                if let Some(error) = error {
                    body = body.child(copy(error, kit).color(kit.c.danger.fg));
                }
                if !plan.files.is_empty() || !plan.skipped.is_empty() {
                    body = body.child(
                        row().child(
                            action(if page.is_some() {
                                lang.tr("Hide details", "Masquer les détails", "Ocultar detalles")
                            } else {
                                lang.tr("Show details", "Afficher les détails", "Ver detalles")
                            })
                            .variant(ButtonVariant::Outline)
                            .on_press(|app: &mut App| {
                                if let Self::Review { page, .. } = &mut app.audio.organize {
                                    *page = page.is_none().then_some(0);
                                }
                            })
                            .build(kit)
                            .key("organize-details"),
                        ),
                    );
                }
                if let Some(page) = *page {
                    let pages = (plan.files.len() + skipped).div_ceil(DETAILS_PER_PAGE);
                    if pages > 1 {
                        body = body.child(
                            row()
                                .gap(8.0)
                                .center_y()
                                .child(
                                    action(lang.tr("Previous", "Précédent", "Anterior"))
                                        .variant(ButtonVariant::Outline)
                                        .disabled(page == 0)
                                        .on_press(move |app| set_page(app, page.saturating_sub(1)))
                                        .build(kit),
                                )
                                .child(copy(format!("{} / {pages}", page + 1), kit))
                                .child(
                                    action(lang.tr("Next", "Suivant", "Siguiente"))
                                        .variant(ButtonVariant::Outline)
                                        .disabled(page + 1 == pages)
                                        .on_press(move |app| set_page(app, page + 1))
                                        .build(kit),
                                ),
                        );
                    }
                    let start = page * DETAILS_PER_PAGE;
                    let end = start + DETAILS_PER_PAGE;
                    for item in plan.files.iter().skip(start).take(DETAILS_PER_PAGE) {
                        let old = item.source.strip_prefix(&plan.root).unwrap_or(&item.source);
                        let target = item.target.strip_prefix(&plan.root).unwrap_or(&item.target);
                        let note = if item.duplicate_of.is_some() {
                            lang.tr(
                                "Merge; send to Trash",
                                "Fusion ; envoi à la corbeille",
                                "Fusionar; mover a la papelera",
                            )
                        } else {
                            lang.tr(
                                "Rewrite tags",
                                "Réécriture des tags",
                                "Reescribir etiquetas",
                            )
                        };
                        body = body.child(copy(
                            format!("{} → {} · {note}", old.display(), target.display()),
                            kit,
                        ));
                    }
                    for (path, reason) in plan
                        .skipped
                        .iter()
                        .skip(start.saturating_sub(plan.files.len()))
                        .take(end.saturating_sub(start.max(plan.files.len())))
                    {
                        body = body.child(copy(
                            format!("{} · {}", path.display(), skip(*reason, lang)),
                            kit,
                        ));
                    }
                }
                footer = footer.child(
                    action(lang.cancel())
                        .variant(ButtonVariant::Outline)
                        .disabled(*choosing)
                        .on_press(close)
                        .build(kit),
                );
                if tagged > 0 {
                    footer = footer.child(
                        action(lang.tr(
                            "Organize without backup",
                            "Ranger sans sauvegarde",
                            "Organizar sin copia",
                        ))
                        .variant(ButtonVariant::Outline)
                        .disabled(*choosing)
                        .on_press(|app: &mut App| {
                            if let Self::Review {
                                plan,
                                choosing: false,
                                ..
                            } = &app.audio.organize
                            {
                                run(app, Arc::clone(plan), None);
                            }
                        })
                        .build(kit)
                        .key("organize-without-backup"),
                    );
                    footer = footer.child(
                        action(lang.tr(
                            "Back up and organize",
                            "Sauvegarder et ranger",
                            "Guardar copia y organizar",
                        ))
                        .disabled(*choosing)
                        .on_press_tx(confirm)
                        .build(kit)
                        .key("confirm-organize"),
                    );
                }
            }
            Self::Running {
                progress,
                total,
                with_backup,
                ..
            } => {
                body = body.child(match progress {
                    None if !with_backup => spinner(
                        kit,
                        lang.tr(
                            "Checking files…",
                            "Vérification des fichiers…",
                            "Comprobando archivos…",
                        ),
                    ),
                    None => spinner(
                        kit,
                        lang.tr(
                            "Checking files and saving ZIP backup…",
                            "Vérification des fichiers et sauvegarde ZIP…",
                            "Comprobando archivos y guardando la copia ZIP…",
                        ),
                    ),
                    Some(done) if done == total => spinner(
                        kit,
                        lang.tr(
                            "Updating files and database…",
                            "Mise à jour des fichiers et de la base…",
                            "Actualizando los archivos y la base de datos…",
                        ),
                    ),
                    Some(done) => spinner(
                        kit,
                        match lang {
                            Language::English => format!("Preparing files: {done} / {total}"),
                            Language::French => {
                                format!("Préparation des fichiers : {done} / {total}")
                            }
                            Language::Spanish => format!("Preparando archivos: {done} / {total}"),
                        },
                    ),
                });
            }
            Self::Finished(result) => {
                match result {
                    Ok((backup, report)) => {
                        let Report {
                            unchanged,
                            renamed,
                            tagged,
                            merged,
                            trashed,
                            recovery,
                        } = report;
                        body = body.child(copy(match lang {
                                Language::English => format!("Library organized: {renamed} moved or renamed, {tagged} retagged, {merged} merged, {trashed} sent to Trash."),
                                Language::French => format!("Bibliothèque rangée : {renamed} fichiers déplacés ou renommés, {tagged} retagués, {merged} fusions, {trashed} envois à la corbeille."),
                                Language::Spanish => format!("Biblioteca organizada: {renamed} archivos movidos o renombrados, {tagged} etiquetados, {merged} fusionados y {trashed} enviados a la papelera."),
                        }, kit));
                        if let Some(backup) = backup {
                            body = body.child(copy(
                                format!(
                                    "{} : {}",
                                    lang.tr("Backup", "Sauvegarde", "Copia de seguridad"),
                                    backup.display()
                                ),
                                kit,
                            ));
                        }
                        if let Some(path) = recovery {
                            body = body.child(copy(
                                format!("{} : {}", lang.tr(
                                "Some originals could not be removed and are still here",
                                "Certains originaux n’ont pas pu être retirés et sont encore ici",
                                "Algunos originales no se pudieron retirar y siguen aquí",
                            ), path.display()),
                                kit,
                            ));
                        }
                        if !unchanged.is_empty() {
                            let count = unchanged.len();
                            body = body.child(copy(match lang {
                                Language::English => format!("Tags could not be written. These files and their duplicates were left in place ({count}):"),
                                Language::French => format!("Impossible d’écrire certains tags. Ces fichiers et leurs doublons sont restés à leur emplacement d’origine ({count}) :"),
                                Language::Spanish => format!("No se pudieron escribir algunas etiquetas. Estos archivos y sus duplicados siguen en su ubicación original ({count}):"),
                            }, kit).color(kit.c.danger.fg));
                            for path in unchanged {
                                body = body.child(copy(path.display().to_string(), kit));
                            }
                        }
                    }
                    Err(error) => {
                        body = body
                            .child(
                                copy(
                                    lang.tr(
                                        "Organization interrupted",
                                        "Rangement interrompu",
                                        "Organización interrumpida",
                                    ),
                                    kit,
                                )
                                .color(kit.c.danger.fg),
                            )
                            .child(copy(error, kit));
                    }
                }
                footer = footer.child(
                    action(lang.close())
                        .on_press(close)
                        .build(kit)
                        .key("close-organize-result"),
                );
            }
        }
        let mut dialog = Dialog::new("organize-library-dialog", title(lang))
            .open(true)
            .fit()
            .width((width - 32.0).min(680.0))
            .close_label(lang.close())
            .close_disabled(self.running())
            .on_close(close)
            .child(
                kit.scroll_bar(
                    col()
                        .key("organize-scroll")
                        .max_h((height - 138.0).max(144.0))
                        .min_h(0.0)
                        .scroll(ScrollSpec::default())
                        .child(body),
                ),
            );
        if !self.running() && !matches!(self, Self::Analyzing(_)) {
            dialog = dialog.child(footer);
        }
        dialog.build(kit, layers);
    }
}

fn set_page(app: &mut App, index: usize) {
    if let Organize::Review { page, .. } = &mut app.audio.organize {
        *page = Some(index);
    }
}

fn title(lang: Language) -> &'static str {
    lang.tr(
        "Library organization",
        "Rangement de la bibliothèque",
        "Organización de la biblioteca",
    )
}

fn skip(reason: Skip, lang: Language) -> &'static str {
    match reason {
        Skip::Outside => lang.tr(
            "Outside the folder or symbolic link",
            "Hors du dossier ou lien symbolique",
            "Fuera de la carpeta o enlace simbólico",
        ),
        Skip::Unavailable => lang.tr(
            "File unavailable",
            "Fichier indisponible",
            "Archivo no disponible",
        ),
        Skip::Incomplete => lang.tr(
            "Missing title or artist",
            "Titre ou artiste manquant",
            "Falta el título o el artista",
        ),
        Skip::Shared => lang.tr(
            "File linked to multiple tracks",
            "Fichier associé à plusieurs pistes",
            "Archivo vinculado a varios temas",
        ),
        Skip::Unsupported => lang.tr(
            "Unreadable or unsupported audio format",
            "Format audio illisible ou non pris en charge",
            "Formato de audio ilegible o incompatible",
        ),
    }
}

fn spinner(kit: &Kit, message: impl Into<String>) -> El {
    row()
        .center_y()
        .gap(8.0)
        .child(crate::loading::dancers(kit))
        .child(copy(message.into(), kit))
        .into()
}

fn close(app: &mut App) {
    if !app.audio.organize.running()
        && !matches!(app.audio.organize, Organize::Review { choosing: true, .. })
    {
        app.audio.organize = Organize::Idle;
    }
}

fn start(app: &mut App) {
    if !app.audio.can_organize(app) {
        return;
    }
    let Ok((_, settings)) = &app.catalog else {
        return;
    };
    let Some(root) = settings.music_directory().map(PathBuf::from) else {
        return;
    };
    let database = settings.database_path().to_owned();
    let wake = app.audio.waker.clone();
    let (sender, receiver) = mpsc::channel();
    app.audio.organize =
        match thread::Builder::new()
            .name("library-preview".into())
            .spawn(move || {
                let result =
                    library_organize::preview(&database, &root).map_err(|error| error.to_string());
                publish(&sender, &wake, result);
            }) {
            Ok(_) => Organize::Analyzing(receiver),
            Err(error) => Organize::Finished(Err(error.to_string())),
        };
}

fn confirm(app: &mut App, tx: &mut Tx) {
    let Ok((_, settings)) = &app.catalog else {
        return;
    };
    let lang = settings.language();
    let Organize::Review {
        plan,
        choosing,
        error,
        ..
    } = &mut app.audio.organize
    else {
        return;
    };
    if *choosing || plan.files.is_empty() {
        return;
    }
    let plan = Arc::clone(plan);
    *choosing = true;
    *error = None;
    tx.save_file(
        backup::destination_options(lang, "ZIP", "zip"),
        move |app: &mut App, result, _| {
            let Organize::Review {
                choosing, error, ..
            } = &mut app.audio.organize
            else {
                return;
            };
            *choosing = false;
            match result {
                Ok(Some(path)) => run(app, Arc::clone(&plan), Some(path)),
                Ok(None) => {}
                Err(failure) => *error = Some(failure.to_string()),
            }
        },
    );
}

fn run(app: &mut App, plan: Arc<Plan>, destination: Option<PathBuf>) {
    let Ok((_, settings)) = &app.catalog else {
        return;
    };
    let lang = settings.language();
    let database = settings.database_path().to_owned();
    app.audio.clear_preview();
    app.audio.broadcast.stop();
    let wake = app.audio.waker.clone();
    let total = plan.files.len();
    let with_backup = destination.is_some();
    let (sender, receiver) = mpsc::channel();
    app.audio.organize = match thread::Builder::new()
        .name("library-organize".into())
        .spawn(move || {
            let mut saved = None;
            let result = library_organize::run(
                &database,
                &plan,
                destination.as_deref(),
                |path| {
                    backup::create_new(&database, &plan.root, path, lang)?;
                    saved = Some(path.to_owned());
                    Ok(())
                },
                |done| publish(&sender, &wake, Update::Progress(done)),
            )
            .map_err(|error| {
                diagnostics::failure("library", "Could not organize library", error.as_ref());
                if let Some(destination) = saved {
                    format!(
                        "{error}\n{} : {}",
                        lang.tr("Backup", "Sauvegarde", "Copia de seguridad"),
                        destination.display()
                    )
                } else {
                    error.to_string()
                }
            })
            .map(|report| (destination, report));
            publish(&sender, &wake, Update::Finished(result));
        }) {
        Ok(_) => Organize::Running {
            receiver,
            progress: None,
            total,
            with_backup,
        },
        Err(error) => Organize::Finished(Err(error.to_string())),
    };
}

fn publish<T>(sender: &mpsc::Sender<T>, wake: &Option<Waker>, message: T) {
    let _ = sender.send(message);
    if let Some(wake) = wake {
        wake();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, io::Read, path::Path};

    fn wave(path: &Path, frames: u32) {
        let size = frames * 2;
        let mut bytes = Vec::new();
        bytes.extend(b"RIFF");
        bytes.extend((36 + size).to_le_bytes());
        bytes.extend(b"WAVEfmt ");
        bytes.extend(16_u32.to_le_bytes());
        bytes.extend([1, 0, 1, 0]);
        bytes.extend(8_000_u32.to_le_bytes());
        bytes.extend(16_000_u32.to_le_bytes());
        bytes.extend([2, 0, 16, 0]);
        bytes.extend(b"data");
        bytes.extend(size.to_le_bytes());
        bytes.resize(bytes.len() + size as usize, 0);
        fs::write(path, bytes).unwrap();
    }

    #[test]
    fn organization_skips_unwritable_tags_and_duplicates_in_a_large_batch() {
        let dir = tempfile::tempdir().unwrap();
        let library = dir.path().join("music");
        fs::create_dir(&library).unwrap();
        let database = dir.path().join("live.sqlite");
        fs::write(&database, crate::catalog::SHIPPED_DATABASE).unwrap();
        crate::catalog::open(&database).unwrap();
        let db = crate::catalog::connect(&database).unwrap();
        let tx = db.unchecked_transaction().unwrap();
        tx.execute(
            "INSERT INTO orchestras (id, name) VALUES (-1, 'Test Orchestra')",
            [],
        )
        .unwrap();
        // The extension allows reading ID3, but the writer cannot verify the audio format.
        let invalid = b"ID3\x04\0\0\0\0\0\0"
            .iter()
            .copied()
            .chain([0; 128])
            .collect::<Vec<_>>();
        for id in 1..=50 {
            let (path, title) = if matches!(id, 25 | 26) {
                let path = library.join(format!("{id}.mp3"));
                fs::write(&path, &invalid).unwrap();
                (path, "Bad recording".to_owned())
            } else {
                let path = library.join(format!("{id}.wav"));
                wave(&path, 800);
                (path, format!("Song {id}"))
            };
            tx.execute(
                "INSERT INTO tracks (id, title, musical_type_id, primary_orchestra_id, file_path, is_local)
                 VALUES (?1, ?2, (SELECT id FROM musical_types WHERE name = 'Tango' COLLATE NOCASE), -1, ?3, 1)",
                rusqlite::params![-id, title, path.to_str().unwrap()],
            ).unwrap();
            tx.execute("INSERT INTO track_orchestras VALUES (?1, -1)", [-id])
                .unwrap();
        }
        tx.commit().unwrap();
        let plan = library_organize::preview(&database, &library).unwrap();
        assert_eq!(plan.files.len(), 50);
        assert_eq!(
            plan.files
                .iter()
                .filter(|item| item.duplicate_of.is_some())
                .count(),
            1
        );
        let report = library_organize::run(
            &database,
            &plan,
            None,
            |_| panic!("Backup was not requested"),
            |_| {},
        )
        .unwrap();
        assert_eq!(report.tagged, 48);
        assert_eq!(report.merged, 0);
        assert_eq!(report.unchanged.len(), 2);
        for id in [25, 26] {
            let path = library.join(format!("{id}.mp3"));
            assert!(report.unchanged.contains(&path));
            assert_eq!(fs::read(&path).unwrap(), invalid);
            let saved: String = db
                .query_row("SELECT file_path FROM tracks WHERE id = ?1", [-id], |row| {
                    row.get(0)
                })
                .unwrap();
            assert_eq!(Path::new(&saved), path);
        }
        assert_eq!(
            plan.files
                .iter()
                .filter(|item| item.target.is_file())
                .count(),
            48
        );
    }

    #[test]
    fn organization_reuses_full_backup_and_rolls_back_files_if_the_database_rejects_paths() {
        let dir = tempfile::tempdir().unwrap();
        let library = dir.path().join("music");
        fs::create_dir(&library).unwrap();
        let database = dir.path().join("live.sqlite");
        fs::write(&database, crate::catalog::SHIPPED_DATABASE).unwrap();
        crate::catalog::open(&database).unwrap_or_else(|error| panic!("{error}"));
        let db = crate::catalog::connect(&database).unwrap();
        db.execute(
            "INSERT INTO orchestras (id, name) VALUES (-1, 'Test Orchestra')",
            [],
        )
        .unwrap();
        let genre: i64 = db
            .query_row(
                "SELECT id FROM musical_types WHERE name = 'Tango' COLLATE NOCASE",
                [],
                |row| row.get(0),
            )
            .unwrap();
        let first = library.join("old.wav");
        let second = library.join("other.wav");
        for (id, path, frames) in [(-2, &first, 800), (-1, &second, 1200)] {
            wave(path, frames);
            let tx = db.unchecked_transaction().unwrap();
            tx.execute(
                "INSERT INTO tracks (id, title, date, musical_type_id, primary_orchestra_id,
                file_path, is_local, bpm, rating, comments, instrumental)
                VALUES (?1, 'Song', '1941-02-13', ?2, -1, ?3, 1, 92, 4, 'Note', 1)",
                rusqlite::params![id, genre, path.to_str().unwrap()],
            )
            .unwrap();
            tx.execute("INSERT INTO track_orchestras VALUES (?1, -1)", [id])
                .unwrap();
            tx.commit().unwrap();
        }
        let planned = library_organize::preview(&database, &library).unwrap();
        assert_eq!(planned.files.len(), 2);
        assert!(planned.files[0].target.ends_with(
            "Test Orchestra/Tango/Instrumental/Test Orchestra - Song - Instrumental.wav"
        ));
        assert!(planned.files[1]
            .target
            .ends_with("Test Orchestra - Song - Instrumental (1941) v2.wav"));
        assert!(first.is_file() && second.is_file());
        let original = fs::read(&first).unwrap();
        let (catalog, mut settings) = crate::catalog::open(&database).unwrap();
        settings.set_music_directory(library.clone()).unwrap();
        let mut runtime = rune::App::new(crate::ui::spec())
            .init(move || App::new(Ok((catalog, settings))))
            .headless_runtime((640.0, 480.0), rune::Env::default());
        runtime.frame(0.0);
        let click = |runtime: &mut rune::Runtime<App>, key| {
            let (x, y) = runtime.find(key).unwrap_or_else(|| panic!("Missing {key}"));
            runtime.pointer_move(x, y);
            runtime.pointer_down(x, y);
            runtime.pointer_up(x, y);
            runtime.frame(0.3);
        };
        click(&mut runtime, "settings");
        click(&mut runtime, "t-management");
        runtime.update(|_, tx| tx.scroll_into_view("organize-library"));
        runtime.frame(0.3);
        click(&mut runtime, "organize-library");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while matches!(runtime.state.audio.organize, Organize::Analyzing(_))
            && std::time::Instant::now() < deadline
        {
            thread::sleep(std::time::Duration::from_millis(5));
            runtime.frame(0.02);
        }
        runtime.frame(0.3);
        click(&mut runtime, "organize-details");
        click(&mut runtime, "confirm-organize");
        let (kind, options) = runtime.file_dialog().unwrap();
        assert_eq!(kind, rune::FileDialogKind::Save);
        assert_eq!(options.filters[0].1, ["zip"]);
        runtime.resolve_file_dialog(None).unwrap();
        runtime.frame(0.3);
        assert_eq!(fs::read(&first).unwrap(), original);
        assert!(!planned.files[0].target.exists());
        assert!(runtime.find("organize-without-backup").is_some());
        drop(runtime);

        let save = |path: &Path| backup::create_new(&database, &library, path, Language::English);
        db.execute_batch(
            "CREATE TRIGGER reject_move BEFORE UPDATE OF file_path ON tracks
            BEGIN SELECT raise(ABORT, 'test rollback'); END;",
        )
        .unwrap();
        let rejected_zip = dir.path().join("rejected.zip");
        let error = library_organize::run(&database, &planned, Some(&rejected_zip), save, |_| {})
            .err()
            .expect("the trigger must reject the commit");
        assert!(error.to_string().contains("test rollback"), "{error}");
        assert_eq!(fs::read(&first).unwrap(), original);
        assert!(second.is_file() && !planned.files[0].target.exists());
        let error = library_organize::run(&database, &planned, None, save, |_| {})
            .err()
            .expect("rollback must also work without a ZIP");
        assert!(error.to_string().contains("test rollback"), "{error}");
        assert_eq!(fs::read(&first).unwrap(), original);
        assert!(second.is_file() && !planned.files[0].target.exists());
        db.execute_batch("DROP TRIGGER reject_move").unwrap();

        let archive_path = dir.path().join("backup.zip");
        library_organize::run(&database, &planned, Some(&archive_path), save, |_| {}).unwrap();
        let mut archive = zip::ZipArchive::new(fs::File::open(archive_path).unwrap()).unwrap();
        let mut backed_up = Vec::new();
        archive
            .by_name("library/old.wav")
            .unwrap()
            .read_to_end(&mut backed_up)
            .unwrap();
        assert_eq!(backed_up, original);
        assert!(!first.exists() && !second.exists());
        let target = &planned.files[0].target;
        let path: String = db
            .query_row("SELECT file_path FROM tracks WHERE id = -2", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(Path::new(&path), target);
        use lofty::{
            file::TaggedFileExt,
            tag::{ItemKey, TagType},
        };
        let tagged = lofty::read_from_path(target).unwrap();
        let tag = tagged.tag(TagType::Id3v2).unwrap();
        assert_eq!(tag.get_string(ItemKey::TrackArtist), Some("Test Orchestra"));
        assert_eq!(tag.get_string(ItemKey::ContentGroup), Some("Instrumental"));
        assert_eq!(tag.get_string(ItemKey::Comment), Some("Note"));
    }
}
