//! A local comparison aid. Acoustic similarity can only propose a review:
//! it never changes the preferred file or merges two recordings.
use crate::audio;
use realfft::RealFftPlanner;
use rodio::Source;
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

const RATE: usize = 8000;
const FRAME: usize = 1024;
const HOP: usize = 800;

// Downmix and box-filter before resampling. Use a short excerpt so a large
// collection need not be decoded in full.
fn excerpt(path: &Path) -> Option<Vec<f32>> {
    let mut decoder = audio::open_decoder(path).ok()?;
    let channels = decoder.channels().get() as usize;
    let rate = decoder.sample_rate().get() as usize;
    if !(RATE..=384000).contains(&rate) || channels > 16 {
        return None;
    }
    let mut samples = Vec::with_capacity(RATE * 32);
    for i in 0..RATE * 32 {
        let n = ((i + 1) * rate / RATE - i * rate / RATE) * channels;
        let mut sum = 0.;
        for _ in 0..n {
            let Some(x) = decoder.next() else {
                return Some(samples);
            };
            sum += x;
        }
        samples.push(sum / n as f32);
    }
    Some(samples)
}

// Strongest partial in each band. Quantizing the frequency and indexing
// pairs of frames makes this insensitive to gain and small leading gaps.
fn landmarks(samples: &[f32]) -> Option<Vec<(u64, i32)>> {
    let fft = RealFftPlanner::<f32>::new().plan_fft_forward(FRAME);
    let window: Vec<_> = (0..FRAME)
        .map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / FRAME as f32).cos())
        .collect();
    let mut input = fft.make_input_vec();
    let mut output = fft.make_output_vec();
    let mut frames = Vec::new();
    for frame in samples.windows(FRAME).step_by(HOP) {
        for ((x, y), w) in input.iter_mut().zip(frame).zip(&window) {
            *x = y * w;
        }
        fft.process(&mut input, &mut output).ok()?;
        let mut key = 0u32;
        for band in [14..41, 41..84, 84..159, 159..340] {
            let peak =
                band.max_by(|&a, &b| output[a].norm_sqr().total_cmp(&output[b].norm_sqr()))?;
            key = (key << 8) | ((peak / 2) as u32);
        }
        frames.push(key);
    }
    let mut seen = HashSet::new();
    let points: Vec<_> = frames
        .iter()
        .zip(frames.iter().skip(5))
        .enumerate()
        .filter_map(|(i, (&a, &b))| {
            let key = ((a as u64) << 32) | b as u64;
            (a != b && seen.insert(key)).then_some((key, i as i32))
        })
        .collect();
    (points.len() >= 60).then_some(points)
}

#[derive(Default)]
struct Index(HashMap<u64, Vec<(i64, i32)>>);
impl Index {
    fn add(&mut self, id: i64, points: Vec<(u64, i32)>) -> HashSet<i64> {
        let mut votes = HashMap::<(i64, i32), usize>::new();
        let mut matches = HashSet::new();
        for (key, time) in points {
            let old = self.0.entry(key).or_default();
            for &(other, t) in old.iter() {
                let offset = time - t;
                let count = votes.entry((other, offset)).or_default();
                *count += 1;
                if *count >= 12 {
                    matches.insert(other);
                }
            }
            old.push((id, time));
        }
        matches
    }
}

pub fn search(
    files: Vec<(i64, String)>,
    cancel: &std::sync::atomic::AtomicBool,
) -> Vec<(i64, i64)> {
    let mut index = Index::default();
    let mut pairs = Vec::new();
    for (id, file) in files {
        if cancel.load(std::sync::atomic::Ordering::Relaxed) {
            break;
        }
        let points = std::panic::catch_unwind(|| landmarks(&excerpt(Path::new(&file))?))
            .ok()
            .flatten();
        if let Some(points) = points {
            for other in index.add(id, points) {
                pairs.push((other.min(id), other.max(id)));
            }
        }
    }
    pairs
}

#[test]
fn recognizes_gain_and_delayed_start_but_rejects_silence() {
    let mut idx = Index::default();
    let samples: Vec<_> = (0..RATE * 15)
        .map(|i| {
            let t = i as f32 / RATE as f32;
            [150., 410., 810., 1570.]
                .iter()
                .map(|hz| (std::f32::consts::TAU * (hz * t + 5. * (t * hz / 200.).sin())).sin())
                .sum::<f32>()
                * 0.1
        })
        .collect();
    idx.add(1, landmarks(&samples).unwrap());
    let mut delayed = vec![0.; RATE];
    delayed.extend(samples.iter().map(|x| x * 0.2));
    assert!(idx.add(2, landmarks(&delayed).unwrap()).contains(&1));
    assert!(landmarks(&vec![0.; RATE * 15]).is_none());
}
