use realfft::RealFftPlanner;
use rodio::Source;
use std::path::Path;

const MIN_SECONDS: f64 = 8.0;
const MAX_SECONDS: f64 = 240.0;
const TARGET_RATE: f64 = 11_025.0;
const FRAME: usize = 1024;
const HOP: usize = 128;
const BANDS: usize = 40;
const MIN_BPM: f64 = 40.0;
const MAX_BPM: f64 = 240.0;
// Compare up to eight pulses, or four bars at 40 BPM.
const MAX_LAG_SECONDS: f64 = 6.0;
// The strongest pulse is found with a loose preference for the style's range.
const PULSE_SPREAD: f64 = 0.8;

/// The musical style sets the expected tempo range, which decides between
/// half, double and triple tempo readings of the same pulse.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Style {
    Tango,
    Vals,
    Milonga,
    Other,
}

impl Style {
    pub(crate) fn reference_bpm(self) -> f64 {
        self.prior().0
    }

    pub(crate) fn from_type_name(name: &str, is_cortina: bool) -> Self {
        if is_cortina {
            return Self::Other;
        }
        match name.trim().to_lowercase().as_str() {
            "tango" => Self::Tango,
            "vals" => Self::Vals,
            "milonga" => Self::Milonga,
            _ => Self::Other,
        }
    }

    // Log-normal prior: (center BPM, spread in octaves).
    fn prior(self) -> (f64, f64) {
        match self {
            Self::Tango => (125.0, 0.3),
            Self::Vals => (65.0, 0.25),
            Self::Milonga => (110.0, 0.3),
            Self::Other => (120.0, 0.5),
        }
    }

    // Tags may count every waltz beat, or two subdivisions per dance step.
    pub(crate) fn dance_bpm(self, bpm: f64) -> f64 {
        let divisor = match self {
            Self::Vals if bpm >= 150.0 => 3.0,
            Self::Vals if bpm >= 100.0 => 2.0,
            Self::Tango | Self::Milonga if bpm >= 180.0 => 2.0,
            _ => return bpm,
        };
        (bpm * 10.0 / divisor).round() / 10.0
    }

    fn weight(self, bpm: f64, spread: f64) -> f64 {
        (-0.5 * ((bpm / self.prior().0).log2() / spread).powi(2)).exp()
    }
}

/// Keep compact estimates for each style: the same file can occur in several
/// catalog entries and the style may only be known after decoding.
pub(crate) struct Tempo {
    passages: Vec<[Option<f64>; 4]>,
}

impl Tempo {
    pub(crate) fn bpm(&self, style: Style) -> Option<f64> {
        let mut values: Vec<_> = self
            .passages
            .iter()
            .filter_map(|p| p[style as usize])
            .collect();
        values.sort_by(f64::total_cmp);
        // A majority must agree within ±5%. Each passage gets one vote,
        // independent of loudness or the strength of the accompaniment.
        let mut best = &values[..0];
        for (i, &low) in values.iter().enumerate() {
            let count = values[i..].partition_point(|&bpm| bpm <= low * 1.05 / 0.95);
            if count > best.len() {
                best = &values[i..i + count];
            }
        }
        if best.len() * 2 <= self.passages.len() {
            return None;
        }
        let middle = (best[(best.len() - 1) / 2] + best[best.len() / 2]) / 2.0;
        Some((middle * 10.0).round() / 10.0)
    }
}

struct Passage {
    frames_per_second: f64,
    correlation: Vec<f64>,
}

impl Passage {
    fn estimates(&self) -> [Option<f64>; 4] {
        const STEP: f64 = 0.1;
        let steps = ((MAX_BPM - MIN_BPM) / STEP).round() as usize;
        let scores: Vec<_> = (0..=steps)
            .map(|i| {
                let bpm = MIN_BPM + i as f64 * STEP;
                (bpm, self.score(bpm, 4).max(0.0))
            })
            .collect();
        // Compare only peaks, so the prior cannot favor a slope between two tempos.
        let radius = 10;
        let peaks: Vec<_> = (0..scores.len())
            .filter(|&i| {
                let range = i.saturating_sub(radius)..(i + radius + 1).min(scores.len());
                scores[i].1 > 0.0 && scores[range].iter().all(|other| other.1 <= scores[i].1)
            })
            .map(|i| scores[i])
            .collect();
        [Style::Tango, Style::Vals, Style::Milonga, Style::Other]
            .map(|style| self.estimate(style, &peaks))
    }

