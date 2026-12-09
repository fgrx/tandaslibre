use super::blocks;
use rustfft::{num_complex::Complex32, Fft, FftPlanner};
use std::io::Result;
use std::{fs, path::Path, sync::Arc};

const SIZE: usize = 2048;
const HOP: usize = SIZE / 4;
const BINS: usize = SIZE / 2 + 1;
const LOW_DB: f32 = -120.0;
const HISTOGRAM: usize = 160;

pub const RESONANCES: [f32; 6] = [2000., 2500., 3150., 4000., 5000., 6300.];

/// Compare each third-octave band to both flanks. Require musical energy
/// outside the band too: a lone high note is insufficient evidence.
pub fn resonance_scores(power: &[f32], bin_hz: f32) -> [f32; RESONANCES.len()] {
    let total = power.iter().sum::<f32>();
    RESONANCES.map(|hz| resonance_score(power, total, bin_hz, hz))
}

pub(super) fn resonance_score(power: &[f32], total: f32, bin_hz: f32, hz: f32) -> f32 {
    let [a, b, c, d] =
        [0.7071, 0.8909, 1.1225, 1.4142].map(|edge| (hz * edge / bin_hz).ceil() as usize);
    if d > power.len() || a >= b || b >= c || c >= d {
        return 0.0;
    }
    let middle = power[b..c].iter().sum::<f32>();
    if middle < 0.06 * total || middle > 0.9 * total || total <= 1e-12 {
        return 0.0;
    }
    let flank = (power[a..b].iter().sum::<f32>() / (b - a) as f32)
        .max(power[c..d].iter().sum::<f32>() / (d - c) as f32);
    let ratio = middle / ((c - b) as f32 * flank + total * 1e-10);
    ((ratio.log10() - 0.48) / 0.72).clamp(0.0, 1.0)
}

struct Spectrum {
    window: [f32; SIZE],
    forward: Arc<dyn Fft<f32>>,
    inverse: Arc<dyn Fft<f32>>,
    scratch: Vec<Complex32>,
}

impl Spectrum {
    fn new() -> Self {
        let mut planner = FftPlanner::new();
        let forward = planner.plan_fft_forward(SIZE);
        let inverse = planner.plan_fft_inverse(SIZE);
        let scratch = vec![
            Complex32::ZERO;
            forward
                .get_inplace_scratch_len()
                .max(inverse.get_inplace_scratch_len())
        ];
        Self {
            forward,
            inverse,
            scratch,
            window: std::array::from_fn(|i| {
                (std::f32::consts::PI * i as f32 / SIZE as f32)
                    .sin()
                    .powi(2)
            }),
        }
    }

    fn analyze(&mut self, input: &[f32], bins: &mut [Complex32]) {
        for ((bin, &sample), &weight) in bins.iter_mut().zip(input).zip(&self.window) {
            *bin = Complex32::new(sample * weight, 0.0);
        }
        self.forward.process_with_scratch(bins, &mut self.scratch);
    }

    fn synthesize(&mut self, bins: &mut [Complex32], gains: &[f32], overlap: &mut [f32]) {
        for (i, bin) in bins.iter_mut().enumerate() {
            *bin *= gains[i.min(SIZE - i)];
        }
        self.inverse.process_with_scratch(bins, &mut self.scratch);
        for ((sample, bin), weight) in overlap.iter_mut().zip(bins).zip(self.window) {
            // Four Hann windows squared sum to 1.5.
            *sample += bin.re * weight / (1.5 * SIZE as f32);
        }
    }
}

fn add_power(total: &mut [f32], bins: &[Complex32]) {
    for (power, bin) in total.iter_mut().zip(bins) {
        *power += bin.norm_sqr();
    }
}

/// Estimate the floor from the lower fifth of each bin's observations. A local
/// median caps narrow peaks so a sustained note doesn't become part of the floor.
fn noise_profile(histograms: &[[u32; HISTOGRAM]]) -> Vec<f32> {
    let quiet: Vec<_> = histograms
        .iter()
        .map(|histogram| {
            let count = histogram.iter().sum::<u32>();
            if count == 0 {
                return 0.0;
            }
            let mut remaining = count.div_ceil(5);
            for (i, &hits) in histogram.iter().enumerate() {
                if hits >= remaining {
                    return 10_f32.powf((LOW_DB + i as f32 + 0.5) / 10.0);
                }
                remaining -= hits;
            }
            0.0
        })
        .collect();
    (0..BINS)
        .map(|bin| {
            let mut neighbors: [f32; 13] =
                std::array::from_fn(|i| quiet[(bin + i).saturating_sub(6).min(BINS - 1)]);
            let (_, median, _) = neighbors.select_nth_unstable_by(6, f32::total_cmp);
            // Convert the lower power quantile to a useful estimate of the mean.
            4.0 * quiet[bin].min(*median * 1.5)
        })
        .collect()
}

