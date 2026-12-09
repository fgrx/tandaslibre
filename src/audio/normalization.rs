use super::{decoder_at, PlaybackSource};
use crate::{catalog::TrackPlayback, diagnostics};
use ebur128::{Channel, EbuR128, Mode};
use rodio::Source;
use std::{
    collections::{HashMap, VecDeque},
    fs,
    ops::Range,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex, OnceLock, Weak},
    thread,
    time::{Duration, SystemTime},
};

const TARGET_LUFS: f64 = -18.0;
const MAX_BOOST_DB: f64 = 18.0;
const PEAK_CEILING_DB: f64 = -1.0;
const CACHE_SIZE: usize = 512;

#[derive(Clone, Copy)]
pub(crate) enum VolumeNormalization {
    Off,
    Track,
    Excerpt(Duration),
}

impl VolumeNormalization {
    pub(crate) fn for_playback(enabled: bool) -> Self {
        if enabled {
            Self::Track
        } else {
            Self::Off
        }
    }

    pub(crate) fn prepare(
        self,
        slot: &mut Option<Analysis>,
        path: &Path,
        playback: TrackPlayback,
        trim: Option<Range<Duration>>,
    ) {
        if matches!(self, Self::Off) {
            *slot = None;
            return;
        }
        let (start, range) = PlaybackSource::bounds(playback.start_ms, playback.end_ms, trim);
        let mut end = range.map(|range| range.end);
        if let Self::Excerpt(duration) = self {
            let limit = start.saturating_add(duration);
            end = Some(end.map_or(limit, |end| end.min(limit)));
        }
        if slot.as_ref().is_some_and(|analysis| {
            analysis.key.path == path && analysis.key.start == start && analysis.key.end == end
        }) {
            return;
        }
        *slot = Key::new(path, start, end).map(Analysis::start);
    }
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct Key {
    path: PathBuf,
    length: u64,
    modified: SystemTime,
    start: Duration,
    end: Option<Duration>,
}

impl Key {
    fn new(path: &Path, start: Duration, end: Option<Duration>) -> Option<Self> {
        let file = fs::metadata(path).ok()?;
        Some(Self {
            path: path.to_owned(),
            length: file.len(),
            modified: file.modified().ok()?,
            start,
            end,
        })
    }
}

type ResultCell = OnceLock<f32>;

pub(crate) struct Analysis {
    key: Key,
    result: Arc<ResultCell>,
}

#[derive(Default)]
struct Cache {
    ready: VecDeque<(Key, f32)>,
    running: HashMap<Key, Weak<ResultCell>>,
}

static CACHE: LazyLock<Mutex<Cache>> = LazyLock::new(Mutex::default);

impl Analysis {
    fn start(key: Key) -> Self {
        let mut cache = CACHE.lock().unwrap();
        if let Some(index) = cache.ready.iter().position(|(cached, _)| *cached == key) {
            let entry = cache.ready.remove(index).unwrap();
            let result = Arc::new(OnceLock::from(entry.1));
            cache.ready.push_back(entry);
            return Self { key, result };
        }
        if let Some(result) = cache.running.get(&key).and_then(Weak::upgrade) {
            return Self { key, result };
        }
        cache.running.retain(|_, result| result.strong_count() > 0);
        let result = Arc::new(OnceLock::new());
        let worker_result = Arc::downgrade(&result);
        cache.running.insert(key.clone(), worker_result.clone());
        drop(cache);

        let worker_key = key.clone();
        let worker = thread::Builder::new()
            .name("track-loudness".into())
            .spawn(move || {
                let gain = std::panic::catch_unwind(|| measure_file(&worker_key, &worker_result))
                    .ok()
                    .flatten();
                let Some(result) = worker_result.upgrade() else {
                    return;
                };
                let mut cache = CACHE.lock().unwrap();
                if let Some(gain) = gain {
                    if cache.ready.len() == CACHE_SIZE {
                        cache.ready.pop_front();
                    }
                    cache.ready.push_back((worker_key.clone(), gain));
                }
                cache.running.remove(&worker_key);
                let _ = result.set(gain.unwrap_or(1.0));
            });
        if let Err(error) = worker {
            diagnostics::error("audio.normalization", &error.to_string());
            let mut cache = CACHE.lock().unwrap();
            cache.running.remove(&key);
            let _ = result.set(1.0);
        }
        Self { key, result }
    }

