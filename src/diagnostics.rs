use chrono::{DateTime, Utc};
use std::{
    error::Error,
    fmt::Display,
    fs::{self, File},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::Once,
    time::SystemTime,
};

pub(crate) const FILE_NAME: &str = "tangodb.log";
const ARCHIVE_NAME: &str = "tangodb.log.1";
const LOCK_NAME: &str = "journal.lock";
const MAX_FILE_SIZE: u64 = 1024 * 1024;

fn directory() -> io::Result<PathBuf> {
    let project = directories::ProjectDirs::from("", "", "TangoDB").ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            "Could not find the user data directory",
        )
    })?;
    Ok(project.data_local_dir().join("diagnostics"))
}

pub(crate) fn info(component: &str, message: impl Display) {
    record("INFO", component, message);
}

pub(crate) fn error(component: &str, message: impl Display) {
    record("ERROR", component, message);
}

pub(crate) fn failure(component: &str, event: &str, cause: &(dyn Error + 'static)) {
    if let Some(sqlite) = cause.downcast_ref::<rusqlite::Error>() {
        match sqlite.sqlite_error() {
            Some(code) => error(
                component,
                format_args!("{event} (SQLite code {})", code.extended_code),
            ),
            None => error(component, format_args!("{event} (SQLite error)")),
        }
    } else if let Some(io) = cause.downcast_ref::<io::Error>() {
        error(component, format_args!("{event} (I/O: {:?})", io.kind()));
    } else {
        error(component, event);
    }
}

// Callers supply event names, counts, and error codes only. Error messages from
// external libraries may contain paths, track titles, or device names.
fn record(level: &str, component: &str, message: impl Display) {
    static REPORT_FAILURE: Once = Once::new();
    let now = DateTime::<Utc>::from(SystemTime::now());
    let entry = format!(
        "{} {level} [{component}] {message}\n",
        now.to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
    );
    if let Err(error) = directory().and_then(|directory| append(&directory, entry.as_bytes())) {
        REPORT_FAILURE.call_once(|| {
            let _ = writeln!(
                io::stderr(),
                "Could not write the diagnostic journal: {error}"
            );
        });
    }
}

fn lock(directory: &Path) -> io::Result<File> {
    fs::create_dir_all(directory)?;
    // Use a separate file so rotation does not change which file is locked.
    let lock = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(directory.join(LOCK_NAME))?;
    lock.lock()?;
    Ok(lock)
}

fn append(directory: &Path, entry: &[u8]) -> io::Result<()> {
    let entry_size = entry.len() as u64;
    if entry_size > MAX_FILE_SIZE {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let _lock = lock(directory)?;
    let current = directory.join(FILE_NAME);
    match fs::metadata(&current) {
        Ok(file) if file.len() > MAX_FILE_SIZE - entry_size => {
            fs::rename(&current, directory.join(ARCHIVE_NAME))?;
        }
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    File::options()
        .create(true)
        .append(true)
        .open(current)?
        .write_all(entry)
}

pub(crate) fn export(destination: &Path) -> io::Result<()> {
    export_from(&directory()?, destination)
}

fn export_from(directory: &Path, destination: &Path) -> io::Result<()> {
    let _lock = lock(directory)?;
    let parent = destination
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    if parent.canonicalize()? == directory.canonicalize()?
        && destination.file_name().is_some_and(|name| {
            [FILE_NAME, ARCHIVE_NAME, LOCK_NAME]
                .iter()
                .any(|reserved| name.eq_ignore_ascii_case(reserved))
        })
    {
        return Err(io::ErrorKind::InvalidInput.into());
    }

    let mut output = tempfile::NamedTempFile::new_in(parent)?;
    let mut bytes = 0;
    for name in [ARCHIVE_NAME, FILE_NAME] {
        match File::open(directory.join(name)) {
            Ok(mut file) => bytes += io::copy(&mut file, &mut output)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    if bytes == 0 {
        return Err(io::ErrorKind::NotFound.into());
    }
    output.persist(destination)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotates_at_the_limit_and_exports_the_archive_before_the_current_log() {
        let temp = tempfile::tempdir().unwrap();
        let directory = temp.path().join("diagnostics");
        let first = vec![b'a'; MAX_FILE_SIZE as usize];
        let second = vec![b'b'; MAX_FILE_SIZE as usize];
        append(&directory, &first).unwrap();
        assert!(!directory.join(ARCHIVE_NAME).exists());
        append(&directory, &second).unwrap();
        append(&directory, b"latest\n").unwrap();

        let destination = temp.path().join(FILE_NAME);
        export_from(&directory, &destination).unwrap();
        let contents = fs::read(destination).unwrap();
        assert_eq!(contents, [second.as_slice(), b"latest\n"].concat());
    }

    #[test]
    fn export_does_not_overwrite_the_live_journal_or_create_an_empty_export() {
        let temp = tempfile::tempdir().unwrap();
        let directory = temp.path().join("diagnostics");
        let destination = temp.path().join(FILE_NAME);
        assert_eq!(
            export_from(&directory, &destination).unwrap_err().kind(),
            io::ErrorKind::NotFound
        );
        assert!(!destination.exists());

        append(&directory, b"entry\n").unwrap();
        for name in [FILE_NAME, ARCHIVE_NAME, LOCK_NAME] {
            let error = export_from(&directory, &directory.join(name)).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
        }
        assert_eq!(fs::read(directory.join(FILE_NAME)).unwrap(), b"entry\n");
    }
}