/// Returns whether a two-channel input was judged nearly mono, even if the
/// caller requested detection only. The optional output keeps the same layout.
pub fn restore_music(
    input: &Path,
    output: Option<&Path>,
    channels: usize,
    strength: u8,
    rate: usize,
    metallic: u8,
    detect_mono: bool,
    fold_mono: bool,
) -> Result<bool> {
    let mut spectrum = Spectrum::new();
    let mut bins = vec![vec![Complex32::ZERO; SIZE]; channels];
    let mut power = vec![0.0; BINS];
    let mut histograms = vec![[0; HISTOGRAM]; BINS];
    let mut energies = [0.0_f64; 3];
    blocks(input, None, channels, SIZE, 0, |count, frames, _| {
        if channels == 2 && detect_mono {
            for (&left, &right) in frames[0][..count].iter().zip(&frames[1]) {
                let (l, r) = (f64::from(left), f64::from(right));
                energies[0] += l * l;
                energies[1] += r * r;
                energies[2] += l * r;
            }
        }
        if strength == 0 || count != SIZE || frames.iter().flatten().all(|&x| x == 0.0) {
            return;
        }
        power.fill(0.0);
        for (frame, bins) in frames.iter().zip(&mut bins) {
            spectrum.analyze(frame, bins);
            add_power(&mut power, bins);
        }
        for (histogram, &power) in histograms.iter_mut().zip(&power) {
            let bucket = (10.0 * (power / channels as f32).log10() - LOW_DB) as usize;
            histogram[bucket.min(HISTOGRAM - 1)] += 1;
        }
    })?;
    let [left, right, cross] = energies;
    let nearly_mono = left > 0.0
        && right > 0.0
        && cross / (left * right).sqrt() > 0.98
        && left.min(right) / left.max(right) > 0.8;
    let Some(output) = output else {
        return Ok(nearly_mono);
    };
    let fold = nearly_mono && fold_mono;
    if strength == 0 && metallic == 0 {
        if fold {
            blocks(
                input,
                Some(output),
                channels,
                SIZE,
                0,
                |_, source, target| {
                    for i in 0..SIZE {
                        let mono = 0.5 * (source[0][i] + source[1][i]);
                        target[0][i] = mono;
                        target[1][i] = mono;
                    }
                },
            )?;
        } else {
            fs::copy(input, output)?;
        }
        return Ok(nearly_mono);
    }
    let profile = noise_profile(&histograms);
    let mut history = vec![vec![0.0; SIZE]; channels];
    let mut overlap = history.clone();
    let mut gains = vec![1.0; BINS];
    let mut desired = gains.clone();
    let amount = f32::from(strength) / 100.0;
    let floor = 10_f32.powf(-(6.0 + 18.0 * amount * amount) / 20.0);
    let bin_hz = rate as f32 / SIZE as f32;
    // Raised cosine across each band, with unity gain at the edges.
    let bands = RESONANCES.map(|hz| {
        (1..BINS)
            .filter_map(|i| {
                let distance = (i as f32 * bin_hz / hz).log2().abs() * 4.0;
                (distance < 1.0).then(|| (i, 0.5 + 0.5 * (std::f32::consts::PI * distance).cos()))
            })
            .collect::<Vec<_>>()
    });
    blocks(
        input,
        Some(output),
        channels,
        HOP,
        SIZE / HOP - 1,
        |_, source, target| {
            power.fill(0.0);
            for (i, (history, bins)) in history.iter_mut().zip(&mut bins).enumerate() {
                history.copy_within(HOP.., 0);
                for (j, sample) in history[SIZE - HOP..].iter_mut().enumerate() {
                    *sample = if fold {
                        0.5 * (source[0][j] + source[1][j])
                    } else {
                        source[i][j]
                    };
                }
                spectrum.analyze(history, bins);
                add_power(&mut power, bins);
            }
            for ((gain, noise), signal) in desired.iter_mut().zip(&profile).zip(&power) {
                let ratio = noise / (signal / channels as f32 + 1e-12);
                *gain = (1.0 - 4.0 * amount * ratio).max(floor);
            }
            if metallic > 0 {
                for (band, score) in bands.iter().zip(resonance_scores(&power, bin_hz)) {
                    let reduction = 0.45 * f32::from(metallic) / 100.0 * score;
                    for &(i, weight) in band {
                        desired[i] *= 1.0 - reduction * weight;
                    }
                }
            }
            for (i, gain) in gains.iter_mut().enumerate() {
                let smooth = 0.8 * desired[i]
                    + 0.1 * (desired[i.saturating_sub(1)] + desired[(i + 1).min(BINS - 1)]);
                // Recover quickly on note attacks and attenuate more slowly.
                let speed = if smooth > *gain { 0.9 } else { 0.35 };
                *gain += speed * (smooth - *gain);
            }
            for ((bins, overlap), target) in bins.iter_mut().zip(&mut overlap).zip(target) {
                spectrum.synthesize(bins, &gains, overlap);
                target.copy_from_slice(&overlap[..HOP]);
                overlap.copy_within(HOP.., 0);
                overlap[SIZE - HOP..].fill(0.0);
            }
        },
    )?;
    Ok(nearly_mono)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_samples(path: &Path, samples: impl Iterator<Item = f32>) -> Result<()> {
        Ok(fs::write(
            path,
            samples.flat_map(f32::to_le_bytes).collect::<Vec<_>>(),
        )?)
    }

    fn read_samples(path: &Path) -> Result<Vec<f32>> {
        Ok(fs::read(path)?
            .as_chunks::<4>()
            .0
            .iter()
            .map(|bytes| f32::from_le_bytes(*bytes))
            .collect())
    }

    #[test]
    fn metallic_correction_targets_the_resonant_band_without_hiss_reduction() -> Result<()> {
        let work = tempfile::tempdir()?;
        let input = work.path().join("input.f32");
        let output = work.path().join("output.f32");
        let tone =
            |i: usize, hz: f32| (std::f32::consts::TAU * hz * (i % 16000) as f32 / 16000.).sin();
        write_samples(
            &input,
            (0..32123).map(|i| 0.3 * tone(i, 440.) + 0.17 * tone(i, 3150.)),
        )?;
        restore_music(&input, Some(&output), 1, 0, 16000, 100, false, false)?;
        let samples = read_samples(&output)?;
        assert_eq!(samples.len(), 32123);
        let amplitude = |hz| (8000..24000).map(|i| samples[i] * tone(i, hz)).sum::<f32>() / 8000.;
        assert!((amplitude(440.) - 0.3).abs() < 0.003);
        assert!((0.08..0.12).contains(&amplitude(3150.)));
        Ok(())
    }

    #[test]
    fn shellac_noise_reduction_preserves_a_sustained_note() -> Result<()> {
        let work = tempfile::tempdir()?;
        let input = work.path().join("noisy.f32");
        let output = work.path().join("clean.f32");
        let tone =
            |i: usize| (std::f32::consts::TAU * 20.0 * (i % SIZE) as f32 / SIZE as f32).sin();
        let mut seed = 42_u32;
        write_samples(
            &input,
            (0..128_125).map(|i| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let noise = (seed as f32 / u32::MAX as f32 * 2.0 - 1.0) * 0.01;
                0.15 * tone(i) + noise
            }),
        )?;
        restore_music(&input, Some(&output), 1, 65, 44100, 0, false, false)?;
        let original = read_samples(&input)?;
        let restored = read_samples(&output)?;
        assert_eq!(original.len(), restored.len());

        let measure = |samples: &[f32]| {
            let range = SIZE * 2..SIZE * 62;
            let amplitude =
                2.0 * range.clone().map(|i| samples[i] * tone(i)).sum::<f32>() / range.len() as f32;
            let noise = range
                .map(|i| (samples[i] - amplitude * tone(i)).powi(2))
                .sum::<f32>();
            (amplitude, noise)
        };
        let (original_tone, original_noise) = measure(&original);
        let (restored_tone, restored_noise) = measure(&restored);
        let reduction = 10.0 * (original_noise / restored_noise).log10();
        assert!(reduction >= 10.0, "noise reduction: {reduction:.2} dB");
        assert!(
            (restored_tone / original_tone - 1.0).abs() < 0.03,
            "note amplitude: {original_tone:.4} -> {restored_tone:.4}"
        );
        Ok(())
    }

    #[test]
    fn folds_only_near_mono_and_keeps_stereo_layout() -> Result<()> {
        let work = tempfile::tempdir()?;
        let input = work.path().join("input.f32");
        let output = work.path().join("output.f32");
        let left = |i: usize| 0.2 * (i as f32 * 0.23).sin();
        let right = |i: usize| 0.2 * (i as f32 * 0.39).sin();
        let frames = 4211;
        write_samples(
            &input,
            (0..frames).flat_map(|i| [left(i), left(i) + 0.02 * right(i)]),
        )?;
        assert!(restore_music(
            &input,
            Some(&output),
            2,
            0,
            44100,
            0,
            true,
            true
        )?);
        let restored = read_samples(&output)?;
        assert_eq!(restored.len(), frames * 2);
        assert!(restored.chunks_exact(2).all(|frame| frame[0] == frame[1]));
        assert_eq!(
            restored[200],
            0.5 * (left(100) + (left(100) + 0.02 * right(100)))
        );

        write_samples(&input, (0..frames).flat_map(|i| [left(i), right(i)]))?;
        assert!(!restore_music(
            &input,
            Some(&output),
            2,
            0,
            44100,
            0,
            true,
            true
        )?);
        assert_eq!(fs::read(input)?, fs::read(output)?);
        Ok(())
    }
}
