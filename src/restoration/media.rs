use anyhow::{bail, ensure, Context, Result};
use serde::Deserialize;
use std::{
    fs,
    io::{BufReader, Read},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};
use tempfile::TempDir;
pub mod music;
const FORMATS: &str = "wav,mp3,mov,aac,flac,aiff,ogg,matroska,webm,avi";
const WAVE_POINTS: usize = 96;
const SAMPLE_RATE: usize = 48_000;

#[derive(Clone)]
pub struct Track {
    pub path: PathBuf,
    pub duration: f64,
    pub audio: Option<Audio>,
}

#[derive(Clone)]
pub struct Audio {
    index: usize,
    pub codec: String,
    analysis_offset: f64,
    pub(crate) channels: usize,
    pub(crate) sample_rate: usize,
}

pub struct Render {
    pub work: TempDir,
    pub versions: Vec<Version>,
    pub stamp: (u64, std::time::SystemTime),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum VersionKind {
    Original,
    Faithful,
    Modern,
    RemovedNoise,
}

pub struct Version {
    pub kind: VersionKind,
    pub preview: PathBuf,
    pub wave: Vec<f32>,
    pub duration: f64,
    pub loudness: Option<f64>,
    pub master: Option<PathBuf>,
    pub mp3: Option<PathBuf>,
    pub replacement: Option<PathBuf>,
}

#[derive(Deserialize)]
struct Probe {
    streams: Vec<Stream>,
    format: Format,
}

#[derive(Deserialize)]
struct Stream {
    index: usize,
    codec_type: Option<String>,
    codec_name: Option<String>,
    channels: Option<usize>,
    sample_rate: Option<String>,
    start_time: Option<String>,
    duration: Option<String>,
}

#[derive(Deserialize)]
struct Format {
    duration: Option<String>,
    start_time: Option<String>,
}

fn number(value: Option<&str>) -> Option<f64> {
    value?.parse::<f64>().ok().filter(|v| v.is_finite())
}

fn tool(name: &str) -> Result<Command> {
    let variable = format!("PERFECTSOUND_{}", name.to_uppercase());
    if let Some(path) = std::env::var_os(variable) {
        return Ok(Command::new(path));
    }
    let bundled = std::env::current_exe()?.with_file_name(name);
    for path in [
        bundled,
        Path::new("/opt/homebrew/bin").join(name),
        Path::new("/usr/local/bin").join(name),
    ] {
        if path.is_file() {
            return Ok(Command::new(path));
        }
    }
    Ok(Command::new(name))
}

pub(super) fn ffmpeg() -> Result<Command> {
    let mut cmd = tool("ffmpeg")?;
    cmd.args([
        "-nostdin",
        "-hide_banner",
        "-nostats",
        "-loglevel",
        "error",
        "-y",
    ]);
    Ok(cmd)
}

pub(super) fn checked(cmd: &mut Command) -> Result<std::process::Output> {
    let result = cmd.output().with_context(|| {
        format!(
            "Impossible de lancer {}. Installe FFmpeg avec « brew install ffmpeg ».",
            cmd.get_program().to_string_lossy()
        )
    })?;
    if !result.status.success() {
        let detail = String::from_utf8_lossy(&result.stderr);
        let message = detail
            .lines()
            .rev()
            .take(4)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect::<Vec<_>>()
            .join("\n");
        bail!(
            "FFmpeg : {}",
            if message.is_empty() {
                result.status.to_string()
            } else {
                message
            }
        );
    }
    Ok(result)
}

fn local_input(cmd: &mut Command, path: &Path) {
    cmd.args(["-protocol_whitelist", "file", "-format_whitelist", FORMATS])
        .arg("-i")
        .arg(path);
}

pub fn inspect(path: &Path) -> Result<Track> {
    let path = path
        .canonicalize()
        .with_context(|| format!("Fichier introuvable : {}", path.display()))?;
    ensure!(path.is_file(), "Sélectionne un fichier audio ou vidéo.");
    let mut cmd = tool("ffprobe")?;
    cmd.args([
        "-v",
        "error",
        "-show_format",
        "-show_streams",
        "-of",
        "json",
    ]);
    local_input(&mut cmd, &path);
    let probe: Probe = serde_json::from_slice(&checked(&mut cmd)?.stdout)?;
    let container_start = number(probe.format.start_time.as_deref()).unwrap_or(0.0);
    let container_duration = number(probe.format.duration.as_deref());
    let audio_stream = probe
        .streams
        .iter()
        .find(|s| s.codec_type.as_deref() == Some("audio"));
    let stream_start =
        |stream: &Stream| number(stream.start_time.as_deref()).unwrap_or(container_start);
    let stream_duration = |stream: &Stream| {
        number(stream.duration.as_deref())
            .or_else(|| {
                container_duration.map(|duration| duration + container_start - stream_start(stream))
            })
            .filter(|&duration| duration > 0.0)
    };
    let audio = audio_stream.map(|s| Audio {
        index: s.index,
        codec: s.codec_name.clone().unwrap_or_default(),
        analysis_offset: (stream_start(s) - container_start).max(0.0),
        channels: s.channels.unwrap_or(1),
        sample_rate: s
            .sample_rate
            .as_deref()
            .and_then(|rate| rate.parse::<usize>().ok())
            .filter(|&rate| rate > 0)
            .unwrap_or(SAMPLE_RATE),
    });
    let duration = audio_stream
        .and_then(stream_duration)
        .filter(|v| *v > 0.)
        .context("Missing audio duration")?;
    ensure!(
        audio.as_ref().is_some_and(
            |a| (1..=32).contains(&a.channels) && (1000..=768000).contains(&a.sample_rate)
        ),
        "Unsupported audio layout"
    );
    Ok(Track {
        path,
        duration,
        audio,
    })
}
pub(crate) fn analysis_clip(
    track: &Track,
    start: f64,
    duration: f64,
    output: &Path,
) -> Result<Vec<f32>> {
    let audio = track
        .audio
        .as_ref()
        .context("Ce fichier ne contient pas de piste audio.")?;
    let mut cmd = ffmpeg()?;
    cmd.args(["-ss", &format!("{:.9}", start + audio.analysis_offset)]);
    local_input(&mut cmd, &track.path);
    let limit = format!("{duration:.9}");
    let stream = format!("0:{}", audio.index);
    // Measure loudness separately from the native-rate samples used to find clipping.
    let meter = format!(
        "atrim=duration={limit},ebur128=metadata=1,ametadata=print:key=lavfi.r128.M:file='pipe\\:1'"
    );
    let result = checked(
        cmd.args([
            "-map",
            &stream,
            "-t",
            &limit,
            "-ac",
            &audio.channels.to_string(),
            "-c:a",
            "pcm_f32le",
            "-f",
            "f32le",
        ])
        .arg(output)
        .args([
            "-map", &stream, "-t", &limit, "-af", &meter, "-f", "null", "-",
        ]),
    )?;
    Ok(String::from_utf8_lossy(&result.stdout)
        .lines()
        .filter_map(|line| line.strip_prefix("lavfi.r128.M=")?.parse::<f32>().ok())
        .filter(|value| value.is_finite() && *value > -69.0)
        .collect())
}

fn waveform(path: &Path, stream: usize, duration: f64) -> Result<Vec<f32>> {
    const RATE: usize = 4000;
    let mut cmd = ffmpeg()?;
    local_input(&mut cmd, path);
    cmd.args([
        "-map",
        &format!("0:{stream}"),
        "-ac",
        "1",
        "-ar",
        &RATE.to_string(),
        "-f",
        "s16le",
        "pipe:1",
    ]);
    let mut child = cmd.stdout(Stdio::piped()).stderr(Stdio::null()).spawn()?;
    let mut reader = BufReader::new(child.stdout.take().unwrap());
    let mut samples: usize = 0;
    let mut wave = vec![0.0_f32; WAVE_POINTS];
    let read = (|| -> Result<()> {
        let mut bytes = [0; 8192];
        loop {
            // Read full PCM packets unless the decoder has reached EOF.
            let count = read_block(&mut reader, &mut bytes)?;
            if count == 0 {
                break;
            }
            for sample in bytes[..count].as_chunks::<2>().0 {
                let bucket =
                    ((samples as f64 / (duration * RATE as f64)) * WAVE_POINTS as f64) as usize;
                let bucket = bucket.min(WAVE_POINTS - 1);
                let amplitude = f32::from(i16::from_le_bytes(*sample)).abs() / 32768.0;
                wave[bucket] = wave[bucket].max(amplitude);
                samples += 1;
            }
        }
        Ok(())
    })();
    drop(reader);
    let status = child.wait()?;
    read?;
    ensure!(
        status.success() && samples > 0,
        "La piste audio est vide ou illisible."
    );
    Ok(wave)
}

fn read_block(reader: &mut impl Read, buffer: &mut [u8]) -> std::io::Result<usize> {
    let mut filled = 0;
    while filled < buffer.len() {
        match reader.read(&mut buffer[filled..]) {
            Ok(0) => break,
            Ok(count) => filled += count,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        }
    }
    Ok(filled)
}

fn wav_output(cmd: &mut Command, output: &Path) -> Result<()> {
    checked(
        cmd.args(["-c:a", "pcm_f32le", "-rf64", "auto", "-f", "wav"])
            .arg(output),
    )?;
    Ok(())
}

fn declip_filter(strength: u8) -> String {
    let threshold = 18.0 - 13.0 * f64::from(strength) / 100.0;
    format!("adeclip=t={threshold:.2}")
}

struct Levels {
    loudness: Option<f64>,
    peak: Option<f64>,
}

fn levels(path: &Path, duration: Option<f64>) -> Result<Levels> {
    let mut cmd = ffmpeg()?;
    cmd.args(["-loglevel", "info", "-i"]).arg(path);
    if let Some(duration) = duration {
        // Trim before the loudness filter so an off-screen tail does not affect the A/B level.
        cmd.args([
            "-af",
            &format!(
                "atrim=duration={duration:.9},loudnorm=I=-16:TP=-1.5:LRA=11:print_format=json"
            ),
        ]);
    } else {
        cmd.args(["-af", "loudnorm=I=-16:TP=-1.5:LRA=11:print_format=json"]);
    }
    let result = checked(cmd.args(["-f", "null", "-"]))?;
    let log = String::from_utf8_lossy(&result.stderr);
    let start = log
        .rfind('{')
        .context("Mesure du niveau sonore indisponible")?;
    let end = log[start..]
        .find('}')
        .context("Mesure du niveau sonore incomplète")?
        + start;
    let values: serde_json::Value = serde_json::from_str(&log[start..=end])?;
    Ok(Levels {
        loudness: number(values["input_i"].as_str()),
        peak: number(values["input_tp"].as_str()),
    })
}

fn positive_duration(path: &Path) -> Result<f64> {
    let mut cmd = tool("ffprobe")?;
    cmd.args([
        "-v",
        "error",
        "-show_entries",
        "format=duration",
        "-of",
        "csv=p=0",
        "-i",
    ])
    .arg(path);
    let data = checked(&mut cmd)?;
    number(Some(String::from_utf8_lossy(&data.stdout).trim()))
        .filter(|&seconds| seconds > 0.0)
        .context("Le montage ne contient plus de son après le décalage des pistes.")
}

fn render_versions(
    work: TempDir,
    original: PathBuf,
    masters: Vec<(VersionKind, PathBuf)>,
    duration: f64,
    stamp: (u64, std::time::SystemTime),
    progress: &impl Fn(String),
) -> Result<Render> {
    progress("Mesure du volume et encodage des aperçus…".into());
    let mut inputs = vec![(VersionKind::Original, original)];
    inputs.extend(masters);
    let master_levels: Vec<_> = inputs
        .iter()
        .map(|(_, path)| levels(path, None))
        .collect::<Result<_>>()?;
    let comparison_levels: Vec<_> = master_levels.iter().map(|stats| stats.loudness).collect();
    let target = inputs
        .iter()
        .zip(&comparison_levels)
        .filter_map(|((kind, _), &value)| {
            if *kind == VersionKind::RemovedNoise {
                None
            } else {
                value
            }
        })
        .reduce(f64::min);
    let mut gains: Vec<_> = inputs
        .iter()
        .enumerate()
        .map(|(i, (kind, _))| {
            let level = if *kind == VersionKind::RemovedNoise {
                comparison_levels[0]
            } else {
                comparison_levels[i]
            };
            target
                .zip(level)
                .map_or(0.0, |(target, level)| target - level)
        })
        .collect();
    {
        // Keep the relative A/B levels (including the residual) without running
        // any of the previews through a second compressor or limiter.
        let headroom = inputs
            .iter()
            .zip(master_levels.iter().zip(&gains))
            .filter_map(|(_, (stats, gain))| stats.peak.map(|peak| -1.0 - peak - gain))
            .fold(0.0, f64::min);
        for gain in &mut gains {
            *gain += headroom;
        }
    }
    let mut versions = Vec::new();
    for (i, (kind, path)) in inputs.into_iter().enumerate() {
        let preview = work.path().join(format!("preview-{i}.wav"));
        let mut cmd = ffmpeg()?;
        checked(
            cmd.arg("-i")
                .arg(&path)
                .args([
                    "-af",
                    &format!("volume={:.6}dB", gains[i]),
                    "-c:a",
                    "pcm_s24le",
                ])
                .arg(&preview),
        )?;
        let wave = waveform(&preview, 0, duration)?;
        let master = if matches!(kind, VersionKind::Original | VersionKind::RemovedNoise) {
            fs::remove_file(path)?;
            None
        } else {
            Some(path)
        };
        versions.push(Version {
            kind,

            preview,
            wave,
            duration,
            loudness: master_levels[i].loudness,
            master,
            mp3: None,
            replacement: None,
        });
    }
    Ok(Render {
        work,
        versions,
        stamp,
    })
}
