use crate::{
    diagnostics,
    i18n::Language,
    ui::{action, copy, App},
};
use chrono::{DateTime, Utc};
use rune::{col, row, text, El, FileDialogOptions, Tx};
use rune_kit::{ButtonVariant, Kit, Spinner};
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
use zip::{write::SimpleFileOptions, ZipWriter};

#[derive(Default)]
pub(super) struct Backup {
    choices_open: bool,
    status: Option<Status>,
}

enum Status {
    ChoosingDestination,
    Running(Receiver<Result<PathBuf, String>>),
    Finished(Result<PathBuf, String>),
}

#[derive(Clone, Copy)]
enum Scope {
    Database,
    DatabaseAndFiles,
}

impl Backup {
    pub(super) fn close_choices(&mut self) {
        self.choices_open = false;
    }

    pub(super) fn busy(&self) -> bool {
        matches!(
            self.status,
            Some(Status::ChoosingDestination | Status::Running(_))
        )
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

    pub(super) fn view(&self, lang: Language, kit: &Kit, has_library: bool) -> El {
        let title = lang.tr("Backup", "Sauvegarde", "Copia de seguridad");
        let mut section = col()
            .gap(8.0)
            .child(text(title).font(kit.ty.body_medium).color(kit.c.text_base));
        if self.choices_open {
            section = section
                .child(copy(
                    if has_library {
                        lang.tr(
                            "The full backup includes the entire music library folder.",
                            "La sauvegarde complète inclut tout le dossier de la bibliothèque musicale.",
                            "La copia completa incluye toda la carpeta de la biblioteca musical.",
                        )
                    } else {
                        lang.tr(
                            "Choose a music library folder above to include its files.",
                            "Choisissez un dossier de bibliothèque ci-dessus pour inclure ses fichiers.",
                            "Elige arriba una carpeta de biblioteca para incluir sus archivos.",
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
                                "Database only",
                                "Base de données seule",
                                "Solo base de datos",
                            ))
                            .on_press_tx(|app, tx| choose_destination(app, tx, Scope::Database))
                            .build(kit)
                            .key("backup-database"),
                        )
                        .child(
                            action(lang.tr(
                                "Database and files",
                                "Base de données et fichiers",
                                "Base de datos y archivos",
                            ))
                            .disabled(!has_library)
                            .on_press_tx(|app, tx| {
                                choose_destination(app, tx, Scope::DatabaseAndFiles)
                            })
                            .build(kit)
                            .key("backup-with-files"),
                        )
                        .child(
                            action(lang.cancel())
                                .variant(ButtonVariant::Outline)
                                .on_press(|app: &mut App| app.audio.backup.close_choices())
                                .build(kit),
                        ),
                );
        } else {
            section = section.child(
                row().child(
                    action(lang.tr(
                        "Create a backup",
                        "Créer une sauvegarde",
                        "Crear una copia de seguridad",
                    ))
                    .disabled(self.busy())
                    .on_press(|app: &mut App| app.audio.backup.choices_open = true)
                    .build(kit)
                    .key("create-backup"),
                ),
            );
        }
        match &self.status {
            Some(Status::Running(_)) => {
                section = section.child(
                    row()
                        .gap(8.0)
                        .center_y()
                        .child(Spinner::new().build(kit))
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
            Some(Status::Finished(result)) if !self.choices_open => {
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
            _ => {}
        }
        section.into()
    }
}

fn choose_destination(app: &mut App, tx: &mut Tx, scope: Scope) {
    let Ok((_, settings)) = &app.catalog else {
        return;
    };
    if app.audio.backup.busy() {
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
    app.audio.backup.close_choices();
    app.audio.backup.status = Some(Status::ChoosingDestination);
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
        source.backup(MAIN_DB, output.path(), None)?;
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
    source.backup(MAIN_DB, snapshot.path(), None)?;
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
    add_file(&mut zip, "tandas-libre.sqlite", snapshot)?;
    for entry in WalkDir::new(library) {
        let entry = entry?;
        let path = entry.path();
        if excluded.iter().any(|file| {
            file == path
                || (same_path(file, path) && same_file::is_same_file(file, path).unwrap_or(false))
        }) {
            continue;
        }
        add_library_entry(&mut zip, library, &entry)
            .map_err(|error| format!("{}: {error}", path.display()))?;
    }
    zip.finish()?.flush()?;
    Ok(())
}

fn add_library_entry(
    zip: &mut ZipWriter<impl Write + Seek>,
    library: &Path,
    entry: &walkdir::DirEntry,
) -> Result<(), Box<dyn Error>> {
    let path = entry.path();
    let name = Path::new("library").join(path.strip_prefix(library)?);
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
    use zip::ZipArchive;

    #[test]
    fn management_offers_both_backup_formats() {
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
            click(&mut runtime, "create-backup");
            click(&mut runtime, choice);
            let (kind, options) = runtime.file_dialog().unwrap();
            assert_eq!(kind, FileDialogKind::Save);
            assert_eq!(options.filters[0].1, [extension]);
            runtime.resolve_file_dialog(None).unwrap();
            runtime.frame(0.3);
        }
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
    fn full_backup_includes_library_contents_without_archiving_itself() {
        let directory = tempfile::tempdir().unwrap();
        let library = directory.path();
        let database = library.join("live.sqlite");
        Connection::open(&database)
            .unwrap()
            .execute_batch("CREATE TABLE settings (value TEXT);")
            .unwrap();
        fs::create_dir_all(library.join("Albums/Empty")).unwrap();
        fs::write(library.join("Albums/01 – Tango.flac"), b"audio").unwrap();
        fs::write(library.join(".notes"), b"notes").unwrap();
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
