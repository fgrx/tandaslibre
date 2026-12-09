use super::{
    media::{
        self,
        music::{self, Strength},
        Track,
    },
    models,
};
use crate::i18n::Language;
use anyhow::{ensure, Context, Result};
use rustfft::{num_complex::Complex32, Fft, FftPlanner};
use std::{fs, path::PathBuf, sync::Arc};

pub const LEVELS: [Strength; 3] = [Strength::Light, Strength::Medium, Strength::Strong];

pub fn level_index(level: Strength) -> usize {
    match level {
        Strength::Light => 0,
        Strength::Medium => 1,
        Strength::Strong => 2,
    }
}

pub struct Analysis {
    pub findings: Vec<String>,
    pub music: [music::Settings; 3],
    pub music_recommended: Strength,
    pub used_models: bool,
    pub model_error: Option<String>,
    pub equalizer: [Option<EqualizerCorrection>; 3],
}

pub struct EqualizerCorrection {
    pub gain: i8,
    pub reason: &'static str,
}

const CLIP_SECONDS: f64 = 10.0;
const MAX_CLIPS: usize = 8;

fn excerpts(duration: f64) -> impl Iterator<Item = (f64, f64)> {
    let count = ((duration / CLIP_SECONDS).ceil() as usize).clamp(1, MAX_CLIPS);
    let length = (duration / count as f64).min(CLIP_SECONDS);
    (0..count).map(move |index| {
        let start = if count == 1 {
            (duration - length) / 2.0
        } else {
            (duration - length) * index as f64 / (count - 1) as f64
        };
        (start, length)
    })
}

pub fn analyze(
    track: &Track,
    use_models: bool,
    lang: Language,
    progress: impl Fn(String),
) -> Result<Analysis> {
    let audio = track
        .audio
        .as_ref()
        .context("Ce fichier ne contient pas de piste audio.")?;
    let temp = tempfile::tempdir()?;
    let mut measurements = Measurements::new(audio.sample_rate, audio.channels);
    let mut clips: Vec<PathBuf> = Vec::new();
    for (index, (start, duration)) in excerpts(track.duration).enumerate() {
        let output = temp.path().join(format!("{index}.f32"));
        let loudness = media::analysis_clip(track, start, duration, &output)?;
        let bytes = fs::read(&output)?;
        let samples: Vec<_> = bytes
            .chunks_exact(4)
            .map(|bytes| {
                let value = f32::from_le_bytes(bytes.try_into().unwrap());
                if value.is_finite() {
                    value
                } else {
                    0.0
                }
            })
            .collect();
        if !samples.is_empty() {
            measurements.add(&samples, loudness);
            clips.push(output);
        }
    }
    ensure!(
        !clips.is_empty(),
        "Aucun échantillon audio n’a pu être analysé."
    );
    let (indices, model_error) = if use_models {
        progress("Diagnostic par les modèles locaux…".into());
        match models::analyze(audio.sample_rate, audio.channels, &clips) {
            Ok(indices) => (Some(indices), None),
            Err(error) => (None, Some(format!("{error:#}"))),
        }
    } else {
        (None, None)
    };
    Ok(measurements.report(indices.as_deref(), model_error, lang))
}

struct Spectrum {
    resonances: [f32; super::spectral::RESONANCES.len()],
    mid_resonance: f32,
    rms: f32,
    sub_power: f32,
    bass_power: f32,
    treble_power: f32,
    total_power: f32,
    hum: [bool; 2],
    cutoff: f32,
}

struct Background {
    floor: f32,
    gap: f32,
    stable: bool,
}

struct Measurements {
    rate: usize,
    channels: usize,
    fft: Arc<dyn Fft<f32>>,
    window: Vec<f32>,
    spectra: Vec<Spectrum>,
    backgrounds: Vec<Background>,
    loudness: Vec<f32>,
    samples: usize,
    clipped: usize,
    clicks: usize,
    stereo_power: f64,
    stereo_difference: f64,
}

impl Measurements {
    fn new(rate: usize, channels: usize) -> Self {
        let size = (rate / 3).clamp(1024, 262144).next_power_of_two();
        Self {
            rate,
            channels,
            window: hann(size),
            fft: FftPlanner::new().plan_fft_forward(size),
            spectra: Vec::new(),
            backgrounds: Vec::new(),
            loudness: Vec::new(),
            samples: 0,
            clipped: 0,
            clicks: 0,
            stereo_power: 0.0,
            stereo_difference: 0.0,
        }
    }

