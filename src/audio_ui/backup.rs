use crate::{
    diagnostics,
    i18n::Language,
    ui::{action, copy, App},
};
use chrono::{DateTime, Utc};
use rune::{col, row, text, El, FileDialogOptions, Tx};
use rune_kit::{ButtonVariant, Dialog, Kit};
use rusqlite::{Connection, OpenFlags, MAIN_DB};
use std::{
    error::Error,
    ffi::OsString,
    fs::{self, File},
    io::{self, BufWriter, Seek, Write},
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
    time::SystemTime,
};
use tempfile::NamedTempFile;
use walkdir::WalkDir;
use zip::{write::SimpleFileOptions, ZipArchive, ZipWriter};

const ARCHIVED_DATABASE: &str = "tandas-libre.sqlite";

#[derive(Default)]
pub(super) struct Backup {
    status: Option<Status>,
    restore: Option<PathBuf>,
    reveal_error: Option<String>,
}

enum Status {
    ChoosingFile,
    Running(Receiver<Result<PathBuf, String>>),
    Finished(Result<PathBuf, String>),
    Restored(Result<(), String>),
}

#[derive(Clone, Copy)]
enum Scope {
    Database,
    DatabaseAndFiles,
}

impl Backup {
    pub(super) fn cancel_restore(&mut self) {
        self.restore = None;
    }

    pub(super) fn busy(&self) -> bool {
        matches!(self.status, Some(Status::ChoosingFile | Status::Running(_)))
    }

