use chrono::{DateTime, Utc};
use std::{
    cell::RefCell,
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

#[derive(Clone, Copy)]
pub(crate) struct ScanFile {
    pub index: usize,
    pub format: &'static str,
    pub bytes: i64,
}

struct ScanContext {
    stage: &'static str,
    file: ScanFile,
    name: String,
}

thread_local! {
    static SCAN: RefCell<Option<ScanContext>> = const { RefCell::new(None) };
}

impl ScanFile {
    // The panic hook runs before unwinding, while the current stage is still set.
    pub fn try_stage<T>(
        self,
        path: &Path,
        stage: &'static str,
        run: impl FnOnce() -> T + std::panic::UnwindSafe,
    ) -> std::thread::Result<T> {
        struct Restore(Option<ScanContext>);
        impl Drop for Restore {
            fn drop(&mut self) {
                SCAN.replace(self.0.take());
            }
        }
        let _restore = Restore(
            SCAN.replace(Some(ScanContext {
                stage,
                file: self,
                name: path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned(),
            })),
        );
        std::panic::catch_unwind(run)
    }
}

// Panic payloads can include arbitrary metadata or the full path of a file.
fn panic_kind(message: &str) -> &'static str {
    match message {
        m if m.starts_with("index out of bounds") => "index out of bounds",
        m if m.starts_with("range ") || m.starts_with("slice index") => "invalid slice",
        m if m.starts_with("byte index") => "invalid string index",
        m if m.starts_with("called `Option::unwrap()") => "unwrap None",
        m if m.starts_with("called `Result::unwrap()") => "unwrap Err",
        m if m.starts_with("assertion") => "assertion",
        m if m.starts_with("attempt to") => "arithmetic",
        _ => "other",
    }
}

pub(crate) fn install_panic_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic| {
        let thread = std::thread::current();
        let kind = panic_kind(panic.payload_as_str().unwrap_or_default());
        let location = panic.location().map_or_else(
            || "unknown".into(),
            |loc| {
                let file = loc.file().rsplit(['/', '\\']).next().unwrap_or("unknown");
                format!("{file}:{}:{}", loc.line(), loc.column())
            },
        );
        let context = scan_context();
        error(
            "panic",
            format_args!(
                "thread={:?} name={:?} kind={kind} at={location}{context}",
                thread.id(),
                thread.name().unwrap_or("unnamed")
            ),
        );
        previous(panic);
    }));
}

fn scan_context() -> String {
    SCAN.try_with(|scan| {
        let context = scan.try_borrow().ok()?;
        let ScanContext { stage, file, name } = context.as_ref()?;
        Some(format!(
            " stage={stage} audio_index={} format={} bytes={} file={name:?}",
            file.index, file.format, file.bytes
        ))
    })
    .ok()
    .flatten()
    .unwrap_or_default()
}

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

// Scan panics may include the escaped file name. Keep full paths and raw
// external error messages out of the journal.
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
    fn scan_context_is_cleared_on_unwind_and_payload_is_redacted() {
        let file = ScanFile {
            index: 42,
            format: "mp3",
            bytes: 123,
        };
        let path = Path::new("private/music/01 - Corazón\n.mp3");
        let result = file.try_stage(path, "tags", || {
            std::panic::panic_any(scan_context());
        });
        let message = result.unwrap_err().downcast::<String>().unwrap();
        assert_eq!(
            *message,
            r#" stage=tags audio_index=42 format=mp3 bytes=123 file="01 - Corazón\n.mp3""#
        );
        assert!(scan_context().is_empty());
        assert_eq!(
            panic_kind("byte index 1 inside /private/song"),
            "invalid string index"
        );
        assert_eq!(panic_kind("/private/song"), "other");
    }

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
