use crate::audio;
use rune::{Tx, Waker};
use rusqlite::{params, Connection};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    ops::Range,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc,
    },
    thread,
    time::{Duration, UNIX_EPOCH},
};

#[derive(Clone, Debug)]
struct FileTiming {
    duration: Option<Duration>,
    trimmed: Option<Range<Duration>>,
    trim_checked: bool,
}

// Keep machine-specific paths out of the portable music catalog.
fn open_cache() -> Option<Connection> {
    let project = directories::ProjectDirs::from("", "", "TangoDB")?;
    std::fs::create_dir_all(project.data_local_dir()).ok()?;
    let db = Connection::open(project.data_local_dir().join("audio-durations.sqlite")).ok()?;
    db.busy_timeout(Duration::from_millis(50)).ok()?;
    init_cache(&db).ok()?;
    Some(db)
}

fn init_cache(db: &Connection) -> rusqlite::Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS timings_v1 (
        path BLOB PRIMARY KEY, bytes INTEGER, modified_ns INTEGER,
        duration_ns INTEGER, trim_checked INTEGER, start_ns INTEGER, end_ns INTEGER
    )",
    )
}

fn stamp(path: &Path) -> Option<(u64, i64)> {
    let file = path.metadata().ok()?;
    let modified = file.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
    Some((file.len(), modified.as_nanos().try_into().ok()?))
}

fn lookup(db: &Connection, path: &Path) -> Option<FileTiming> {
    let (bytes, modified) = stamp(path)?;
    db.prepare_cached(
        "SELECT duration_ns, trim_checked, start_ns, end_ns
        FROM timings_v1 WHERE path=? AND bytes=? AND modified_ns=?",
    )
    .ok()?
    .query_row(
        params![path.as_os_str().as_encoded_bytes(), bytes, modified],
        |row| {
            let start: Option<u64> = row.get(2)?;
            let end: Option<u64> = row.get(3)?;
            Ok(FileTiming {
                duration: Some(Duration::from_nanos(row.get(0)?)),
                trim_checked: row.get(1)?,
                trimmed: start
                    .zip(end)
                    .map(|(a, b)| Duration::from_nanos(a)..Duration::from_nanos(b)),
            })
        },
    )
    .ok()
}

fn store(db: &Connection, path: &Path, before: (u64, i64), timing: &FileTiming) {
    let Some(duration) = timing.duration else {
        return;
    };
    if stamp(path) != Some(before) {
        return;
    }
    let range = timing.trimmed.as_ref();
    let _ = db.execute(
        "INSERT OR REPLACE INTO timings_v1 VALUES (?,?,?,?,?,?,?)",
        params![
            path.as_os_str().as_encoded_bytes(),
            before.0,
            before.1,
            duration.as_nanos() as u64,
            timing.trim_checked,
            range.map(|r| r.start.as_nanos() as u64),
            range.map(|r| r.end.as_nanos() as u64)
        ],
    );
}

type TimingBatch = Vec<(PathBuf, Option<FileTiming>)>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_survive_reopening_and_expire_when_audio_changes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("audio.wav");
        let cache = dir.path().join("durations.sqlite");
        std::fs::write(&path, [1]).unwrap();
        let before = stamp(&path).unwrap();
        let db = Connection::open(&cache).unwrap();
        init_cache(&db).unwrap();
        let mut timing = FileTiming {
            duration: Some(Duration::from_secs(180)),
            trimmed: Some(Duration::from_millis(350)..Duration::from_secs(179)),
            trim_checked: true,
        };
        store(&db, &path, before, &timing);
        drop(db);
        let db = Connection::open(&cache).unwrap();
        let hit = lookup(&db, &path).unwrap();
        assert_eq!(hit.duration, timing.duration);
        assert_eq!(hit.trimmed, timing.trimmed);
        assert!(hit.trim_checked);
        timing.trimmed = None;
        store(&db, &path, before, &timing);
        assert!(lookup(&db, &path).unwrap().trim_checked);
        std::fs::write(&path, [1, 2]).unwrap();
        store(&db, &path, before, &timing);
        assert!(lookup(&db, &path).is_none());
    }
}

struct Job {
    result: mpsc::Receiver<TimingBatch>,
    cancelled: Arc<AtomicBool>,
    requests: HashSet<(PathBuf, bool)>,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

#[derive(Default)]
pub(super) struct Durations {
    files: HashMap<PathBuf, Option<Duration>>,
    trimmed: HashMap<PathBuf, Option<Range<Duration>>>,
    pending: RefCell<HashSet<(PathBuf, bool)>>,
    cache_misses: HashSet<PathBuf>,
    running: Option<Job>,
}

impl Durations {
    pub fn awaiting_duration(&self, path: &Path) -> bool {
        !self.files.contains_key(path)
    }

    pub fn awaiting_trim(&self, path: &Path) -> bool {
        !self.trimmed.contains_key(path)
    }

