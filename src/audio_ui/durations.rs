use crate::audio;
use rune::{Tx, Waker};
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
    time::Duration,
};

struct FileTiming {
    duration: Option<Duration>,
    trimmed: Option<Range<Duration>>,
}

type TimingBatch = Vec<(PathBuf, bool, FileTiming)>;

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
    running: Option<Job>,
}

impl Durations {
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
        let range = if trim { self.trimmed.get(path).cloned().flatten() } else { None };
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
                    for (path, trim, timing) in batch {
                        if trim {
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
        // Keep batches short so library rows can load while queued tracks are decoded.
        let batch: Vec<_> = pending
            .iter()
            .filter(|(_, trim)| !*trim)
            .take(48)
            .chain(pending.iter().filter(|(_, trim)| *trim).take(1))
            .cloned()
            .collect();
        let requests: HashSet<_> = batch.iter().cloned().collect();
        let (sender, receiver) = mpsc::channel();
        let wake = waker.cloned();
        let cancelled = Arc::new(AtomicBool::new(false));
        let worker_cancelled = Arc::clone(&cancelled);
        let worker = thread::Builder::new()
            .name("audio-durations".into())
            .spawn(move || {
                let timings = batch
                    .into_iter()
                    .take_while(|_| !worker_cancelled.load(Ordering::Relaxed))
                    .map(|(path, trim)| {
                        let duration = audio::track_duration(&path);
                        let analysis = (trim
                            || (duration.is_none() && audio::local_file_available(&path)))
                        .then(|| audio::analyze_track(&path, trim, None, &worker_cancelled))
                        .flatten();
                        let timing = FileTiming {
                            duration: duration
                                .or_else(|| analysis.as_ref().map(|analysis| analysis.duration)),
                            trimmed: analysis.and_then(|analysis| analysis.range),
                        };
                        (path, trim, timing)
                    })
                    .collect();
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