    fn add(&mut self, samples: &[f32], loudness: Vec<f32>) {
        self.samples += samples.len();
        self.loudness.extend(loudness);
        if let Some(background) = background(samples, self.rate, self.channels) {
            self.backgrounds.push(background);
        }
        if self.channels == 2 {
            for frame in samples.chunks_exact(2) {
                let (left, right) = (f64::from(frame[0]), f64::from(frame[1]));
                self.stereo_power += left * left + right * right;
                self.stereo_difference += (left - right).powi(2);
            }
        }
        for channel in 0..self.channels {
            let samples: Vec<_> = samples
                .iter()
                .skip(channel)
                .step_by(self.channels)
                .copied()
                .collect();
            self.clipped += clipped_samples(&samples);
            self.clicks += impulses(&samples, self.rate);
        }
        let frames = samples.len() / self.channels;
        let size = self.window.len();
        let mut bins = vec![Complex32::default(); size];
        let mut scratch = vec![Complex32::default(); self.fft.get_inplace_scratch_len()];
        let mut powers = vec![0.0; size / 2 + 1];
        for start in (0..frames).step_by(size / 2) {
            let length = (frames - start).min(size);
            if length < size / 2 {
                break;
            }
            let mut energy = 0.0;
            powers.fill(0.0);
            for channel in 0..self.channels {
                bins.fill(Complex32::default());
                for (i, bin) in bins[..length].iter_mut().enumerate() {
                    let value = samples[(start + i) * self.channels + channel];
                    energy += value * value;
                    bin.re = value * self.window[i];
                }
                self.fft.process_with_scratch(&mut bins, &mut scratch);
                for (power, bin) in powers.iter_mut().zip(&bins) {
                    *power += bin.norm_sqr();
                }
            }
            let rms = (energy / (length * self.channels) as f32).sqrt();
            if rms > 0.0001 {
                self.spectra
                    .push(spectrum(&powers, self.rate as f32 / size as f32, rms));
            }
            if start + length == frames {
                break;
            }
        }
    }

