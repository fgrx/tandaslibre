use super::{analyze_track, TrackAnalysis};
use rune::{Tx, Waker};
use std::{
    ops::Range,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, TryRecvError},
        Arc,
    },
    thread,
    time::Duration,
};

#[derive(Clone, Copy, Default)]
pub(crate) struct WaveformWindow {
    pub min: f32,
    pub max: f32,
    squares: f64,
    samples: usize,
}

impl WaveformWindow {
    pub fn push(&mut self, sample: f32) {
        if !sample.is_finite() {
            return;
        }
        let sample = sample.clamp(-1.0, 1.0);
        self.min = self.min.min(sample);
        self.max = self.max.max(sample);
        self.squares += f64::from(sample).powi(2);
        self.samples += 1;
    }

    pub fn merge(self, other: Self) -> Self {
        Self {
            min: self.min.min(other.min),
            max: self.max.max(other.max),
            squares: self.squares + other.squares,
            samples: self.samples + other.samples,
        }
    }

    pub fn peak(self) -> f32 {
        (-self.min).max(self.max)
    }

    pub fn rms(self) -> f32 {
        (self.squares / self.samples.max(1) as f64).sqrt() as f32
    }
}

pub(crate) struct Waveform {
    pub path: PathBuf,
    source_range: Option<Range<Duration>>,
    analysis: Option<WaveformJob>,
    pub result: Option<TrackAnalysis>,
}

struct WaveformJob {
    cancelled: Arc<AtomicBool>,
    result: Receiver<Option<TrackAnalysis>>,
    wakes_on_completion: bool,
}

impl Waveform {
    pub fn start(
        path: &Path,
        trim_silence: bool,
        range: Option<Range<Duration>>,
        waker: Option<Waker>,
    ) -> Self {
        let cancelled = Arc::new(AtomicBool::new(false));
        let worker_cancelled = Arc::clone(&cancelled);
        let worker_path = path.to_owned();
        let worker_range = range.clone();
        let wakes_on_completion = waker.is_some();
        let (sender, receiver) = mpsc::channel();
        let worker = thread::Builder::new()
            .name("track-waveform".into())
            .spawn(move || {
                let result =
                    analyze_track(&worker_path, trim_silence, worker_range, &worker_cancelled);
                if !worker_cancelled.load(Ordering::Relaxed) && sender.send(result).is_ok() {
                    if let Some(wake) = waker {
                        wake();
                    }
                }
            });
        Self {
            path: path.to_owned(),
            source_range: range,
            analysis: worker.ok().map(|_| WaveformJob {
                cancelled,
                result: receiver,
                wakes_on_completion,
            }),
            result: None,
        }
    }

    pub fn matches(&self, path: &Path, range: Option<&Range<Duration>>) -> bool {
        self.path == path && self.source_range.as_ref() == range
    }

    pub fn loading(&self) -> bool {
        self.analysis.is_some()
    }

    pub fn poll(&mut self, tx: &mut Tx) -> bool {
        let Some(job) = &self.analysis else {
            return false;
        };
        self.result = match job.result.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Disconnected) => None,
            Err(TryRecvError::Empty) => {
                if !job.wakes_on_completion {
                    tx.wake_after(Duration::from_millis(100));
                }
                return false;
            }
        };
        self.analysis = None;
        true
    }
}

impl Drop for Waveform {
    fn drop(&mut self) {
        if let Some(job) = &self.analysis {
            job.cancelled.store(true, Ordering::Relaxed);
        }
    }
}