    fn estimate(&self, style: Style, peaks: &[(f64, f64)]) -> Option<f64> {
        let pick = |candidates: &mut dyn Iterator<Item = (f64, f64)>, spread| {
            candidates
                .map(|(bpm, score)| (bpm, score * style.weight(bpm, spread)))
                .max_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(bpm, _)| bpm)
        };
        let pulse = pick(&mut peaks.iter().copied(), PULSE_SPREAD)?;
        let multiples: &[f64] = match style {
            Style::Vals => &[1.0 / 3.0, 0.5, 2.0 / 3.0, 1.0, 1.5, 2.0, 3.0],
            _ => &[0.25, 0.5, 1.0, 2.0, 4.0],
        };
        // Then choose how to count that pulse, considering only related tempos.
        let best = pick(
            &mut multiples.iter().filter_map(|multiple| {
                let target = pulse * multiple;
                peaks
                    .iter()
                    .copied()
                    .filter(|(bpm, _)| (bpm / target - 1.0).abs() <= 0.03)
                    .max_by(|a, b| a.1.total_cmp(&b.1))
            }),
            style.prior().1,
        )
        .unwrap_or(pulse);

        // Later beats pin down the period more precisely than the first one.
        let mut refined = (best, f64::MIN);
        let mut bpm = best * 0.985;
        while bpm <= best * 1.015 {
            let score = self.score(bpm, 8);
            if score > refined.1 {
                refined = (bpm, score);
            }
            bpm += 0.01;
        }
        // Weak periodicity after removing the noise floor is not a beat.
        (refined.1 >= 0.06).then(|| style.dance_bpm(refined.0))
    }

    fn score(&self, bpm: f64, beats: usize) -> f64 {
        let period = 60.0 * self.frames_per_second / bpm;
        let mut sum = 0.0;
        let mut count = 0;
        for value in (1..=beats).map_while(|beat| self.correlation_at(period * beat as f64)) {
            sum += value;
            count += 1;
        }
        sum / count.max(1) as f64
    }

    fn correlation_at(&self, lag: f64) -> Option<f64> {
        let index = lag.floor() as usize;
        let next = self.correlation.get(index + 1)?;
        let fraction = lag - index as f64;
        Some(self.correlation[index] * (1.0 - fraction) + next * fraction)
    }
}

pub(crate) fn analyze(path: &Path) -> Option<Tempo> {
    let decoder = super::open_decoder(path).ok()?;
    let channels = usize::from(decoder.channels().get());
    let source_rate = f64::from(decoder.sample_rate().get());
    let factor = ((source_rate / TARGET_RATE).round() as usize).max(1);
    let rate = source_rate / factor as f64;
    let limit = (MAX_SECONDS * rate) as usize;
    let per_sample = channels * factor;
    let mut samples = decoder.into_iter();
    let mut mono = Vec::with_capacity(limit);
    'decode: while mono.len() < limit {
        let mut sum = 0.0;
        for _ in 0..per_sample {
            let Some(sample) = samples.next() else {
                break 'decode;
            };
            sum += sample;
        }
        mono.push(sum / per_sample as f32);
    }
    from_samples(&mono, rate)
}

fn from_samples(samples: &[f32], rate: f64) -> Option<Tempo> {
    let frames_per_second = rate / HOP as f64;
    let onsets = onset_strength(samples, rate)?;
    if (onsets.len() as f64) < MIN_SECONDS * frames_per_second {
        return None;
    }
    let count = (onsets.len() as f64 / frames_per_second / 24.0)
        .round()
        .max(1.0) as usize;
    let passages: Vec<_> = (0..count)
        .map(|i| {
            let segment = &onsets[i * onsets.len() / count..(i + 1) * onsets.len() / count];
            passage(segment, frames_per_second).map_or([None; 4], |p| p.estimates())
        })
        .collect();
    passages
        .iter()
        .flatten()
        .any(Option::is_some)
        .then_some(Tempo { passages })
}

fn passage(onsets: &[f64], frames_per_second: f64) -> Option<Passage> {
    let mean = onsets.iter().sum::<f64>() / onsets.len() as f64;
    let onsets: Vec<_> = onsets.iter().map(|x| x - mean).collect();
    let max_lag = ((MAX_LAG_SECONDS * frames_per_second) as usize).min(onsets.len() / 2);
    let correlation: Vec<_> = (0..=max_lag)
        .map(|lag| {
            onsets[lag..]
                .iter()
                .zip(&onsets)
                .map(|(a, b)| a * b)
                .sum::<f64>()
                / (onsets.len() - lag) as f64
        })
        .collect();
    let power = correlation[0];
    if !power.is_finite() || power <= 1e-12 {
        return None;
    }
    Some(Passage {
        frames_per_second,
        correlation: correlation.into_iter().map(|value| value / power).collect(),
    })
}