    fn report(
        mut self,
        indices: Option<&[models::Indices]>,
        model_error: Option<String>,
        lang: Language,
    ) -> Analysis {
        let mut findings = Vec::new();
        if indices.is_some_and(|clips| {
            clips
                .iter()
                .filter(|c| c.speech_si_sdr.is_some_and(|v| v < 10.))
                .count()
                >= 2
        }) {
            findings.push(
                lang.tr(
                    "Reduced speech clarity on several excerpts (SQUIM).",
                    "Intelligibilité réduite sur plusieurs passages parlés (SQUIM).",
                    "Claridad reducida en varios fragmentos hablados (SQUIM).",
                )
                .into(),
            );
        }
        let evidence = |select: fn(&models::Indices) -> f32| {
            indices
                .into_iter()
                .flatten()
                .map(select)
                .fold(0.0, f32::max)
        };
        let percent = 100.0 * self.clipped as f32 / self.samples.max(1) as f32;
        let declip = if self.clipped >= 6 {
            let severity = (22.0 + 26.0 * percent.sqrt()).min(90.0) as u8;
            findings.push(format!(
                "{} : {}",
                lang.tr("Clipped peaks", "Pics écrêtés", "Picos recortados"),
                format!("{percent:.3} %")
            ));
            severity
        } else {
            if evidence(|i| i.distortion) >= 0.45 {
                findings.push(
                    lang.tr(
                        "Possible distortion",
                        "Distorsion possible",
                        "Posible distorsión",
                    )
                    .into(),
                );
            }
            0
        };
        let seconds = self.samples as f32 / (self.rate * self.channels) as f32;
        let clicks_per_second = self.clicks as f32 / (seconds * self.channels as f32).max(0.1);
        let clicks = if clicks_per_second >= 0.15 && self.clicks >= 2 {
            let score = (20.0 + 24.0 * clicks_per_second.sqrt()).min(92.0) as u8;
            findings.push(format!(
                "{} : {}",
                lang.tr(
                    "Clicks per second",
                    "Craquements par seconde",
                    "Chasquidos por segundo"
                ),
                format!("{clicks_per_second:.1}")
            ));
            score
        } else if evidence(|i| i.crackle) >= 0.45 {
            findings.push(
                lang.tr(
                    "Possible clicks (AI)",
                    "Craquements possibles (IA)",
                    "Posibles chasquidos (IA)",
                )
                .into(),
            );
            25
        } else {
            0
        };

        self.spectra
            .sort_unstable_by(|a, b| a.rms.total_cmp(&b.rms));
        let count = self.spectra.len();
        let quiet = &self.spectra[..count.div_ceil(5)];
        let active = &self.spectra[count / 2..];
        let share = |frames: &[Spectrum], predicate: fn(&Spectrum) -> bool| {
            frames.iter().filter(|frame| predicate(frame)).count() as f32
                / frames.len().max(1) as f32
        };
        let noise_evidence = evidence(|i| i.noise);
        let mut stable: Vec<_> = self.backgrounds.iter().filter(|bed| bed.stable).collect();
        stable.sort_unstable_by(|a, b| a.floor.total_cmp(&b.floor));
        let quiet_background = !self.backgrounds.is_empty()
            && self
                .backgrounds
                .iter()
                .filter(|bed| bed.floor < -65.0)
                .count()
                * 2
                > self.backgrounds.len();
        let noise = match stable
            .get(stable.len() / 2)
            .filter(|_| stable.len() * 2 >= self.backgrounds.len())
        {
            Some(bed) => {
                let score = (32.0 + (23.0 - bed.gap) * 1.1 + (bed.floor + 50.0) * 0.5)
                    .clamp(16.0, 68.0) as u8;
                findings.push(format!(
                    "{} : {}",
                    lang.tr("Background noise", "Bruit de fond", "Ruido de fondo"),
                    format!("{:.0} dBFS RMS", bed.floor)
                ));
                score
            }
            _ if noise_evidence >= 0.45 => {
                findings.push(
                    lang.tr(
                        "Possible noise (AI)",
                        "Bruit possible (IA)",
                        "Posible ruido (IA)",
                    )
                    .into(),
                );
                24
            }
            _ => 0,
        };
        let hum_shares = [share(quiet, |f| f.hum[0]), share(quiet, |f| f.hum[1])];
        let hum_index = usize::from(hum_shares[1] > hum_shares[0]);
        let hum = if quiet.len() >= 2
            && hum_shares[hum_index] >= 0.6
            && (hum_shares[1 - hum_index] < 0.4 || evidence(|i| i.hum) > 0.4)
        {
            let frequency = [50, 60][hum_index];
            findings.push(format!(
                "{} : {}",
                lang.tr(
                    "Electrical hum",
                    "Ronflement électrique",
                    "Zumbido eléctrico"
                ),
                format!("{frequency} Hz")
            ));
            frequency
        } else {
            0
        };
        let sub_average = |frames: &[Spectrum]| {
            frames.iter().map(|frame| frame.sub_power).sum::<f32>() / frames.len().max(1) as f32
        };
        let sub_share = share(quiet, |f| {
            f.sub_power > 0.15 * f.bass_power && f.sub_power > 0.015 * f.total_power
        });
        let rumble = if quiet.len() >= 3
            && sub_share >= 0.25
            && sub_average(quiet) >= 0.22 * sub_average(active)
        {
            findings.push(
                lang.tr(
                    "Persistent rumble below 40 Hz",
                    "Grondement persistant sous 40 Hz",
                    "Retumbo persistente por debajo de 40 Hz",
                )
                .into(),
            );
            (40.0 + 55.0 * sub_share) as u8
        } else {
            0
        };
        let mut cutoffs: Vec<_> = active.iter().map(|f| f.cutoff).collect();
        cutoffs.sort_unstable_by(f32::total_cmp);
        let cutoff = cutoffs.get(cutoffs.len() * 9 / 10).copied().unwrap_or(0.0);
        let limited_band = active.len() >= 6 && (1200.0..8000.0).contains(&cutoff);
        if limited_band {
            findings.push(format!(
                "{} : {}",
                lang.tr(
                    "Limited bandwidth",
                    "Bande passante limitée",
                    "Ancho de banda limitado"
                ),
                format!("{:.1} kHz", cutoff / 1000.)
            ));
        }
        let mono = self.stereo_power > 1e-8 && self.stereo_difference / self.stereo_power < 0.015;
        if mono {
            findings.push(
                lang.tr(
                    "Nearly identical channels",
                    "Canaux presque identiques",
                    "Canales casi idénticos",
                )
                .into(),
            );
        }
        self.loudness.sort_unstable_by(f32::total_cmp);
        let dynamics = self.loudness.last().and_then(|peak| {
            let active =
                &self.loudness[self.loudness.partition_point(|value| *value < peak - 25.0)..];
            (active.len() >= 10).then(|| active[active.len() * 9 / 10] - active[active.len() / 10])
        });
        let leveling = if let Some(dynamics) = dynamics.filter(|dynamics| *dynamics > 10.0) {
            findings.push(format!(
                "{} : {}",
                lang.tr("Level variation", "Écarts de niveau", "Variación de nivel"),
                format!("{dynamics:.0} LU")
            ));
            ((dynamics - 8.0) * 6.0).min(85.0) as u8
        } else {
            0
        };

        let mut metallic = 0;
        if active.len() >= 8 {
            let (band, hits) = (0..super::spectral::RESONANCES.len())
                .map(|band| {
                    (
                        band,
                        active.iter().filter(|f| f.resonances[band] > 0.6).count(),
                    )
                })
                .max_by_key(|&(_, hits)| hits)
                .unwrap();
            if hits * 2 >= active.len() {
                findings.push(format!(
                    "{} : {}",
                    lang.tr(
                        "Recurring metallic resonance",
                        "Résonance métallique récurrente",
                        "Resonancia metálica recurrente"
                    ),
                    format!("{:.1} kHz", super::spectral::RESONANCES[band] / 1000.)
                ));
                metallic = (50 * hits / active.len()) as u8;
            }
        }
        let music = LEVELS.map(|level| {
            let adapt = |base, severity, clean| adapt_preset(level, base, severity, clean);
            let mut settings = music::Settings::new(level);
            settings.cleanup.declip = scale(level, declip);
            settings.cleanup.metallic = scale(level, metallic);
            settings.cleanup.clicks = adapt(settings.cleanup.clicks, clicks, quiet_background);
            settings.cleanup.hiss = adapt(settings.cleanup.hiss, noise, quiet_background);
            settings.cleanup.rumble = adapt(settings.cleanup.rumble, rumble, false);
            if limited_band {
                settings.cleanup.treble_cut = 0;
                settings.clarity = adapt(settings.clarity, 0, true);
            }
            settings.cleanup.auto_mono = mono;
            settings.cleanup.hum = hum;
            settings.compression = adapt(
                settings.compression,
                leveling / 3,
                dynamics.is_some_and(|d| d < 7.0),
            );
            settings
        });
        let music_recommended = if limited_band && rumble > 0 && noise > 0 {
            Strength::Strong
        } else {
            recommend([declip, noise, clicks, rumble, leveling / 2, 0])
        };
        let mut equalizer = [None, None, None];
        if indices.is_some() {
            // These are broad playback filters. Only suggest small cuts for
            // persistent evidence in their passbands; don't try to restore
            // missing frequencies or correct isolated clicks with EQ.
            equalizer[0] = if rumble > 0 {
                Some(EqualizerCorrection {
                    gain: if rumble >= 70 { -3 } else { -2 },
                    reason: lang.tr(
                        "Persistent rumble",
                        "Grondement persistant",
                        "Retumbo persistente",
                    ),
                })
            } else if hum != 0 && evidence(|i| i.hum) >= 0.45 {
                Some(EqualizerCorrection {
                    gain: -2,
                    reason: lang.tr("Electrical hum", "Ronflement électrique", "Zumbido eléctrico"),
                })
            } else {
                None
            };
            equalizer[1] = (active.len() >= 8 && share(active, |f| f.mid_resonance > 0.6) >= 0.7)
                .then(|| EqualizerCorrection {
                    gain: -2,
                    reason: lang.tr(
                        "Recurring resonance around 1 kHz",
                        "Résonance récurrente autour de 1 kHz",
                        "Resonancia recurrente alrededor de 1 kHz",
                    ),
                });
            let mean_treble = |frames: &[Spectrum]| {
                frames.iter().map(|f| f.treble_power).sum::<f32>() / frames.len().max(1) as f32
            };
            equalizer[2] = (noise_evidence >= 0.45
                && noise >= 28
                && cutoff >= 8000.0
                && quiet.len() >= 6
                && share(quiet, |f| f.treble_power > 0.18 * f.total_power) >= 0.6
                && mean_treble(quiet) >= 0.25 * mean_treble(active))
                .then(|| EqualizerCorrection {
                    gain: -2,
                    reason: lang.tr(
                        "Persistent high-frequency noise",
                        "Bruit persistant dans les aigus",
                        "Ruido persistente en los agudos",
                    ),
                });
        }
        Analysis {
            findings,
            music,
            music_recommended,
            used_models: indices.is_some(),
            model_error,
            equalizer,
        }
    }
}