    pub(super) fn poll(&mut self, lang: Language) -> bool {
        let Some(Status::Running(receiver)) = &self.status else {
            return false;
        };
        let result = match receiver.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => Err(lang
                .tr(
                    "The backup was interrupted.",
                    "La sauvegarde a été interrompue.",
                    "La copia de seguridad se interrumpió.",
                )
                .into()),
        };
        self.status = Some(Status::Finished(result));
        true
    }

    pub(super) fn view(&self, app: &App, kit: &Kit, has_library: bool) -> El {
        let lang = app.language();
        let busy = self.busy() || app.audio.organize.open();
        let title = lang.tr(
            "Backup and restore",
            "Sauvegarde et restauration",
            "Copias de seguridad y restauración",
        );
        let mut section = col()
            .gap(8.0)
            .child(text(title).font(kit.ty.body_medium).color(kit.c.text_base))
            .child(copy(
                if has_library {
                    lang.tr(
                        "A full backup includes the database and both library folders.",
                        "La sauvegarde complète inclut la base de données et les deux dossiers des bibliothèques.",
                        "La copia completa incluye la base de datos y ambas carpetas de biblioteca.",
                    )
                } else {
                    lang.tr(
                        "Choose a music library folder above to enable full backups.",
                        "Choisissez un dossier de bibliothèque ci-dessus pour activer la sauvegarde complète.",
                        "Elige arriba una carpeta de biblioteca para activar la copia completa.",
                    )
                },
                kit,
            ))
            .child(
                row()
                    .gap(8.0)
                    .flex_wrap()
                    .child(
                        action(lang.tr(
                            "Full backup",
                            "Sauvegarde complète",
                            "Copia de seguridad completa",
                        ))
                        .disabled(busy || !has_library)
                        .on_press_tx(|app, tx| {
                            choose_destination(app, tx, Scope::DatabaseAndFiles)
                        })
                        .build(kit)
                        .key("backup-with-files"),
                    )
                    .child(
                        action(lang.tr(
                            "Back up database only",
                            "Sauvegarder la base seule",
                            "Copiar solo la base de datos",
                        ))
                        .disabled(busy)
                        .on_press_tx(|app, tx| choose_destination(app, tx, Scope::Database))
                        .build(kit)
                        .key("backup-database"),
                    )
                    .child(
                        action(lang.tr(
                            "Restore database",
                            "Restaurer la base de données",
                            "Restaurar la base de datos",
                        ))
                        .disabled(busy || !app.audio.can_reset(app))
                        .on_press_tx(choose_restore_file)
                        .build(kit)
                        .key("restore-database"),
                    ),
            );
        match &self.status {
            Some(Status::Running(_)) => {
                section = section.child(
                    row()
                        .gap(8.0)
                        .center_y()
                        .child(crate::loading::dancers(kit))
                        .child(copy(
                            lang.tr(
                                "Creating backup…",
                                "Sauvegarde en cours…",
                                "Creando copia de seguridad…",
                            ),
                            kit,
                        )),
                )
            }
            Some(Status::Finished(result)) => {
                let message = match result {
                    Ok(path) => {
                        let label = lang.tr(
                            "Backup saved",
                            "Sauvegarde enregistrée",
                            "Copia de seguridad guardada",
                        );
                        copy(format!("{label}: {}", path.display()), kit)
                    }
                    Err(detail) => {
                        let label = lang.tr(
                            "Could not create the backup",
                            "Impossible de créer la sauvegarde",
                            "No se pudo crear la copia de seguridad",
                        );
                        copy(format!("{label}: {detail}"), kit).color(kit.c.danger.fg)
                    }
                };
                section = section.child(message.wrap_anywhere());
            }
            Some(Status::Restored(result)) => {
                let message = match result {
                    Ok(()) => copy(
                        lang.tr(
                            "Database restored.",
                            "Base de données restaurée.",
                            "Base de datos restaurada.",
                        ),
                        kit,
                    ),
                    Err(detail) => {
                        let label = lang.tr(
                            "Could not restore the database",
                            "Impossible de restaurer la base de données",
                            "No se pudo restaurar la base de datos",
                        );
                        copy(format!("{label}: {detail}"), kit).color(kit.c.danger.fg)
                    }
                };
                section = section.child(message.wrap_anywhere());
            }
            _ => {}
        }
        section = section.child(
            row().child(
                action(lang.tr(
                    "Open database folder",
                    "Ouvrir le dossier de la base de données",
                    "Abrir la carpeta de la base de datos",
                ))
                .on_press(|app: &mut App| {
                    if let Ok((_, settings)) = &app.catalog {
                        app.audio.backup.reveal_error =
                            crate::audio::reveal(settings.database_path(), settings.language())
                                .err()
                                .map(|error| error.to_string());
                    }
                })
                .build(kit)
                .key("reveal-database"),
            ),
        );
        if let Some(error) = &self.reveal_error {
            let label = lang.tr(
                "Could not open the database folder",
                "Impossible d’ouvrir le dossier de la base de données",
                "No se pudo abrir la carpeta de la base de datos",
            );
            section = section.child(
                copy(format!("{label}: {error}"), kit)
                    .wrap_anywhere()
                    .color(kit.c.danger.fg),
            );
        }
        section.into()
    }

    pub(super) fn confirm_restore(&self, app: &App, kit: &Kit, layers: &mut Vec<El>) {
        let Some(path) = &self.restore else {
            return;
        };
        let lang = app.language();
        let cancel = |app: &mut App| app.audio.backup.cancel_restore();
        let title = lang.tr(
            "Restore the database?",
            "Restaurer la base de données ?",
            "¿Restaurar la base de datos?",
        );
        Dialog::new("restore-database-confirmation", title)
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
                            "The backup will replace the current database, including your playlists, tandas and settings. Playback will stop. Audio files will stay as they are.",
                            "La sauvegarde remplacera la base actuelle, y compris vos playlists, vos tandas et vos réglages. La lecture s’arrêtera. Les fichiers audio resteront tels quels.",
                            "La copia reemplazará la base actual, incluidas tus listas de reproducción, tandas y preferencias. Se detendrá la reproducción. Los archivos de audio se conservarán tal como están.",
                        ),
                        kit,
                    ))
                    .child(copy(path.display().to_string(), kit).wrap_anywhere())
                    .child(
                        row()
                            .gap(8.0)
                            .justify_end()
                            .child(
                                action(lang.cancel())
                                    .variant(ButtonVariant::Outline)
                                    .on_press(cancel)
                                    .build(kit)
                                    .key("cancel-restore-database"),
                            )
                            .child(
                                action(lang.tr("Restore", "Restaurer", "Restaurar"))
                                    .variant(ButtonVariant::Danger)
                                    .disabled(!app.audio.can_reset(app))
                                    .on_press_tx(restore_database)
                                    .build(kit)
                                    .no_press_on_return()
                                    .key("confirm-restore-database"),
                            ),
                    ),
            )
            .build(kit, layers);
    }
}