// Spectral flux on log-spaced bands, so bass, piano and bandoneon attacks count
// even when hiss or sustained notes dominate the overall loudness.
fn onset_strength(samples: &[f32], rate: f64) -> Option<Vec<f64>> {
    // Invalid audio headers can put the upper band below the 30 Hz lower edge.
    if samples.len() < FRAME || !rate.is_finite() || rate * 0.45 <= 30.0 {
        return None;
    }
    let mut edges: Vec<usize> = (0..=BANDS)
        .map(|band| {
            let low: f64 = 30.0;
            let high = 5_000.0_f64.min(rate * 0.45);
            let frequency = low * (high / low).powf(band as f64 / BANDS as f64);
            (frequency * FRAME as f64 / rate).round() as usize
        })
        .collect();
    edges.dedup();
    if edges.len() < 2 {
        return None;
    }

    let fft = RealFftPlanner::<f32>::new().plan_fft_forward(FRAME);
    let window: Vec<f32> = (0..FRAME)
        .map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / FRAME as f32).cos())
        .collect();
    let mut input = fft.make_input_vec();
    let mut spectrum = fft.make_output_vec();
    let bands = edges.len() - 1;
    let frames = (samples.len() - FRAME) / HOP + 1;
    let mut levels = Vec::with_capacity(frames * bands);
    for frame in 0..frames {
        let start = frame * HOP;
        for ((input, sample), weight) in input
            .iter_mut()
            .zip(&samples[start..start + FRAME])
            .zip(&window)
        {
            *input = sample * weight;
        }
        fft.process(&mut input, &mut spectrum).ok()?;
        levels.extend(edges.windows(2).map(|edge| {
            let energy: f32 = spectrum[edge[0]..edge[1]]
                .iter()
                .map(|c| c.norm_sqr())
                .sum();
            10.0 * (energy + 1e-10).log10()
        }));
    }
    // Ignore changes far below the loudest passage, such as noise in silent gaps.
    let floor = levels.iter().copied().fold(f32::MIN, f32::max) - 80.0;
    for level in &mut levels {
        *level = level.max(floor);
    }
    let flux: Vec<f64> = std::iter::once(0.0)
        .chain(
            levels
                .chunks(bands)
                .collect::<Vec<_>>()
                .windows(2)
                .map(|pair| {
                    pair[1]
                        .iter()
                        .zip(pair[0])
                        .map(|(now, before)| f64::from((now - before).max(0.0)))
                        .sum::<f64>()
                        / bands as f64
                }),
        )
        .collect();

    // Remove slow loudness changes, keeping only the peaks above the local average.
    let radius = (rate / HOP as f64 / 2.0) as usize;
    let mut sums = vec![0.0; flux.len() + 1];
    for (i, value) in flux.iter().enumerate() {
        sums[i + 1] = sums[i] + value;
    }
    Some(
        (0..flux.len())
            .map(|i| {
                let range = i.saturating_sub(radius)..(i + radius + 1).min(flux.len());
                let mean = (sums[range.end] - sums[range.start]) / range.len() as f64;
                (flux[i] - mean).max(0.0)
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_sample_rates_cannot_reverse_frequency_bands() {
        for rate in [0.0, 40.0, f64::NAN] {
            assert!(onset_strength(&[0.0; FRAME], rate).is_none());
        }
    }

    fn clicks(bpm: f64, accent_every: usize, seconds: f64) -> Vec<f32> {
        let rate = TARGET_RATE;
        let mut samples = vec![0.0; (seconds * rate) as usize];
        let period = 60.0 * rate / bpm;
        let mut beat = 0;
        while (beat as f64 * period) as usize + 200 < samples.len() {
            let start = (beat as f64 * period) as usize;
            let gain = if beat % accent_every == 0 { 1.0 } else { 0.5 };
            for i in 0..200 {
                let decay = (-(i as f32) / 40.0).exp();
                samples[start + i] += gain * decay * (i as f32 * 0.7).sin();
            }
            beat += 1;
        }
        samples
    }

    #[test]
    fn tempo_follows_the_style_range_for_the_same_pulse() {
        let tango = from_samples(&clicks(124.0, 2, 60.0), TARGET_RATE).unwrap();
        assert!((tango.bpm(Style::Tango).unwrap() - 124.0).abs() < 0.6);

        let vals = from_samples(&clicks(192.0, 3, 60.0), TARGET_RATE).unwrap();
        assert!((vals.bpm(Style::Vals).unwrap() - 64.0).abs() < 0.6);

        let milonga = from_samples(&clicks(108.0, 2, 60.0), TARGET_RATE).unwrap();
        assert!((milonga.bpm(Style::Milonga).unwrap() - 108.0).abs() < 0.6);
    }

    #[test]
    fn dance_tempo_counts_bars_and_steps_even_with_faster_subdivisions() {
        for (style, pulse, accent, expected) in [
            (Style::Vals, 225.0, 3, 75.0),
            (Style::Tango, 220.0, 2, 110.0),
        ] {
            let tempo = from_samples(&clicks(pulse, accent, 24.0), TARGET_RATE).unwrap();
            assert!((tempo.bpm(style).unwrap() - expected).abs() < 0.6);
            assert_eq!(style.dance_bpm(pulse), expected);
            assert_eq!(style.dance_bpm(expected), expected);
            assert_eq!(Style::Other.dance_bpm(pulse), pulse);
        }
    }

    #[test]
    fn tempo_requires_agreement_and_ignores_a_conflicting_intro() {
        let mut samples = clicks(148.0, 2, 24.0);
        samples.extend(clicks(111.0, 2, 24.0));
        let split = from_samples(&samples, TARGET_RATE).unwrap();
        assert_eq!(split.bpm(Style::Tango), None);
        samples.extend(clicks(113.0, 2, 24.0));
        let majority = from_samples(&samples, TARGET_RATE).unwrap();
        assert!((majority.bpm(Style::Tango).unwrap() - 112.0).abs() < 0.6);
    }

    #[test]
    fn silence_has_no_tempo() {
        assert!(from_samples(&vec![0.0; 60 * TARGET_RATE as usize], TARGET_RATE).is_none());
    }

    // Compares estimates with reference values from a tab-separated file of
    // `path<TAB>bpm<TAB>type` lines:
    // BPM_REFERENCE=file cargo test --release tempo_matches -- --ignored --nocapture
    #[test]
    #[ignore]
    fn tempo_matches_reference_values() {
        use std::sync::{
            atomic::{AtomicUsize, Ordering},
            Mutex,
        };
        let Ok(reference) = std::env::var("BPM_REFERENCE") else {
            return;
        };
        let rows: Vec<(String, f64, Style)> = std::fs::read_to_string(reference)
            .unwrap()
            .lines()
            .filter_map(|line| {
                let mut fields = line.split('\t');
                let path = fields.next()?.to_owned();
                let bpm = fields.next()?.parse().ok()?;
                let style = Style::from_type_name(fields.next()?, false);
                Some((path, bpm, style))
            })
            .collect();
        let next = AtomicUsize::new(0);
        let results = Mutex::new(Vec::new());
        std::thread::scope(|scope| {
            for _ in 0..std::thread::available_parallelism().map_or(4, |n| n.get()) {
                scope.spawn(|| loop {
                    let index = next.fetch_add(1, Ordering::Relaxed);
                    let Some((path, reference, style)) = rows.get(index) else {
                        break;
                    };
                    let bpm = analyze(Path::new(path)).and_then(|tempo| tempo.bpm(*style));
                    results
                        .lock()
                        .unwrap()
                        .push((*reference, *style, bpm, path));
                });
            }
        });
        let results = results.into_inner().unwrap();
        let close = |a: f64, b: f64| (a / b - 1.0).abs() <= 0.04;
        let related =
            |a: f64, b: f64, ratios: &[f64]| ratios.iter().any(|ratio| close(a, b * ratio));
        for style in [
            None,
            Some(Style::Tango),
            Some(Style::Vals),
            Some(Style::Milonga),
        ] {
            let rows: Vec<_> = results
                .iter()
                .filter(|row| style.is_none_or(|style| row.1 == style))
                .collect();
            let found: Vec<_> = rows
                .iter()
                .filter_map(|row| Some((row.0, row.2?)))
                .collect();
            let count = |ratios: &[f64]| {
                let count = found
                    .iter()
                    .filter(|(r, b)| related(*b, *r, ratios))
                    .count();
                100.0 * count as f64 / rows.len().max(1) as f64
            };
            eprintln!(
                "{style:?} ({} tracks): found {:.0}% · same as reference {:.0}% · ×1/×2/×½/×3 {:.0}% · related {:.0}%",
                rows.len(),
                100.0 * found.len() as f64 / rows.len().max(1) as f64,
                count(&[1.0]),
                count(&[1.0, 2.0, 0.5, 3.0]),
                count(&[1.0, 2.0, 0.5, 3.0, 1.0 / 3.0, 1.5, 2.0 / 3.0]),
            );
        }
        if std::env::var_os("BPM_REFERENCE_DETAILS").is_some() {
            for (reference, style, bpm, path) in &results {
                if bpm.is_none_or(|bpm| !close(bpm, *reference)) {
                    eprintln!("{reference:>6.1} {bpm:>12?} {style:?} {path}");
                }
            }
        }
    }
}