fn adapt_preset(level: Strength, base: u8, severity: u8, clean: bool) -> u8 {
    if severity > 0 {
        let headroom = f32::from(100 - base);
        let intensity = f32::from(scale(level, severity)) / 100.0;
        base + (headroom * intensity * 0.7).round() as u8
    } else if clean {
        (f32::from(base) * 0.7).round() as u8
    } else {
        base
    }
}

fn scale(level: Strength, value: u8) -> u8 {
    let factor = [0.5, 0.8, 1.1][level_index(level)];
    (f32::from(value) * factor).round().min(100.0) as u8
}

fn recommend(severities: [u8; 6]) -> Strength {
    match severities.into_iter().max().unwrap_or(0) {
        0..=34 => Strength::Light,
        35..=74 => Strength::Medium,
        _ => Strength::Strong,
    }
}

fn clipped_samples(samples: &[f32]) -> usize {
    let mut clipped = 0;
    let mut start = 0;
    while start < samples.len() {
        let peak = samples[start];
        let mut end = start + 1;
        if peak.abs() >= 0.97 {
            while end < samples.len() && (samples[end] - peak).abs() <= 0.001 {
                end += 1;
            }
            if end - start >= 3
                && start > 0
                && end < samples.len()
                && samples[start - 1].abs() < peak.abs()
                && samples[end].abs() < peak.abs()
            {
                clipped += end - start;
            }
        }
        start = end;
    }
    clipped
}

