use super::super::spectral as dsp;
use super::{
    checked, declip_filter, ffmpeg, levels, local_input, positive_duration, render_versions,
    wav_output, Render, Track, VersionKind,
};
use anyhow::{Context, Result};
use std::{fs, path::Path};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Strength {
    Light,
    Medium,
    Strong,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Cleanup {
    pub strength: Strength,
    pub declip: u8,
    pub rumble: u8,
    pub clicks: u8,
    pub hiss: u8,
    pub treble_cut: u8,
    pub metallic: u8,
    pub auto_mono: bool,
    pub hum: u8,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Settings {
    pub cleanup: Cleanup,
    pub clarity: u8,
    pub compression: u8,
    pub stereo: bool,
}

impl Settings {
    pub fn new(strength: Strength) -> Self {
        let (clicks, hiss, rumble, treble_cut) = match strength {
            Strength::Light => (25, 30, 0, 0),
            Strength::Medium => (50, 50, 10, 25),
            Strength::Strong => (75, 65, 20, 55),
        };
        Self {
            cleanup: Cleanup {
                strength,
                declip: 0,
                rumble,
                clicks,
                hiss,
                treble_cut,
                metallic: 0,
                auto_mono: strength == Strength::Strong,
                hum: 0,
            },
            clarity: 60,
            compression: 35,
            stereo: false,
        }
    }
}

fn filtered(input: &Path, output: &Path, filters: &[String]) -> Result<()> {
    let mut cmd = ffmpeg()?;
    cmd.arg("-i").arg(input).args(["-map", "0:a:0"]);
    if !filters.is_empty() {
        cmd.args(["-af", &filters.join(",")]);
    }
    wav_output(&mut cmd, output)
}

fn clean_filters(settings: Cleanup, sample_rate: usize) -> Vec<String> {
    let mut filters = Vec::new();
    if settings.declip > 0 {
        filters.push(declip_filter(settings.declip));
    }
    if settings.clicks > 0 {
        let threshold = 8.0 - 6.0 * f64::from(settings.clicks) / 100.0;
        let (window, burst) = if settings.strength == Strength::Strong {
            (18, 2)
        } else {
            (25, 0)
        };
        filters.push(format!(
            "adeclick=w={window}:o=75:t={threshold:.2}:b={burst}"
        ));
    }
    if settings.rumble > 0 {
        let cutoff = 15.0 + 30.0 * f64::from(settings.rumble) / 100.0;
        filters.push(format!("highpass=f={cutoff:.1}:p=2:b=4096"));
    }
    if settings.hum > 0 {
        for harmonic in 1..=3 {
            let f = usize::from(settings.hum) * harmonic;
            if f < sample_rate / 2 {
                filters.push(format!("equalizer=f={f}:t=q:w=20:g=-6:b=8192"));
            }
        }
    }
    filters
}

fn clean(
    work: &Path,
    original: &Path,
    output: &Path,
    settings: Settings,
    rate: usize,
    channels: usize,
    progress: &impl Fn(String),
) -> Result<bool> {
    let cleanup = settings.cleanup;
    let filters = clean_filters(cleanup, rate);
    let prefiltered = work.join("prefiltered.wav");
    let source = if filters.is_empty() {
        original
    } else {
        filtered(original, &prefiltered, &filters)?;
        &prefiltered
    };
    let detect_mono = channels == 2 && (cleanup.auto_mono || settings.stereo);
    let restore = cleanup.hiss > 0 || cleanup.metallic > 0 || (detect_mono && cleanup.auto_mono);
    let lowpass = (cleanup.treble_cut > 0).then(|| {
        let top = 12_000.0_f64.min(rate as f64 * 0.45);
        let cutoff = top * (1.0 - f64::from(cleanup.treble_cut) / 150.0);
        format!("lowpass=f={cutoff:.1}:p=2:b=4096")
    });
    let restored = work.join("music-restored.f32");
    let nearly_mono = if restore || detect_mono {
        progress("Analyse et restauration du signal musical…".into());
        let raw = work.join("music-input.f32");
        let mut cmd = ffmpeg()?;
        checked(
            cmd.arg("-i")
                .arg(source)
                .args(["-map", "0:a:0", "-f", "f32le"])
                .arg(&raw),
        )?;
        let nearly_mono = dsp::restore_music(
            &raw,
            restore.then_some(restored.as_path()),
            channels,
            cleanup.hiss,
            rate,
            cleanup.metallic,
            detect_mono,
            cleanup.auto_mono,
        )?;
        fs::remove_file(raw)?;
        nearly_mono
    } else {
        false
    };
    if restore {
        let mut cmd = ffmpeg()?;
        cmd.args([
            "-f",
            "f32le",
            "-ar",
            &rate.to_string(),
            "-ac",
            &channels.to_string(),
            "-i",
        ])
        .arg(&restored);
        if let Some(lowpass) = &lowpass {
            cmd.args(["-af", lowpass]);
        }
        wav_output(&mut cmd, output)?;
        fs::remove_file(restored)?;
    } else if let Some(lowpass) = lowpass {
        filtered(source, output, &[lowpass])?;
    } else {
        fs::copy(source, output)?;
    }
    if source == prefiltered {
        fs::remove_file(prefiltered)?;
    }
    Ok(nearly_mono)
}

fn modern_filters(
    settings: Settings,
    sample_rate: usize,
    channels: usize,
    nearly_mono: bool,
) -> Vec<String> {
    let mut filters = Vec::new();
    if settings.clarity > 0 {
        let amount = f64::from(settings.clarity) / 100.0;
        let strong = settings.cleanup.strength == Strength::Strong;
        let low_mid = if strong { 380 } else { 250 };
        let presence = 2800.min(sample_rate / 3);
        filters.push(format!(
            "equalizer=f={low_mid}:t=o:w=1.5:g={:.2}",
            -3.5 * amount
        ));
        filters.push(format!(
            "equalizer=f={presence}:t=o:w=1.4:g={:.2}",
            4.0 * amount
        ));
        if strong {
            filters.push(format!("equalizer=f=120:t=o:w=1.2:g={:.2}", 2.0 * amount));
            if sample_rate >= 16_000 {
                filters.push(format!(
                    "aexciter=freq=3000:amount={:.2}:drive=3",
                    1.1 * amount
                ));
            }
        } else {
            let shelf = 9500.min(sample_rate / 3);
            filters.push(format!(
                "highshelf=f={shelf}:t=q:w=0.7:g={:.2}",
                2.5 * amount
            ));
        }
    }
    if settings.stereo && (channels == 1 || nearly_mono) {
        let mix = if channels == 1 { "c0" } else { "0.5*c0+0.5*c1" };
        filters.push(format!("pan=stereo|c0={mix}|c1={mix}"));
        let upper = 2400.min(sample_rate / 3);
        for (channel, gain) in [("FL", 1.5), ("FR", -1.5)] {
            filters.push(format!("equalizer=f=650:t=o:w=1.5:g={gain}:c={channel}"));
            filters.push(format!(
                "equalizer=f={upper}:t=o:w=1.5:g={}:c={channel}",
                -gain
            ));
        }
    }
    if settings.compression > 0 {
        let amount = f64::from(settings.compression) / 100.0;
        let ratio = 1.0 + 2.0 * amount;
        let threshold = 0.20 - 0.12 * amount;
        filters.push(format!("acompressor=threshold={threshold:.3}:ratio={ratio:.2}:attack=24:release=180:knee=2.8:detection=rms:link=maximum"));
    }
    filters
}

fn safe_level(source: &Path, output: &Path) -> Result<()> {
    // A constant attenuation protects peaks without compressing the faithful mix.
    let gain = levels(source, None)?
        .peak
        .map_or(0.0, |peak| (-1.0 - peak).min(0.0));
    if gain < 0.0 {
        filtered(source, output, &[format!("volume={gain:.2}dB")])
    } else {
        fs::copy(source, output)?;
        Ok(())
    }
}

fn combine(a: &Path, b: &Path, gains: (f64, f64), output: &Path) -> Result<()> {
    let mut cmd = ffmpeg()?;
    cmd.arg("-i").arg(a).arg("-i").arg(b).args([
        "-filter_complex",
        &format!(
            "[0:a]volume={:.6}[a];[1:a]volume={:.6}[b];[a][b]amix=inputs=2:duration=first:normalize=0[out]",
            gains.0, gains.1
        ),
        "-map", "[out]",
    ]);
    wav_output(&mut cmd, output)
}

pub fn render(track: Track, settings: Settings, progress: impl Fn(String)) -> Result<Render> {
    let audio = track
        .audio
        .as_ref()
        .context("Ce fichier ne contient pas de piste musicale.")?;
    let rate = audio.sample_rate;
    let stamp = super::super::stamp(&track.path)?;
    let work = tempfile::Builder::new()
        .prefix("perfectsound-music-")
        .tempdir()?;
    let original = work.path().join("original.wav");
    let mut cmd = ffmpeg()?;
    local_input(&mut cmd, &track.path);
    cmd.args([
        "-map",
        &format!("0:{}", audio.index),
        "-ac",
        &audio.channels.to_string(),
    ]);
    wav_output(&mut cmd, &original)?;
    let length = positive_duration(&original)?;

    progress("Restauration fidèle de la musique…".into());
    let cleaned = work.path().join("cleaned.wav");
    let nearly_mono = clean(
        work.path(),
        &original,
        &cleaned,
        settings,
        rate,
        audio.channels,
        &progress,
    )?;
    // Subtract before master gain so the diagnostic contains only filter changes.
    let removed = work.path().join("removed.wav");
    combine(&original, &cleaned, (1.0, -1.0), &removed)?;
    let faithful = work.path().join("faithful.wav");
    safe_level(&cleaned, &faithful)?;
    fs::remove_file(cleaned)?;

    let mut versions = vec![(VersionKind::Faithful, faithful.clone())];
    progress("Création du rendu moderne…".into());
    let modern_pre = work.path().join("modern-pre.wav");
    filtered(
        &faithful,
        &modern_pre,
        &modern_filters(settings, rate, audio.channels, nearly_mono),
    )?;
    let stats = levels(&modern_pre, None)?;
    let gain = stats
        .loudness
        .map_or(0.0, |lufs| (-14.0 - lufs).clamp(-12.0, 6.0));
    let modern = work.path().join("modern.wav");
    filtered(
        &modern_pre,
        &modern,
        &[format!(
            "volume={gain:.2}dB,aresample={},alimiter=limit=0.84:attack=5:release=80:level=0:latency=1,aresample={rate}",
            rate.max(176_400)
        )],
    )?;
    fs::remove_file(modern_pre)?;
    versions.push((VersionKind::Modern, modern));
    versions.push((VersionKind::RemovedNoise, removed));
    render_versions(work, original, versions, length, stamp, &progress)
}

impl Default for Settings {
    fn default() -> Self {
        Self::new(Strength::Medium)
    }
}