fn choose_destination(app: &mut App, tx: &mut Tx, scope: Scope) {
    let Ok((_, settings)) = &app.catalog else {
        return;
    };
    if app.audio.backup.busy() || app.audio.organize.open() {
        return;
    }
    let library = match scope {
        Scope::Database => None,
        Scope::DatabaseAndFiles => {
            let Some(directory) = settings.music_directory() else {
                return;
            };
            Some(directory.to_owned())
        }
    };
    let database = settings.database_path().to_owned();
    let lang = settings.language();
    let (label, extension) = match scope {
        Scope::Database => ("SQLite", "sqlite"),
        Scope::DatabaseAndFiles => ("ZIP", "zip"),
    };
    app.audio.backup.status = Some(Status::ChoosingFile);
    tx.save_file(
        destination_options(lang, label, extension),
        move |app: &mut App, result, _| {
            let destination = match result {
                Ok(Some(path)) => path,
                Ok(None) => {
                    app.audio.backup.status = None;
                    return;
                }
                Err(error) => {
                    app.audio.backup.status = Some(Status::Finished(Err(error.to_string())));
                    return;
                }
            };
            let wake = app.audio.waker.clone();
            let (sender, receiver) = mpsc::channel();
            let worker = thread::Builder::new().name("backup".into()).spawn(move || {
                let result = create(&database, library.as_deref(), &destination, lang)
                    .map(|()| destination)
                    .map_err(|error| {
                        diagnostics::failure("backup", "Could not create backup", error.as_ref());
                        error.to_string()
                    });
                let _ = sender.send(result);
                if let Some(wake) = wake {
                    wake();
                }
            });
            app.audio.backup.status = Some(match worker {
                Ok(_) => Status::Running(receiver),
                Err(error) => Status::Finished(Err(error.to_string())),
            });
        },
    );
}

fn choose_restore_file(app: &mut App, tx: &mut Tx) {
    if !app.audio.can_reset(app) || app.audio.backup.busy() {
        return;
    }
    let lang = app.language();
    app.audio.backup.status = Some(Status::ChoosingFile);
    tx.open_file(
        FileDialogOptions {
            title: lang
                .tr(
                    "Choose a backup",
                    "Choisir une sauvegarde",
                    "Elegir una copia de seguridad",
                )
                .into(),
            ..Default::default()
        }
        .filter("SQLite / ZIP", &["sqlite", "zip"]),
        |app: &mut App, result, _| {
            app.audio.backup.status = None;
            match result {
                Ok(path) => app.audio.backup.restore = path,
                Err(error) => {
                    app.audio.backup.status = Some(Status::Restored(Err(error.to_string())))
                }
            }
        },
    );
}

fn restore_database(app: &mut App, tx: &mut Tx) {
    if !app.audio.can_reset(app) || app.audio.backup.busy() {
        return;
    }
    let (Some(path), Ok((catalog, settings))) = (app.audio.backup.restore.take(), &mut app.catalog)
    else {
        return;
    };
    app.audio.backup.status = Some(Status::Restored(match restore(settings, &path) {
        Ok(restored) => {
            *catalog = restored;
            app.database_restored(tx);
            Ok(())
        }
        Err(error) => {
            diagnostics::failure("backup", "Could not restore database", error.as_ref());
            Err(error.to_string())
        }
    }));
}

fn restore(
    settings: &mut crate::catalog::Settings,
    source: &Path,
) -> Result<crate::catalog::Catalog, Box<dyn Error>> {
    let staging = tempfile::tempdir()?;
    let snapshot = staging.path().join(ARCHIVED_DATABASE);
    if source
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("zip"))
    {
        let mut archive = ZipArchive::new(File::open(source)?)?;
        // Only read the database entry; never extract audio files or archive paths.
        io::copy(
            &mut archive.by_name(ARCHIVED_DATABASE)?,
            &mut File::create(&snapshot)?,
        )?;
    } else {
        let database = Connection::open_with_flags(source, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        database.backup(MAIN_DB, &snapshot, None::<fn(_)>)?;
    }
    settings.restore_database(&snapshot)
}