fn impulses(samples: &[f32], rate: usize) -> usize {
    let tail = (rate / 8000).max(2);
    let mut local = 0.0_f32;
    let mut count = 0;
    let mut next = 0;
    for (index, window) in samples.windows(2 * tail + 1).enumerate() {
        let value = window[tail].abs();
        let baseline = local;
        local += (value - local) * (100.0 / rate as f32).min(1.0);
        if index >= next
            && value > (baseline * 8.0).max(0.025)
            && window[tail - 1].abs().max(window[tail + 1].abs()) < value * 0.35
            && window[0].abs().max(window[2 * tail].abs()) < value * 0.25
        {
            count += 1;
            next = index + rate / 100;
        }
    }
    count
}

// Find delays recurring in independent windows, after excluding bass and
// rumble. A prominent peak must stand out from other periodic repetitions.
fn hann(size: usize) -> Vec<f32> {
    (0..size)
        .map(|index| 0.5 - 0.5 * (std::f32::consts::TAU * index as f32 / size as f32).cos())
        .collect()
}

fn background(samples: &[f32], rate: usize, channels: usize) -> Option<Background> {
    // Short windows isolate pauses that disappear in the long FFT used for
    // rumble. Include digital silence in the level percentiles.
    let size = (rate / 24).clamp(128, 32768).next_power_of_two();
    let mut frames: Vec<_> = samples
        .chunks_exact(size * channels)
        .map(|samples| {
            let energy = samples.iter().map(|sample| sample * sample).sum::<f32>();
            let level = 10.0 * (energy / samples.len() as f32).max(1e-14).log10();
            (level, samples)
        })
        .collect();
    if frames.len() < 12 {
        return None;
    }
    frames.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
    let at = |percent: usize| frames[frames.len() * percent / 100].0;
    let floor = at(10);
    let gap = at(75) - floor;
    let mut result = Background {
        floor,
        gap,
        stable: false,
    };
    if !(-65.0..=-18.0).contains(&floor) || gap < 8.0 || at(20) - floor > 12.0 {
        return Some(result);
    }
    let hz_per_bin = rate as f32 / size as f32;
    let first = (250.0 / hz_per_bin).ceil() as usize;
    let end = ((6000.0 / hz_per_bin).ceil() as usize).min(size / 2 + 1);
    if end <= first + 5 {
        return Some(result);
    }
    // Reject a persistent tone, not a colored floor: only veto energy
    // concentrated in a handful of frequencies across the quiet windows.
    let window = hann(size);
    let fft = FftPlanner::new().plan_fft_forward(size);
    let mut bins = vec![Complex32::default(); size];
    let mut scratch = vec![Complex32::default(); fft.get_inplace_scratch_len()];
    let mut power = vec![0.0; end - first];
    for &(_, frame) in &frames[frames.len() / 20..frames.len().div_ceil(5)] {
        for channel in 0..channels {
            for (index, (bin, gain)) in bins.iter_mut().zip(&window).enumerate() {
                *bin = Complex32::new(frame[index * channels + channel] * gain, 0.0);
            }
            fft.process_with_scratch(&mut bins, &mut scratch);
            for (sum, bin) in power.iter_mut().zip(&bins[first..end]) {
                *sum += bin.norm_sqr();
            }
        }
    }
    let total = power.iter().sum::<f32>();
    power.select_nth_unstable_by(5, |a, b| b.total_cmp(a));
    result.stable = total > 1e-12 && power[..5].iter().sum::<f32>() < 0.55 * total;
    Some(result)
}