    pub fn get(
        &self,
        path: &Path,
        trim: bool,
        start_ms: u32,
        end_ms: Option<u32>,
        waker: Option<&Waker>,
    ) -> Option<Duration> {
        let duration = self.files.get(path).copied();
        if duration.is_none() {
            self.request(path, false, waker);
        }
        if trim && self.awaiting_trim(path) {
            self.request(path, true, waker);
        }
        let range = if trim {
            self.trimmed.get(path).cloned().flatten()
        } else {
            None
        };
        audio::playback_duration(duration?, range, start_ms, end_ms)
    }

    fn request(&self, path: &Path, trim: bool, waker: Option<&Waker>) {
        let request = (path.to_owned(), trim);
        if !self
            .running
            .as_ref()
            .is_some_and(|job| job.requests.contains(&request))
        {
            let mut pending = self.pending.borrow_mut();
            let was_empty = pending.is_empty();
            if pending.insert(request) && was_empty {
                if let Some(wake) = waker {
                    wake();
                }
            }
        }
    }

    pub fn poll(&mut self, tx: &mut Tx, waker: Option<&Waker>) -> bool {
        let mut changed = false;
        if let Some(running) = &self.running {
            match running.result.try_recv() {
                Ok(batch) => {
                    for (path, timing) in batch {
                        let Some(timing) = timing else {
                            self.cache_misses.insert(path.clone());
                            self.pending.get_mut().insert((path, false));
                            continue;
                        };
                        self.cache_misses.remove(&path);
                        if timing.trim_checked {
                            self.trimmed.insert(path.clone(), timing.trimmed);
                        }
                        self.files
                            .entry(path)
                            .and_modify(|duration| *duration = timing.duration.or(*duration))
                            .or_insert(timing.duration);
                    }
                    changed = true;
                }
                Err(mpsc::TryRecvError::Disconnected) => {}
                Err(mpsc::TryRecvError::Empty) => {
                    if waker.is_none() {
                        tx.wake_after(Duration::from_millis(100));
                    }
                    return false;
                }
            }
            self.running = None;
        }
        let pending = self.pending.get_mut();
        pending.retain(|(path, trim)| {
            !self.files.contains_key(path) || (*trim && !self.trimmed.contains_key(path))
        });
        if pending.is_empty() {
            return changed;
        }
        // Return all cached results before opening any new audio files.
        let mut batch: Vec<_> = pending
            .iter()
            .filter(|(path, trim)| !*trim && !self.cache_misses.contains(path))
            .cloned()
            .collect();
        let lookup_only = !batch.is_empty();
        if !lookup_only {
            batch.extend(pending.iter().filter(|(_, trim)| !*trim).take(12).cloned());
            if batch.is_empty() {
                batch.extend(pending.iter().take(1).cloned());
            }
        }
        let requests: HashSet<_> = batch.iter().cloned().collect();
        let (sender, receiver) = mpsc::channel();
        let wake = waker.cloned();
        let cancelled = Arc::new(AtomicBool::new(false));
        let worker_cancelled = Arc::clone(&cancelled);
        let worker = thread::Builder::new()
            .name("audio-durations".into())
            .spawn(move || {
                let db = open_cache();
                let mut writes = Vec::new();
                let timings = batch
                    .into_iter()
                    .take_while(|_| !worker_cancelled.load(Ordering::Relaxed))
                    .map(|(path, trim)| {
                        if lookup_only {
                            let hit = db.as_ref().and_then(|db| lookup(db, &path));
                            return (path, hit);
                        }
                        let before = stamp(&path);
                        let duration = audio::track_duration(&path);
                        let analysis = (trim
                            || (duration.is_none() && audio::local_file_available(&path)))
                        .then(|| audio::analyze_track(&path, trim, None, &worker_cancelled))
                        .flatten();
                        let timing = FileTiming {
                            duration: duration
                                .or_else(|| analysis.as_ref().map(|analysis| analysis.duration)),
                            trim_checked: trim,
                            trimmed: analysis
                                .as_ref()
                                .and_then(|analysis| analysis.range.clone()),
                        };
                        if let Some(before) = before.filter(|_| !trim || analysis.is_some()) {
                            writes.push((path.clone(), before, timing.clone()));
                        }
                        (path, Some(timing))
                    })
                    .collect();
                if !writes.is_empty() {
                    if let Some(tx) = db.as_ref().and_then(|db| db.unchecked_transaction().ok()) {
                        for (path, before, timing) in writes {
                            store(&tx, &path, before, &timing);
                        }
                        let _ = tx.commit();
                    }
                }
                if !worker_cancelled.load(Ordering::Relaxed) && sender.send(timings).is_ok() {
                    if let Some(wake) = wake {
                        wake();
                    }
                }
            });
        if worker.is_ok() {
            pending.retain(|request| !requests.contains(request));
            self.running = Some(Job {
                result: receiver,
                cancelled,
                requests,
            });
            if waker.is_none() {
                tx.wake_after(Duration::from_millis(100));
            }
        } else {
            tx.wake_after(Duration::from_secs(1));
        }
        changed
    }
}