pub(super) fn destination_options(
    lang: Language,
    label: &str,
    extension: &str,
) -> FileDialogOptions {
    let now = DateTime::<Utc>::from(SystemTime::now());
    FileDialogOptions {
        title: lang
            .tr(
                "Save backup",
                "Enregistrer la sauvegarde",
                "Guardar la copia de seguridad",
            )
            .into(),
        file_name: Some(format!(
            "tandas-libre-{}.{extension}",
            now.format("%Y-%m-%d-%H%M%S")
        )),
        ..Default::default()
    }
    .filter(label, &[extension])
}

pub(super) fn create(
    database: &Path,
    library: Option<&Path>,
    destination: &Path,
    lang: Language,
) -> Result<(), Box<dyn Error>> {
    create_archive(database, library, destination, lang, true)
}

pub(super) fn create_new(
    database: &Path,
    library: &Path,
    destination: &Path,
    lang: Language,
) -> Result<(), Box<dyn Error>> {
    create_archive(database, Some(library), destination, lang, false)
}

fn create_archive(
    database: &Path,
    library: Option<&Path>,
    destination: &Path,
    lang: Language,
    replace: bool,
) -> Result<(), Box<dyn Error>> {
    let filename = destination.file_name().ok_or("Missing backup file name")?;
    let destination = std::path::absolute(destination)?;
    let parent = destination
        .parent()
        .ok_or("Missing backup destination folder")?;
    let parent = parent.canonicalize()?;
    let destination = parent.join(filename);
    let db_path = database.canonicalize()?;
    let mut excluded = [database, db_path.as_path()]
        .into_iter()
        .flat_map(|path| [path.to_owned(), crate::track_edit::lyrics::database_path(path)])
        .flat_map(|path| {
            ["", "-journal", "-wal", "-shm"].map(|suffix| {
                let mut file = OsString::from(path.as_os_str());
                file.push(suffix);
                PathBuf::from(file)
            })
        })
        .collect::<Vec<_>>();
    if excluded.iter().any(|file| {
        same_path(file, &destination)
            || same_file::is_same_file(file, &destination).unwrap_or(false)
    }) {
        return Err(lang
            .tr(
                "Choose a new file, away from the active database.",
                "Choisissez un nouveau fichier, distinct de la base de données active.",
                "Elige un archivo nuevo, distinto de la base de datos activa.",
            )
            .into());
    }
    if fs::symlink_metadata(&destination).is_ok_and(|entry| !entry.is_file()) {
        return Err(lang
            .tr(
                "Choose a regular file as the backup destination.",
                "Choisissez un fichier ordinaire comme destination de la sauvegarde.",
                "Elige un archivo normal como destino de la copia de seguridad.",
            )
            .into());
    }
    // Keep temporary files beside the destination so publication is an atomic rename.
    let mut output = NamedTempFile::new_in(&parent)?;
    let source = Connection::open_with_flags(db_path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let Some(library) = library else {
        source.backup(MAIN_DB, output.path(), None::<fn(_)>)?;
        return publish(output, &destination, replace);
    };
    let library = library
        .canonicalize()
        .ok()
        .filter(|path| path.is_dir())
        .ok_or_else(|| {
            format!(
                "{}: {}",
                lang.tr(
                    "The music library folder is unavailable",
                    "Le dossier de la bibliothèque musicale est indisponible",
                    "La carpeta de la biblioteca musical no está disponible",
                ),
                library.display()
            )
        })?;
    let snapshot = NamedTempFile::new_in(&parent)?;
    source.backup(MAIN_DB, snapshot.path(), None::<fn(_)>)?;
    drop(source);
    // The destination may be inside the library. Don't include this backup or a live copy of SQLite.
    excluded.extend([
        destination.clone(),
        output.path().into(),
        snapshot.path().into(),
    ]);
    write_archive(output.as_file_mut(), snapshot.path(), &library, &excluded)?;
    publish(output, &destination, replace)
}

fn same_path(left: &Path, right: &Path) -> bool {
    left == right
        || left
            .file_name()
            .zip(right.file_name())
            .is_some_and(|(left_name, right_name)| {
                left_name.eq_ignore_ascii_case(right_name)
                    && left
                        .parent()
                        .zip(right.parent())
                        .is_some_and(|(left, right)| {
                            left == right || same_file::is_same_file(left, right).unwrap_or(false)
                        })
            })
}

fn write_archive(
    output: &mut File,
    snapshot: &Path,
    library: &Path,
    excluded: &[PathBuf],
) -> Result<(), Box<dyn Error>> {
    let mut zip = ZipWriter::new(BufWriter::new(output));
    add_file(&mut zip, ARCHIVED_DATABASE, snapshot)?;
    let db = crate::catalog::connect(snapshot)?;
    let cortinas = crate::library::roots::cortinas(&db)?
        .map(|p| p.canonicalize()).transpose()?;
    let mut roots = vec![(library, "library")];
    if let Some(path) = cortinas.as_deref().filter(|p| !p.starts_with(library)) {
        roots.push((path,"cortinas"));
    }
    for (library, prefix) in roots {
        for entry in WalkDir::new(library) {
            let entry = entry?;
            let path = entry.path();
            if excluded.iter().any(|file| {
                file == path
                    || (same_path(file, path) && same_file::is_same_file(file, path).unwrap_or(false))
            }) {
                continue;
            }
            add_library_entry(&mut zip, library, prefix, &entry)
                .map_err(|error| format!("{}: {error}", path.display()))?;
        }
    }
    zip.finish()?.flush()?;
    Ok(())
}

fn add_library_entry(
    zip: &mut ZipWriter<impl Write + Seek>,
    library: &Path,
    prefix: &str,
    entry: &walkdir::DirEntry,
) -> Result<(), Box<dyn Error>> {
    let path = entry.path();
    let name = Path::new(prefix).join(path.strip_prefix(library)?);
    let name = name.to_str().ok_or("File name is not valid UTF-8")?;
    let name = name.replace(std::path::MAIN_SEPARATOR, "/");
    let file_type = entry.file_type();
    let options = SimpleFileOptions::default();
    if file_type.is_dir() {
        zip.add_directory(name, options)?;
    } else if file_type.is_symlink() {
        let target = fs::read_link(path)?;
        let target = target
            .to_str()
            .ok_or("Symbolic link target is not valid UTF-8")?;
        zip.add_symlink(name, target, options)?;
    } else if file_type.is_file() {
        add_file(zip, &name, path)?;
    } else {
        return Err("Unsupported file type".into());
    }
    Ok(())
}

fn add_file(
    zip: &mut ZipWriter<impl Write + Seek>,
    name: &str,
    path: &Path,
) -> Result<(), Box<dyn Error>> {
    let mut file = File::open(path)?;
    let options =
        SimpleFileOptions::default().large_file(file.metadata()?.len() >= u32::MAX.into());
    zip.start_file(name, options)?;
    io::copy(&mut file, zip)?;
    Ok(())
}

fn publish(output: NamedTempFile, destination: &Path, replace: bool) -> Result<(), Box<dyn Error>> {
    output.as_file().sync_all()?;
    if replace {
        output.persist(destination)?;
    } else {
        output.persist_noclobber(destination)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Env, FileDialogKind};
    use std::io::Read;

    #[test]
    fn management_offers_both_backup_formats_and_confirms_restore() {
        let directory = tempfile::tempdir().unwrap();
        let database = directory.path().join("live.sqlite");
        fs::write(&database, crate::catalog::SHIPPED_DATABASE).unwrap();
        let (catalog, mut settings) = crate::catalog::open(&database).unwrap();
        settings
            .set_music_directory(directory.path().to_owned())
            .unwrap();
        let mut runtime = rune::App::new(crate::ui::spec())
            .init(move || App::new(Ok((catalog, settings))))
            .headless_runtime((640.0, 480.0), Env::default());
        runtime.frame(0.0);
        let click = |runtime: &mut rune::Runtime<App>, button| {
            let (x, y) = runtime.find(button).unwrap();
            runtime.pointer_move(x, y);
            runtime.pointer_down(x, y);
            runtime.pointer_up(x, y);
            runtime.frame(0.3);
        };
        click(&mut runtime, "settings");
        click(&mut runtime, "t-management");
        for (choice, extension) in [("backup-database", "sqlite"), ("backup-with-files", "zip")] {
            runtime.update(move |_,tx|tx.scroll_into_view(choice));
            runtime.frame(0.3);
            click(&mut runtime, choice);
            let (kind, options) = runtime.file_dialog().unwrap();
            assert_eq!(kind, FileDialogKind::Save);
            assert_eq!(options.filters[0].1, [extension]);
            runtime.resolve_file_dialog(None).unwrap();
            runtime.frame(0.3);
        }

        let snapshot = directory.path().join("backup.sqlite");
        create(&database, None, &snapshot, Language::English).unwrap();
        crate::catalog::connect(&database)
            .unwrap()
            .execute(
                "INSERT INTO settings (key, value) VALUES ('restore_test', 'current')",
                [],
            )
            .unwrap();
        runtime.update(|_,tx|tx.scroll_into_view("restore-database"));
        runtime.frame(0.3);
        click(&mut runtime, "restore-database");
        let (kind, options) = runtime.file_dialog().unwrap();
        assert_eq!(kind, FileDialogKind::Open);
        assert_eq!(options.filters[0].1, ["sqlite", "zip"]);
        runtime.resolve_file_dialog(Some(snapshot.clone())).unwrap();
        runtime.frame(0.3);
        let has_current_value = || {
            crate::catalog::connect(&database)
                .unwrap()
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM settings WHERE key = 'restore_test')",
                    [],
                    |row| row.get::<_, bool>(0),
                )
                .unwrap()
        };
        assert!(has_current_value());
        click(&mut runtime, "cancel-restore-database");
        assert!(has_current_value());
        click(&mut runtime, "restore-database");
        runtime.resolve_file_dialog(Some(snapshot)).unwrap();
        runtime.frame(0.3);
        click(&mut runtime, "confirm-restore-database");
        assert!(!has_current_value());
    }

    #[test]
    fn restore_validates_the_snapshot_and_only_reads_the_database_from_a_full_backup() {
        let directory = tempfile::tempdir().unwrap();
        let database = directory.path().join("live.sqlite");
        let source = directory.path().join("original.sqlite");
        let library = directory.path().join("library");
        let full_backup = directory.path().join("backup.zip");
        let invalid = directory.path().join("invalid.sqlite");
        for path in [&database, &source] {
            fs::write(path, crate::catalog::SHIPPED_DATABASE).unwrap();
        }
        fs::create_dir(&library).unwrap();
        let track = library.join("track.flac");
        fs::write(&track, b"archived audio").unwrap();
        let (_, mut settings) = crate::catalog::open(&database).unwrap();
        settings
            .db
            .pragma_update(None, "journal_mode", "WAL")
            .unwrap();
        settings.set_music_directory(library.clone()).unwrap();

        let (_, mut saved) = crate::catalog::open(&source).unwrap();
        let saved_library = library.join("saved");
        saved.set_music_directory(saved_library.clone()).unwrap();
        create(&source, Some(&library), &full_backup, Language::English).unwrap();
        fs::write(&track, b"current audio").unwrap();

        Connection::open(&invalid)
            .unwrap()
            .execute_batch("CREATE TABLE unrelated (value TEXT);")
            .unwrap();
        assert!(restore(&mut settings, &invalid).is_err());
        assert_eq!(settings.music_directory(), Some(library.as_path()));

        restore(&mut settings, &full_backup).unwrap();
        assert_eq!(settings.database_path(), database);
        assert_eq!(settings.music_directory(), Some(saved_library.as_path()));
        assert_eq!(fs::read(track).unwrap(), b"current audio");
        let (_, reopened) = crate::catalog::open(&database).unwrap();
        assert_eq!(reopened.music_directory(), Some(saved_library.as_path()));
    }

    #[test]
    fn database_backup_includes_committed_wal_changes() {
        let directory = tempfile::tempdir().unwrap();
        let database = directory.path().join("live.sqlite");
        let destination = directory.path().join("backup.sqlite");
        let source = Connection::open(&database).unwrap();
        source
            .execute_batch(
                "PRAGMA journal_mode = WAL;
                 PRAGMA wal_autocheckpoint = 0;
                 CREATE TABLE settings (value TEXT);
                 INSERT INTO settings VALUES ('my library');",
            )
            .unwrap();

        assert!(create(&database, None, &database, Language::English).is_err());
        assert!(create(
            &database,
            None,
            &database.with_extension("sqlite-wal"),
            Language::English
        )
        .is_err());
        create(&database, None, &destination, Language::English).unwrap();
        let saved =
            Connection::open_with_flags(destination, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        let value: String = saved
            .query_row("SELECT value FROM settings", [], |row| row.get(0))
            .unwrap();
        assert_eq!(value, "my library");
    }

    #[test]
    fn full_backup_includes_external_cortinas_once() {
        let temp=tempfile::tempdir().unwrap();
        let base=temp.path().canonicalize().unwrap();
        let db=base.join("test.sqlite");
        let music=base.join("music");
        let root=base.join("Breaks");
        fs::create_dir(&music).unwrap();
        fs::create_dir(&root).unwrap();
        fs::write(root.join("a.mp3"),b"audio").unwrap();
        let path=base.join("backup.zip");
        let conn=Connection::open(&db).unwrap();
        conn.execute_batch("CREATE TABLE settings(key TEXT PRIMARY KEY,value TEXT)").unwrap();
        conn.execute("INSERT INTO settings VALUES ('cortina_directory',?1)",[root.to_str()]).unwrap();
        create(&db,Some(&music),&path,Language::English).unwrap();
        let mut archive=ZipArchive::new(File::open(&path).unwrap()).unwrap();
        assert!(archive.by_name("cortinas/a.mp3").is_ok());
        drop(archive);
        let nested=music.join("Breaks");
        fs::rename(&root,&nested).unwrap();
        conn.execute("UPDATE settings SET value=?1",[nested.to_str()]).unwrap();
        create(&db,Some(&music),&path,Language::English).unwrap();
        let mut archive=ZipArchive::new(File::open(&path).unwrap()).unwrap();
        assert!(archive.by_name("library/Breaks/a.mp3").is_ok());
        assert!(archive.by_name("cortinas/a.mp3").is_err());
    }

    #[test]
    fn full_backup_includes_library_contents_without_archiving_itself() {
        let directory = tempfile::tempdir().unwrap();
        let library = directory.path();
        let database = library.join("live.sqlite");
        Connection::open(&database)
            .unwrap()
            .execute_batch("CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT);")
            .unwrap();
        fs::create_dir_all(library.join("Albums/Empty")).unwrap();
        fs::write(library.join("Albums/01 – Tango.flac"), b"audio").unwrap();
        fs::write(library.join(".notes"), b"notes").unwrap();
        fs::write(library.join("live.lyrics.sqlite"), b"private").unwrap();
        fs::write(library.join("live.lyrics.sqlite-wal"), b"private").unwrap();
        let destination = library.join("backup.zip");
        fs::write(&destination, b"previous backup").unwrap();

        assert!(create(
            &database,
            Some(&library.join("missing directory")),
            &destination,
            Language::English,
        )
        .is_err());
        assert_eq!(fs::read(&destination).unwrap(), b"previous backup");

        create(&database, Some(library), &destination, Language::English).unwrap();

        let mut archive = ZipArchive::new(File::open(destination).unwrap()).unwrap();
        assert_eq!(archive.len(), 6);
        assert!(archive.by_name("library/live.lyrics.sqlite").is_err());
        assert!(archive.by_name("library/live.lyrics.sqlite-wal").is_err());
        assert!(archive.by_name("tandas-libre.sqlite").is_ok());
        assert!(archive.by_name("library/Albums/Empty/").unwrap().is_dir());
        assert!(archive.by_name("library/.notes").is_ok());
        let mut audio = String::new();
        archive
            .by_name("library/Albums/01 – Tango.flac")
            .unwrap()
            .read_to_string(&mut audio)
            .unwrap();
        assert_eq!(audio, "audio");
    }
}