    pub(crate) fn gain(&self) -> Option<f32> {
        self.result.get().copied()
    }
}

fn measure_file(key: &Key, result: &Weak<ResultCell>) -> Option<f32> {
    let active = || result.strong_count() > 0;
    if !active() {
        return None;
    }
    let decoder = match decoder_at(&key.path, key.start, None) {
        Ok(decoder) => decoder,
        Err(error) => {
            diagnostics::failure(
                "audio.normalization",
                "Could not analyze track level",
                &*error,
            );
            return None;
        }
    };
    let duration = key.end.map(|end| end.saturating_sub(key.start));
    measure(decoder, duration, active)
}

fn measure(
    mut source: impl Source,
    duration: Option<Duration>,
    active: impl Fn() -> bool,
) -> Option<f32> {
    let rate = source.sample_rate().get();
    let channels = u32::from(source.channels().get());
    let frame_size = channels as usize;
    let mut meter =
        EbuR128::new(channels, rate, Mode::I | Mode::TRUE_PEAK | Mode::HISTOGRAM).ok()?;
    if channels == 1 {
        // A mono track played through both speakers should match an equivalent stereo track.
        meter.set_channel(0, Channel::DualMono).ok()?;
    }
    let mut remaining = duration.map_or(usize::MAX, |duration| {
        (duration.as_secs_f64() * f64::from(rate)).round() as usize
    });
    let mut samples = Vec::with_capacity(4096 * frame_size);
    while remaining > 0 && active() {
        samples.clear();
        let frames = remaining.min(4096);
        samples.extend(source.by_ref().take(frames * frame_size));
        samples.truncate(samples.len() / frame_size * frame_size);
        if samples.is_empty() {
            break;
        }
        if samples.iter().any(|sample| !sample.is_finite()) {
            return None;
        }
        meter.add_frames_f32(&samples).ok()?;
        let decoded = samples.len() / frame_size;
        remaining -= decoded;
        if decoded < frames {
            break;
        }
    }
    if !active() {
        return None;
    }
    let loudness = meter.loudness_global().ok()?;
    let mut peak: f64 = 0.0;
    for channel in 0..channels {
        peak = peak.max(meter.true_peak(channel).ok()?);
    }
    let gain_db = if loudness.is_finite() {
        (TARGET_LUFS - loudness).min(MAX_BOOST_DB)
    } else {
        0.0 // Silence and excerpts too short to measure should not be amplified.
    };
    let peak_headroom = PEAK_CEILING_DB - 20.0 * peak.log10();
    Some(10.0_f64.powf(gain_db.min(peak_headroom) / 20.0) as f32)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rodio::{buffer::SamplesBuffer, source::SineWave};

    #[test]
    fn quiet_and_loud_tracks_converge_without_changing_dynamics() {
        let gain = |amplitude| {
            let source = SineWave::new(1_000.0).amplify(amplitude);
            measure(source, Some(Duration::from_secs(2)), || true).unwrap()
        };
        let quiet = 0.02;
        let loud = 0.6;
        assert!(gain(quiet) > 1.0);
        assert!(gain(loud) < 1.0);
        assert!((quiet * gain(quiet) - loud * gain(loud)).abs() < 0.002);
        assert_eq!(gain(0.0), 1.0);
    }

    #[test]
    fn measures_only_the_excerpt_and_respects_its_peak_headroom() {
        let tone = SineWave::new(1_000.0);
        let rate = tone.sample_rate();
        let channels = tone.channels();
        let frames = rate.get() as usize;
        let mut samples: Vec<_> = tone
            .take(frames * 2)
            .enumerate()
            .map(|(index, sample)| sample * if index < frames { 0.02 } else { 0.6 })
            .collect();
        let gain = |samples, duration| {
            measure(
                SamplesBuffer::new(channels, rate, samples),
                duration,
                || true,
            )
            .unwrap()
        };
        let excerpt = Some(Duration::from_secs(1));
        assert!(gain(samples.clone(), excerpt) > 1.0);
        assert!(gain(samples.clone(), None) < 1.0);
        samples[frames / 2] = 0.98;
        assert!(gain(samples, excerpt) * 0.98 <= 10.0_f32.powf(-1.0 / 20.0) + 1e-6);
    }
}