fn spectrum(powers: &[f32], hz_per_bin: f32, rms: f32) -> Spectrum {
    let band = |low: f32, high: f32| {
        let start = ((low / hz_per_bin).ceil() as usize).min(powers.len());
        let end = ((high / hz_per_bin).ceil() as usize).min(powers.len());
        &powers[start..end]
    };
    let energy = |low, high| band(low, high).iter().sum::<f32>();
    let total = energy(10.0, f32::INFINITY).max(1e-20);
    let hum = [50.0_f32, 60.0].map(|hz| {
        let peak = energy(hz - 4.0, hz + 4.1);
        let neighbors = energy(hz - 9.0, hz - 4.0) + energy(hz + 4.1, hz + 9.0);
        let harmonic = energy(2.0 * hz - 4.0, 2.0 * hz + 4.1);
        peak > 5.0 * neighbors
            && (peak > 0.22 * total || (peak > 0.018 * total && harmonic > 0.003 * total))
    });
    let band_mean = |low| {
        let values = band(low, low + 400.0);
        values.iter().sum::<f32>() / values.len().max(1) as f32
    };
    let reference = (1..=5)
        .map(|index| band_mean(400.0 * index as f32))
        .fold(0.0, f32::max);
    // Require neighboring bands above the relative floor so isolated
    // whistles or codec artifacts do not masquerade as usable bandwidth.
    let detectable = |index| band_mean(400.0 * index as f32) > reference * 1e-4;
    let max_band = (hz_per_bin * (powers.len() - 1) as f32 / 400.0) as usize;
    let cutoff = (2..max_band.min(40))
        .rev()
        .find(|&index| detectable(index) && detectable(index - 1))
        .map_or(0.0, |index| 400.0 * (index + 1) as f32);
    Spectrum {
        resonances: super::spectral::resonance_scores(powers, hz_per_bin),
        mid_resonance: super::spectral::resonance_score(powers, total, hz_per_bin, 1000.0),
        rms,
        hum,
        cutoff,
        sub_power: energy(12.0, 40.0),
        bass_power: energy(40.0, 200.0),
        treble_power: energy(4500.0, f32::INFINITY),
        total_power: total,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn equalizer_cuts_electrical_hum_when_signal_and_model_agree() {
        let rate = 8000;
        let samples: Vec<_> = (0..rate * 8)
            .map(|index| {
                let phase = std::f32::consts::TAU * index as f32 / rate as f32;
                let hum = 0.02 * (50.0 * phase).sin();
                if index < rate * 2 {
                    hum
                } else {
                    hum + 0.12 * (440.0 * phase).sin()
                }
            })
            .collect();
        let report = |indices: Option<&[models::Indices]>| {
            let mut measurements = Measurements::new(rate, 1);
            measurements.add(&samples, Vec::new());
            measurements.report(indices, None, Language::English)
        };
        assert!(report(None).equalizer.iter().all(Option::is_none));
        assert!(report(Some(&[models::Indices::default()]))
            .equalizer
            .iter()
            .all(Option::is_none));
        let with_hum = report(Some(&[models::Indices {
            hum: 0.6,
            ..Default::default()
        }]));
        assert_eq!(with_hum.equalizer[0].as_ref().unwrap().gain, -2);
        assert!(with_hum.equalizer[1..].iter().all(Option::is_none));
    }
}
