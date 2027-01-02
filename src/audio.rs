use crate::{
    catalog::{self, PlaybackMode, Settings},
    diagnostics,
    equalizer::{Equalized, Equalizer},
    i18n::Language,
};
use rodio::{
    cpal::{
        self,
        traits::{DeviceTrait, HostTrait},
        DeviceId,
    },
    mixer::Mixer,
    Decoder, DeviceSinkBuilder, MixerDeviceSink, Player, Source,
};
use rune::Tx;
use std::{
    error::Error,
    fs::{self, File},
    io,
    ops::Range,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};
#[cfg(any(target_os = "macos", target_os = "windows"))]
use std::time::Instant;
use walkdir::WalkDir;

mod video_audio;
mod mp4;
mod normalization;
#[cfg(any(target_os = "macos", target_os = "windows"))]
mod output_volume;
mod tempo;
mod waveform;

pub(crate) use normalization::{Analysis as LoudnessAnalysis, VolumeNormalization};
pub(crate) use tempo::{analyze as analyze_tempo, Style as TempoStyle, Tempo};
pub(crate) use waveform::{Waveform, WaveformWindow};

pub(crate) const NORMAL_SPEED: u8 = 100;
pub(crate) const MIN_SPEED: u8 = 80;
pub(crate) const MAX_TRACK_GAIN_DB: i8 = 12;
pub(crate) const MAX_SPEED: u8 = 130;

pub(crate) fn local_file_available(path: &Path) -> bool {
    path.is_absolute() && path.is_file()
}

pub(crate) fn speed_factor(percent: u8) -> f32 {
    f32::from(percent) / f32::from(NORMAL_SPEED)
}

pub fn find_files(
    directory: &Path,
    title: &str,
    orchestra: &str,
    orchestra_names: &[String],
    cancelled: &AtomicBool,
    lang: Language,
) -> Result<Vec<PathBuf>, Box<dyn Error>> {
    let title = catalog::key(title);
    if title.is_empty() {
        return Ok(Vec::new());
    }
    if !fs::metadata(directory)?.is_dir() {
        return Err(lang
            .tr(
                "The music library location is not a folder.",
                "L’emplacement de la bibliothèque n’est pas un dossier.",
                "La ubicación de la biblioteca musical no es una carpeta.",
            )
            .into());
    }

    let orchestra = catalog::key(orchestra);
    let names: Vec<_> = orchestra_names
        .iter()
        .map(|name| CreditName::new(name))
        .collect();
    let mut matches = Vec::new();
    for entry in WalkDir::new(directory).min_depth(1) {
        if cancelled.load(Ordering::Relaxed) {
            return Ok(Vec::new());
        }
        let entry = entry?;
        let path = entry.path();
        if !entry.file_type().is_file() || !is_audio(path) {
            continue;
        }
        let Some(stem) = path.file_stem() else {
            continue;
        };
        let stem = stem.to_string_lossy();
        let filename = Name::new(&stem);
        let Some(title_range) = filename.occurrences(&title).next() else {
            continue;
        };
        let aliases = stem
            .split(" - ")
            .map(catalog::key)
            .filter(|part| part != &title)
            .collect::<Vec<_>>();
        let attribution =
            identify_orchestra(&names, &orchestra, &filename, Some(title_range), &aliases).or_else(
                || {
                    // Prefer the closest named folder, and ignore names outside the library.
                    path.parent()?
                        .ancestors()
                        .take_while(|folder| folder.starts_with(directory))
                        .find_map(|folder| {
                            let name = Name::new(&folder.file_name()?.to_string_lossy());
                            let aliases = std::slice::from_ref(&name.key);
                            identify_orchestra(&names, &orchestra, &name, None, aliases)
                        })
                },
            );
        if attribution == Some(true) {
            matches.push((filename.key != title, entry.into_path()));
        }
    }
    matches.sort_unstable();
    Ok(matches.into_iter().map(|(_, path)| path).collect())
}

pub(crate) const AUDIO_EXTENSIONS: &[&str] = &[
    "mp3", "flac", "aac", "m4a", "mp4", "avi", "mov", "ogg", "oga", "wav", "wave", "aif", "aiff", "aifc",
    "wma", "opus", "ape", "wv",
];

pub(crate) fn is_audio(path: &Path) -> bool {
    if crate::karaoke::is_backing(path) { return false; }
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            AUDIO_EXTENSIONS
                .iter()
                .any(|supported| ext.eq_ignore_ascii_case(supported))
        })
}

#[derive(Clone, Default)]
pub(crate) struct TrackTags {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album_artist: Option<String>,
    pub genre: Option<String>,
    pub comment: Option<String>,
    pub date: Option<String>,
    pub bpm: Option<f64>,
}

pub(crate) fn parse_bpm(value: &str) -> Option<f64> {
    value.trim().replace(',', ".").parse::<f64>().ok()
        .filter(|value| value.is_finite() && *value > 0.0)
}

// Symphonia decodes AIFF but leaves its metadata log empty.
fn aiff_tags(path: &Path) -> Option<TrackTags> {
    use lofty::{
        config::ParseOptions,
        file::TaggedFileExt,
        probe::Probe,
        tag::{ItemKey, TagType},
    };

    let file = Probe::open(path).ok()?
        .options(ParseOptions::new().read_properties(false).read_cover_art(false))
        .read().ok()?;
    let text = |key| {
        [TagType::Id3v2, TagType::AiffText].into_iter().find_map(|kind| {
            let value = file.tag(kind)?.get_string(key)?.trim_end_matches('\0').trim();
            (!value.is_empty()).then(|| value.to_owned())
        })
    };
    Some(TrackTags {
        title: text(ItemKey::TrackTitle),
        artist: text(ItemKey::TrackArtist),
        album_artist: text(ItemKey::AlbumArtist),
        genre: text(ItemKey::Genre),
        comment: text(ItemKey::Comment),
        date: text(ItemKey::RecordingDate).or_else(|| text(ItemKey::Year)),
        bpm: text(ItemKey::Bpm).or_else(|| text(ItemKey::IntegerBpm))
            .as_deref().and_then(parse_bpm),
    })
}

pub(crate) fn track_tags(path: &Path) -> TrackTags {
    use lofty::file::FileType;
    use symphonia::core::meta::{Metadata, StandardTagKey};

    if extra_audio_demuxer(path).is_some() {
        return crate::restoration::media::audio_tags(path).unwrap_or_default();
    }
    if FileType::from_path(path) == Some(FileType::Aiff) {
        if let Some(tags) = aiff_tags(path) {
            return tags;
        }
    }
    let Some(mut probe) = probe_audio(path) else {
        return TrackTags::default();
    };
    let mut tags = TrackTags::default();
    let mut read = |mut metadata: Metadata<'_>| {
        if let Some(revision) = metadata.skip_to_latest() {
            for tag in revision.tags() {
                let target = match tag.std_key {
                    Some(StandardTagKey::TrackTitle) => &mut tags.title,
                    Some(StandardTagKey::Artist) => &mut tags.artist,
                    Some(StandardTagKey::AlbumArtist) => &mut tags.album_artist,
                    Some(StandardTagKey::Genre) => &mut tags.genre,
                    Some(StandardTagKey::Comment) => &mut tags.comment,
                    Some(StandardTagKey::Date) => &mut tags.date,
                    Some(StandardTagKey::Bpm) => {
                        if tags.bpm.is_none() {
                            tags.bpm = parse_bpm(&tag.value.to_string());
                        }
                        continue;
                    }
                    _ => continue,
                };
                let value = tag.value.to_string();
                let value = value.trim_end_matches('\0').trim();
                if !value.is_empty() && target.is_none() {
                    *target = Some(value.to_owned());
                }
            }
        }
    };
    read(probe.format.metadata());
    if let Some(metadata) = probe.metadata.get() {
        read(metadata);
    }
    tags
}

fn probe_audio(path: &Path) -> Option<symphonia::core::probe::ProbeResult> {
    use symphonia::core::{
        formats::FormatOptions,
        io::{MediaSource, MediaSourceStream, ReadOnlySource},
        meta::MetadataOptions,
        probe::Hint,
    };

    let mut hint = Hint::new();
    if let Some(extension) = path.extension().and_then(|extension| extension.to_str()) {
        hint.with_extension(extension);
    }
    let file = File::open(path).ok()?;
    let file: Box<dyn MediaSource> = if is_aac_file(path) {
        // Hide the file length so the ADTS reader skips its bitrate estimate.
        Box::new(ReadOnlySource::new(file))
    } else {
        Box::new(file)
    };
    let source = MediaSourceStream::new(file, Default::default());
    symphonia::default::get_probe()
        .format(
            &hint,
            source,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .ok()
}

// Compare the encoded audio stream, independently of ID3, artwork and container tags.
// Keep whole-file fingerprints separate: relocation still needs byte identity.
pub(crate) fn audio_digest(path: &Path) -> Option<[u8; 32]> {
    let mut probe = probe_audio(path)?;
    let track = if is_mp4(path) {
        mp4::audio_track(&probe)?
    } else {
        probe.format.default_track()?
    };
    let id = track.id;
    let mut digest = blake3::Hasher::new();
    digest.update(&track.codec_params.sample_rate.unwrap_or_default().to_le_bytes());
    let mut bytes = 0;
    let mut last = None;
    loop {
        match probe.format.next_packet() {
            Ok(packet) if packet.track_id() == id => {
                if let Some(previous) = last.replace(packet.data) {
                    digest.update(&previous);
                    bytes += previous.len();
                }
            }
            Ok(_) => {}
            Err(symphonia::core::errors::Error::IoError(e))
                if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(_) => return None,
        }
    }
    let last = last?;
    // Some MP3 encoders include ID3v1 in the last frame's ancillary data.
    let tail = if path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("mp3"))
        && last.len() >= 128 && last[last.len()-128..].starts_with(b"TAG") {
        &last[..last.len()-128]
    } else { &last[..] };
    digest.update(tail);
    (bytes + tail.len() > 0).then(|| *digest.finalize().as_bytes())
}

pub(crate) struct Name {
    pub key: String,
    boundaries: Vec<usize>,
}

impl Name {
    pub fn new(text: &str) -> Self {
        let mut key = String::new();
        let mut boundaries = vec![0];
        for word in text.split(|c: char| {
            !c.is_alphanumeric() && !unicode_normalization::char::is_combining_mark(c)
        }) {
            let word = catalog::key(word);
            if !word.is_empty() {
                key.push_str(&word);
                boundaries.push(key.len());
            }
        }
        Self { key, boundaries }
    }

    // Match whole words while tolerating variations in accents and punctuation.
    pub fn occurrences<'a>(&'a self, key: &'a str) -> impl Iterator<Item = Range<usize>> + 'a {
        self.boundaries.iter().filter_map(move |&start| {
            let end = start + key.len();
            (self.key[start..].starts_with(key) && self.boundaries.binary_search(&end).is_ok())
                .then_some(start..end)
        })
    }

    pub fn phrases(&self) -> impl Iterator<Item = &str> {
        self.phrase_ranges().map(|range| &self.key[range])
    }

    pub(crate) fn phrase_ranges(&self) -> impl Iterator<Item = Range<usize>> + '_ {
        self.boundaries
            .iter()
            .enumerate()
            .flat_map(move |(i, &start)| {
                self.boundaries[i + 1..]
                    .iter()
                    .map(move |&end| start..end)
            })
    }
}

#[derive(PartialEq, Eq)]
pub(crate) struct CreditName {
    full: String,
    reversed: String,
    short: String,
}

impl CreditName {
    pub fn new(name: &str) -> Self {
        let (first, rest) = name.split_once(char::is_whitespace).unwrap_or(("", name));
        let short = catalog::key(rest);
        Self {
            full: catalog::key(name),
            reversed: format!("{short}{}", catalog::key(first)),
            short,
        }
    }

    pub fn matches(&self, source: &Name, title: Option<&Range<usize>>, aliases: &[String]) -> bool {
        [&self.full, &self.reversed].into_iter().any(|key| {
            !key.is_empty()
                && source.occurrences(key).any(|range| {
                    title.is_none_or(|title| range.end <= title.start || range.start >= title.end)
                })
        }) || (!self.short.is_empty() && aliases.contains(&self.short))
    }

    pub(crate) fn similar_phrase(&self, phrase: &str) -> bool {
        phrase == self.full
            || phrase == self.reversed
            || (phrase == self.short && self.short.chars().count() >= 4)
            || (phrase.chars().count() >= 6
                && [&self.full, &self.reversed, &self.short].into_iter().any(|key| {
                    key.chars().count() >= 6 && catalog::one_edit_apart(phrase, key)
                }))
    }
}

// None means there is no attribution here; a different or ambiguous attribution stops the search.
fn identify_orchestra(
    names: &[CreditName],
    expected: &str,
    source: &Name,
    title: Option<Range<usize>>,
    aliases: &[String],
) -> Option<bool> {
    let mut found = names
        .iter()
        .filter(|name| name.matches(source, title.as_ref(), aliases));
    let first = found.next()?;
    Some(first.full == expected && found.next().is_none())
}

#[derive(Clone)]
pub(crate) struct TrackAnalysis {
    pub duration: Duration,
    pub envelope: Arc<[WaveformWindow]>,
    pub range: Option<Range<Duration>>,
}

pub(crate) fn track_duration(path: &Path) -> Option<Duration> {
    if !local_file_available(path) {
        return None;
    }
    if uses_ffmpeg_audio(path) {
        return video_audio::duration(path).ok();
    }
    let decoder = open_decoder(path).ok()?;
    decoder_duration(path, &decoder).filter(|duration| !duration.is_zero())
}

fn is_aac_file(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("aac"))
}

fn decoder_duration(path: &Path, decoder: &impl Source) -> Option<Duration> {
    if is_aac_file(path) {
        aac_duration(path).or_else(|| decoder.total_duration())
    } else {
        decoder.total_duration()
    }
}

fn aac_duration(path: &Path) -> Option<Duration> {
    // ADTS has no duration header. Packet timestamps give the full duration
    // even when the bitrate varies across the track.
    let mut probe = probe_audio(path)?;
    let track = probe.format.default_track()?;
    let track_id = track.id;
    let time_base = track.codec_params.time_base?;
    let start = track.codec_params.start_ts;
    let mut end = start;
    while let Ok(packet) = probe.format.next_packet() {
        if packet.track_id() == track_id {
            end = end.max(packet.ts().saturating_add(packet.dur()));
        }
    }
    (end > start).then(|| time_base.calc_time(end - start).into())
}

pub(crate) fn validate_playback_times(
    start_ms: u32,
    end_ms: Option<u32>,
    duration: Option<Duration>,
    lang: Language,
) -> Result<(), &'static str> {
    let start = Duration::from_millis(u64::from(start_ms));
    if start_ms != 0 && duration.is_some_and(|duration| start >= duration) {
        return Err(lang.tr(
            "The start time must be before the end of the audio file.",
            "Le début de lecture doit être avant la fin du fichier audio.",
            "El inicio de reproducción debe ser anterior al final del archivo de audio.",
        ));
    }
    if let Some(end_ms) = end_ms {
        if end_ms <= start_ms {
            return Err(lang.tr(
                "The end time must be after the start time.",
                "La fin de lecture doit être après le début de lecture.",
                "El final de reproducción debe ser posterior al inicio.",
            ));
        }
        let end = Duration::from_millis(u64::from(end_ms));
        if duration.is_some_and(|duration| end > duration) {
            return Err(lang.tr(
                "The end time cannot exceed the length of the audio file.",
                "La fin de lecture ne peut pas dépasser la durée du fichier audio.",
                "El final de reproducción no puede superar la duración del archivo de audio.",
            ));
        }
    }
    Ok(())
}

pub(crate) fn playback_duration(
    file: Option<Duration>,
    range: Option<Range<Duration>>,
    start_ms: u32,
    end_ms: Option<u32>,
) -> Option<Duration> {
    validate_playback_times(start_ms, end_ms, file, crate::i18n::Language::default()).ok()?;
    let (start, range) = PlaybackSource::bounds(start_ms, end_ms, range);
    Some(range.map(|range| range.end).or(file)?.saturating_sub(start))
}

pub(crate) fn analyze_track(
    path: &Path,
    trim_silence: bool,
    range: Option<Range<Duration>>,
    cancelled: &AtomicBool,
) -> Option<TrackAnalysis> {
    if cancelled.load(Ordering::Relaxed) {
        return None;
    }
    let key = waveform::CacheKey::new(path, trim_silence, range.clone());
    if let Some(analysis) = key.as_ref().and_then(waveform::CacheKey::lookup) {
        return Some(analysis);
    }
    let decoder = decoder_at(path, Duration::ZERO, range.as_ref()).ok()?;
    let analysis = if let Some(range) = range {
        waveform_envelope(
            decoder.take_duration(range.end - range.start),
            false,
            cancelled,
        )
    } else {
        waveform_envelope(decoder, trim_silence, cancelled)
    }?;
    if let Some(key) = key {
        key.store(&analysis);
    }
    Some(analysis)
}

fn waveform_envelope(
    source: impl Source,
    trim_silence: bool,
    cancelled: &AtomicBool,
) -> Option<TrackAnalysis> {
    const MAX_WINDOWS: usize = 4096;
    const DISPLAY_WINDOWS: usize = 1024;
    // Begin with 10 ms windows, widening them for long recordings to bound memory.
    let rate = source.sample_rate().get() as usize;
    let channels = usize::from(source.channels().get());
    let mut window = (rate / 100).max(1) * channels;
    let mut remaining = window;
    let mut stats = WaveformWindow::default();
    let mut windows = Vec::new();
    for sample in source {
        stats.push(sample);
        remaining -= 1;
        if remaining != 0 {
            continue;
        }
        if cancelled.load(Ordering::Relaxed) {
            return None;
        }
        windows.push(stats);
        if windows.len() == MAX_WINDOWS {
            for index in 0..MAX_WINDOWS / 2 {
                windows[index] = windows[2 * index].merge(windows[2 * index + 1]);
            }
            windows.truncate(MAX_WINDOWS / 2);
            window *= 2;
        }
        remaining = window;
        stats = WaveformWindow::default();
    }
    let partial = window - remaining;
    let samples = windows.len() * window + partial;
    if partial != 0 {
        windows.push(stats);
    }
    if windows.is_empty() || cancelled.load(Ordering::Relaxed) {
        return None;
    }
    let duration_at = |index: usize| {
        Duration::from_secs_f64(((index * window).min(samples) / channels) as f64 / rate as f64)
    };
    let edges = if trim_silence {
        audible_windows(&windows, window, rate * channels)
    } else {
        0..windows.len()
    };
    let range = (edges.start > 0 || edges.end < windows.len())
        .then(|| duration_at(edges.start)..duration_at(edges.end));
    let duration = duration_at(windows.len());
    let windows = &windows[edges];
    let points = windows.len().min(DISPLAY_WINDOWS);
    Some(TrackAnalysis {
        duration,
        range,
        envelope: (0..points)
            .map(|i| {
                let range = i * windows.len() / points..(i + 1) * windows.len() / points;
                windows[range]
                    .iter()
                    .copied()
                    .fold(WaveformWindow::default(), WaveformWindow::merge)
            })
            .collect(),
    })
}

fn audible_windows(
    windows: &[WaveformWindow],
    window: usize,
    samples_per_second: usize,
) -> Range<usize> {
    // Use a low threshold (about -50 dBFS), lowered further for quiet recordings.
    let peak = windows
        .iter()
        .map(|window| window.peak())
        .fold(0.0, f32::max);
    let threshold = 0.00316_f32.min(peak * 0.01);
    let audible = |window: &WaveformWindow| window.peak() > threshold;
    let Some(first) = windows.iter().position(audible) else {
        return 0..windows.len();
    };
    let end = windows.iter().rposition(audible).unwrap() + 1;
    // Keep a short margin next to the music, and leave very short gaps alone.
    let margin = samples_per_second.div_ceil(50 * window);
    let minimum = samples_per_second.div_ceil(10 * window);
    let start = if first >= minimum {
        first.saturating_sub(margin)
    } else {
        0
    };
    let end = if windows.len() - end >= minimum {
        (end + margin).min(windows.len())
    } else {
        windows.len()
    };
    start..end
}

pub struct OutputDevice {
    pub id: String,
    pub name: String,
}

pub fn output_devices() -> Result<Vec<OutputDevice>, cpal::Error> {
    let mut devices: Vec<_> = cpal::default_host()
        .output_devices()
        .inspect_err(|error| diagnostics::failure("audio", "Could not list audio outputs", error))?
        .filter_map(|device| {
            let id = device.id().ok()?.to_string();
            let name = device.description().ok()?.name().to_owned();
            Some(OutputDevice { id, name })
        })
        .collect();
    devices.sort_by(|a, b| a.id.cmp(&b.id));
    devices.dedup_by(|a, b| a.id == b.id);
    devices.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(devices)
}

struct Output {
    id: Option<DeviceId>,
    sink: MixerDeviceSink,
    failed: Arc<AtomicBool>,
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    broadcast_volume: Option<output_volume::MaximumVolume>,
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    next_volume_check: Instant,
}

impl Output {
    fn open(device: &cpal::Device, id: Option<DeviceId>) -> Result<Self, Box<dyn Error>> {
        let failed = Arc::new(AtomicBool::new(false));
        let stream_failed = Arc::clone(&failed);
        let sink = DeviceSinkBuilder::from_device(device.clone())?
            .with_error_callback(move |error| {
                stream_failed.store(true, Ordering::Relaxed);
                eprintln!("Audio output error: {error}");
            })
            .open_sink_or_fallback()?;
        Ok(Self {
            id,
            sink,
            failed,
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            broadcast_volume: None,
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            next_volume_check: Instant::now(),
        })
    }

    #[cfg(any(target_os = "macos", target_os = "windows"))]
    fn maintain_broadcast_volume(&mut self, settings: &Settings, now: Instant) -> Duration {
        if now < self.next_volume_check {
            return self.next_volume_check - now;
        }

        const CHECK_INTERVAL: Duration = Duration::from_millis(250);
        self.next_volume_check = now + CHECK_INTERVAL;
        let host = cpal::default_host();
        let preview_id = resolve_device(&host, settings, PlaybackMode::Preview)
            .ok()
            .and_then(|((_, id), _)| id);
        match (&self.id, preview_id) {
            (Some(broadcast_id), Some(preview_id)) if *broadcast_id != preview_id => {
                if let Some(volume) = &self.broadcast_volume {
                    volume.maintain();
                } else if let Some(device) = host.device_by_id(broadcast_id) {
                    self.broadcast_volume = output_volume::MaximumVolume::set(&device);
                }
            }
            _ => self.broadcast_volume = None,
        }
        CHECK_INTERVAL
    }
}

mod voice;
use voice::Voice;

pub struct Playing {
    pub title: String,
    pub path: PathBuf,
    pub player: Player,
    pub duration: Option<Duration>,
    pub(crate) speed: u8,
    pub(crate) initial_position: Duration,
    start: Duration,
    pub(crate) range: Option<Range<Duration>>,
}

impl Playing {
    pub fn position(&self) -> Duration {
        // The player's clock measures output time; the waveform and seeks use source time.
        let position = self.start + self.player.get_pos().mul_f32(speed_factor(self.speed));
        self.duration
            .map_or(position, |duration| position.min(duration))
    }

    fn seek(
        &mut self,
        mixer: &Mixer,
        position: Duration,
        equalizer: Option<&Equalizer>,
        voice: Option<&Voice>,
    ) -> Result<(), Box<dyn Error>> {
        if self.duration.is_some_and(|duration| position >= duration) {
            self.player.stop();
        } else {
            let player = self.player_at(mixer, position, equalizer, self.speed, voice)?;
            self.replace_player(player);
        }
        self.start = position;
        Ok(())
    }

    fn player_at(
        &self,
        mixer: &Mixer,
        position: Duration,
        equalizer: Option<&Equalizer>,
        speed: u8,
        voice: Option<&Voice>,
    ) -> Result<Player, Box<dyn Error>> {
        let decoder = decoder_at(&self.path, position, self.range.as_ref())?;
        let remaining = self
            .range
            .as_ref()
            .map(|range| (range.end - range.start).saturating_sub(position));
        let source = voice::mix(decoder, voice, position, self.range.as_ref())?;
        Ok(queued_player(mixer, source, remaining, equalizer, speed))
    }

    fn replace_player(&mut self, player: Player) {
        let paused = self.player.is_paused();
        player.set_volume(self.player.volume());
        self.player = player;
        if !paused {
            self.player.play();
        }
    }
}

pub(crate) struct SpeedChange {
    player: Player,
    position: Duration,
    percent: u8,
}

pub(crate) struct SourceChange {
    playing: Playing,
    voice: Option<Voice>,
}

#[derive(Default)]
pub struct Playback {
    #[cfg(test)]
    test_mixer: Option<Mixer>,
    pub playing: Option<Playing>,
    voice: Option<Voice>,
    output: Option<Output>,
    equalizer: Option<Equalizer>,
    output_volume: f32,
    track_gain_db: i8,
    normalization_gain: Option<f32>,
    pending_normalization: Option<(LoudnessAnalysis, bool)>,
    pub(crate) using_preview_output_fallback: bool,
}

fn resolve_output<T>(
    selected: Option<&str>,
    mode: PlaybackMode,
    find: impl FnOnce(&str) -> Option<T>,
    default: impl FnOnce() -> Option<T>,
    lang: Language,
) -> Result<(T, bool), &'static str> {
    if let Some(selected) = selected {
        if let Some(output) = find(selected) {
            return Ok((output, false));
        }
        if mode == PlaybackMode::Broadcast {
            return Err(lang.tr(
                "The selected broadcast output is unavailable. Reconnect it or choose another in Settings.",
                "La sortie de diffusion choisie est indisponible. Reconnectez-la ou choisissez-en une autre dans les paramètres.",
                "La salida de difusión elegida no está disponible. Vuelve a conectarla o elige otra en Configuración.",
            ));
        }
    }
    default().map(|output| (output, selected.is_some())).ok_or_else(|| {
        lang.tr(
            "No default system audio output.",
            "Aucune sortie audio système par défaut.",
            "No hay una salida de audio predeterminada del sistema.",
        )
    })
}

fn resolve_device(
    host: &cpal::Host,
    settings: &Settings,
    mode: PlaybackMode,
) -> Result<((cpal::Device, Option<DeviceId>), bool), &'static str> {
    resolve_output(
        settings.audio_output(mode),
        mode,
        |selected| {
            let id = selected.parse::<DeviceId>().ok()?;
            let device = host.device_by_id(&id)?;
            Some((device, Some(id)))
        },
        || {
            let device = host.default_output_device()?;
            let id = device.id().ok();
            Some((device, id))
        },
        settings.language(),
    )
}

impl Playback {
    pub(crate) fn take_peak(&self) -> f32 {
        self.equalizer.as_ref().and_then(|eq| eq.broadcast_peak.as_ref())
            .map_or(0.0, |peak| f32::from_bits(peak.swap(0, Ordering::Relaxed)))
    }

    pub(crate) fn preview_alert(
        &mut self,
        settings: &Settings,
        broadcast: Option<&Self>,
    ) -> Result<Player, Box<dyn Error>> {
        let host = cpal::default_host();
        let selected = settings.audio_output(PlaybackMode::Preview);
        let ((device, id), fallback) = resolve_device(&host, settings, PlaybackMode::Preview)?;
        // A missing headphone device must not send the alert to the broadcast output.
        if fallback && selected.is_some() {
            return Err("The selected preview output is unavailable".into());
        }
        if let Some(broadcast) = broadcast {
            let broadcast_id = broadcast.output.as_ref().and_then(|output| output.id.clone())
                .or_else(|| resolve_device(&host, settings, PlaybackMode::Broadcast).ok()?.0.1);
            if id.is_none() || broadcast_id.is_none() || id == broadcast_id {
                return Err("The preview output is also used for live broadcast".into());
            }
        }
        if self.playing.is_some() && self.output.as_ref().is_some_and(|output| output.id != id) {
            return Err("The preview device changed during playback".into());
        }
        let output = match &mut self.output {
            Some(output) if id.is_some() && output.id == id && !output.failed.load(Ordering::Relaxed) => output,
            slot => slot.insert(Output::open(&device, id)?),
        };
        let player = Player::connect_new(output.sink.mixer());
        player.set_volume(f32::from(settings.audio_volume(PlaybackMode::Preview)) / 100.0 * 0.18);
        player.append(
            rodio::source::SineWave::new(660.0)
                .take_duration(Duration::from_millis(180))
                .fade_in(Duration::from_millis(15))
                .fade_out(Duration::from_millis(180)),
        );
        Ok(player)
    }

    pub(crate) fn clear_playing(&mut self) {
        self.playing = None;
        self.pending_normalization = None;
    }

    pub(crate) fn is_normalizing(&self) -> bool {
        self.pending_normalization.is_some()
    }

    pub(crate) fn is_paused(&self) -> bool {
        self.pending_normalization.as_ref().map_or_else(
            || {
                self.playing
                    .as_ref()
                    .is_some_and(|playing| playing.player.is_paused())
            },
            |(_, paused)| *paused,
        )
    }

    pub(crate) fn set_paused(&mut self, paused: bool) {
        if let Some((_, requested_pause)) = &mut self.pending_normalization {
            *requested_pause = paused;
        } else if let Some(playing) = &self.playing {
            if paused {
                playing.player.pause();
            } else {
                playing.player.play();
            }
        }
    }

    pub(crate) fn poll_normalization(&mut self, tx: &mut Tx) -> bool {
        let Some((analysis, paused)) = &self.pending_normalization else {
            return false;
        };
        let Some(gain) = analysis.gain() else {
            tx.wake_after(Duration::from_millis(25));
            return false;
        };
        let paused = *paused;
        self.pending_normalization = None;
        self.normalization_gain = Some(gain);
        self.apply_volume();
        if !self.output_failed() {
            self.set_paused(paused);
        }
        true
    }

    #[cfg(any(target_os = "macos", target_os = "windows"))]
    pub(crate) fn maintain_output_volume(
        &mut self,
        settings: &Settings,
        now: Instant,
    ) -> Option<Duration> {
        let output = self.output.as_mut()?;
        Some(output.maintain_broadcast_volume(settings, now))
    }

    pub fn output_failed(&self) -> bool {
        self.output
            .as_ref()
            .is_some_and(|output| output.failed.load(Ordering::Relaxed))
    }

    pub fn seek(&mut self, position: Duration) -> Result<(), Box<dyn Error>> {
        if self.output_failed() {
            return Ok(());
        }
        if let (Some(playing), Some(output)) = (&mut self.playing, &self.output) {
            playing.seek(output.sink.mixer(), position, self.equalizer.as_ref(), self.voice.as_ref())?;
        }
        Ok(())
    }

    pub(crate) fn set_volume(&mut self, volume: f32) {
        self.output_volume = volume;
        self.apply_volume();
    }

    pub(crate) fn set_track_gain(&mut self, gain_db: i8) {
        self.track_gain_db = gain_db;
        self.apply_volume();
    }

    fn apply_volume(&self) {
        if let Some(playing) = &self.playing {
            playing.player.set_volume(self.effective_volume());
        }
    }

    fn effective_volume(&self) -> f32 {
        self.output_volume
            * self.normalization_gain.unwrap_or(1.0)
            * 10.0_f32.powf(f32::from(self.track_gain_db) / 20.0)
    }

    pub(crate) fn set_track_equalizer(&self, gains: [i8; 3]) {
        if let Some(equalizer) = &self.equalizer {
            equalizer.set(gains);
        }
    }

    pub(crate) fn set_output_equalizer(&self, gains: [i8; 3]) {
        if let Some(equalizer) = self.equalizer.as_ref().and_then(Equalizer::output_stage) {
            equalizer.set(gains);
        }
    }

    #[cfg(test)]
    pub(crate) fn start_test_source(&mut self, mixer: Mixer, path: PathBuf, position: Duration) {
        let mut playing = Playing {
            title: "Test".into(),
            path,
            player: Player::connect_new(&mixer),
            duration: Some(Duration::from_millis(150)),
            speed: 95,
            initial_position: Duration::ZERO,
            start: Duration::ZERO,
            range: Some(Duration::from_millis(10)..Duration::from_millis(160)),
        };
        playing.seek(&mixer, position, None, None).unwrap();
        self.test_mixer = Some(mixer);
        self.playing = Some(playing);
    }

    pub(crate) fn prepare_source(
        &self,
        settings: &Settings,
        path: &Path,
        title: String,
    ) -> Result<SourceChange, Box<dyn Error>> {
        let mixer = self.output.as_ref().filter(|_| !self.output_failed()).map(|o| o.sink.mixer());
        #[cfg(test)]
        let mixer = mixer.or(self.test_mixer.as_ref());
        let mixer = mixer.ok_or("Audio output unavailable")?;
        let current = self.playing.as_ref().ok_or("No active track")?;
        let voice = Voice::load(settings, path);
        let decoder = open_decoder(path)?;
        let duration = decoder_duration(path, &decoder);
        // Keep the original trim boundaries so both versions share a source clock.
        let range = current.range.clone();
        let position = current.position();
        let offset = range.as_ref().map_or(Duration::ZERO, |r| r.start);
        if current.player.empty() || duration.is_some_and(|end| offset + position >= end) {
            return Err(settings.language().tr(
                "Playback position outside this version",
                "La position de lecture dépasse la durée de cette version",
                "La posición de reproducción supera la duración de esta versión",
            ).into());
        }
        let decoder = seek_decoder(decoder, path, offset + position)?;
        let source = voice::mix(decoder, voice.as_ref(), position, range.as_ref())?;
        let remaining = range.as_ref().map(|r| (r.end - r.start).saturating_sub(position));
        let player = queued_player(mixer, source, remaining, self.equalizer.as_ref(), current.speed);
        player.set_volume(current.player.volume());
        Ok(SourceChange {
            playing: Playing {
                title,
                path: path.to_owned(),
                player,
                duration: range.as_ref().map(|r| r.end - r.start).or(duration),
                speed: current.speed,
                initial_position: current.initial_position,
                start: position,
                range,
            },
            voice,
        })
    }

    pub(crate) fn apply_source(&mut self, change: SourceChange) {
        let paused = self.is_paused();
        self.voice = change.voice;
        self.playing = Some(change.playing);
        self.set_paused(paused);
    }

    pub(crate) fn prepare_speed(&self, percent: u8) -> Result<Option<SpeedChange>, Box<dyn Error>> {
        let (Some(playing), Some(output)) = (&self.playing, &self.output) else {
            return Ok(None);
        };
        if playing.speed == percent || self.output_failed() || playing.player.empty() {
            return Ok(None);
        }
        let position = playing.position();
        let player = playing.player_at(
            output.sink.mixer(),
            position,
            self.equalizer.as_ref(),
            percent,
            self.voice.as_ref(),
        )?;
        Ok(Some(SpeedChange {
            player,
            position,
            percent,
        }))
    }

    pub(crate) fn apply_speed(&mut self, change: Option<SpeedChange>) {
        if let (Some(playing), Some(change)) = (&mut self.playing, change) {
            playing.replace_player(change.player);
            playing.start = change.position;
            playing.speed = change.percent;
        }
    }

    pub fn play(
        &mut self,
        title: String,
        path: PathBuf,
        settings: &Settings,
        mode: PlaybackMode,
        range: Option<Range<Duration>>,
        playback: crate::catalog::TrackPlayback,
        normalization: VolumeNormalization,
    ) -> Result<(), Box<dyn Error>> {
        let speed = playback.audio.speed;
        let component = match mode {
            PlaybackMode::Preview => "audio.preview",
            PlaybackMode::Broadcast => "audio.broadcast",
        };
        let lang = settings.language();
        let mut analysis = None;
        let range_for_analysis = range.clone();
        let PlaybackSource {
            decoder,
            duration,
            range,
            start,
        } = PlaybackSource::open(&path, playback.start_ms, playback.end_ms, range, lang)
            .inspect_err(|error| {
                diagnostics::failure(component, "Could not prepare audio file", error.as_ref());
            })?;
        let voice = Voice::load(settings, &path);
        let source = voice::mix(decoder, voice.as_ref(), start, range.as_ref())?;
        let host = cpal::default_host();
        let ((device, id), fallback) = resolve_device(&host, settings, mode)
            .inspect_err(|error| diagnostics::error(component, error))?;
        let output = match &mut self.output {
            Some(output)
                if id.is_some() && output.id == id && !output.failed.load(Ordering::Relaxed) =>
            {
                output
            }
            slot => slot.insert(Output::open(&device, id).inspect_err(|error| {
                diagnostics::failure(component, "Could not open audio output", error.as_ref());
            })?),
        };
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        if mode == PlaybackMode::Broadcast {
            output.maintain_broadcast_volume(settings, Instant::now());
        }
        if fallback && !self.using_preview_output_fallback {
            diagnostics::info(component, "Selected preview output unavailable; using the system output");
        }
        self.using_preview_output_fallback = fallback;
        self.equalizer = Some(Equalizer::for_playback(
            playback.audio.gains,
            matches!(mode, PlaybackMode::Broadcast).then(|| settings.broadcast_eq()),
        ));
        let player = queued_player(
            output.sink.mixer(),
            source,
            range.as_ref().map(|range| (range.end - range.start) - start),
            self.equalizer.as_ref(),
            speed,
        );
        self.output_volume = f32::from(settings.audio_volume(mode)) / 100.0;
        self.track_gain_db = playback.audio.gain_db;
        normalization.prepare(&mut analysis, &path, playback, range_for_analysis);
        self.normalization_gain = analysis.as_ref().and_then(LoudnessAnalysis::gain);
        self.pending_normalization = analysis
            .filter(|_| self.normalization_gain.is_none())
            .map(|analysis| (analysis, false));
        player.set_volume(self.effective_volume());
        self.voice = voice;
        self.playing = Some(Playing {
            title,
            path,
            player,
            duration,
            speed,
            initial_position: start,
            start,
            range,
        });
        self.set_paused(false);
        Ok(())
    }
}

type AudioDecoder = Box<dyn Source + Send>;

struct PlaybackSource {
    decoder: AudioDecoder,
    duration: Option<Duration>,
    range: Option<Range<Duration>>,
    start: Duration,
}

impl PlaybackSource {
    fn open(
        path: &Path,
        start_ms: u32,
        end_ms: Option<u32>,
        range: Option<Range<Duration>>,
        lang: crate::i18n::Language,
    ) -> Result<Self, Box<dyn Error>> {
        let decoder = open_decoder(path).map_err(|error| {
            if uses_ffmpeg_audio(path) && path.is_file() {
                diagnostics::failure("audio.ffmpeg", "FFmpeg audio decoder failed", error.as_ref());
                video_audio::playback_error(path, lang).into()
            } else if is_mp4(path) && path.is_file() {
                diagnostics::failure("audio.mp4", "MP4 decoder failed", error.as_ref());
                mp4::playback_error(path, lang).into()
            } else {
                error
            }
        })?;
        let file_duration = decoder_duration(path, &decoder);
        validate_playback_times(start_ms, end_ms, file_duration, lang)?;
        let (absolute_start, range) = Self::bounds(start_ms, end_ms, range);
        let offset = range.as_ref().map_or(Duration::ZERO, |range| range.start);
        let trimmed_duration = range.as_ref().map(|range| range.end - range.start);
        Ok(Self {
            decoder: seek_decoder(decoder, path, absolute_start)?,
            duration: trimmed_duration.or(file_duration),
            range,
            start: absolute_start - offset,
        })
    }

    fn bounds(
        start_ms: u32,
        end_ms: Option<u32>,
        range: Option<Range<Duration>>,
    ) -> (Duration, Option<Range<Duration>>) {
        let cue = Duration::from_millis(u64::from(start_ms));
        // Honor an explicit cue even if silence trimming would remove it.
        let range = range.filter(|range| cue.is_zero() || range.contains(&cue));
        let range = if let Some(end_ms) = end_ms {
            let end = Duration::from_millis(u64::from(end_ms));
            let offset = range
                .filter(|range| range.start < end)
                .map_or(Duration::ZERO, |range| range.start);
            Some(offset..end)
        } else {
            range
        };
        let offset = range.as_ref().map_or(Duration::ZERO, |range| range.start);
        (cue.max(offset), range)
    }
}

pub(crate) fn is_video(path: &Path) -> bool {
    is_mp4(path) || is_mov_or_avi(path)
}

fn uses_ffmpeg_audio(path: &Path) -> bool {
    is_mov_or_avi(path) || extra_audio_demuxer(path).is_some()
}

fn extra_audio_demuxer(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?;
    for (extension, format) in [("wma", "asf"), ("opus", "ogg"), ("ape", "ape"), ("wv", "wv")] {
        if ext.eq_ignore_ascii_case(extension) {
            return Some(format);
        }
    }
    // Keep Vorbis on the native decoder. The first Ogg packet follows the lacing table.
    if ext.eq_ignore_ascii_case("ogg") || ext.eq_ignore_ascii_case("oga") {
        use std::io::Read;
        let mut header = [0; 27 + 255 + 8];
        let size = File::open(path).ok()?.read(&mut header).ok()?;
        let start = 27 + usize::from(header[26]);
        if header.starts_with(b"OggS") && size >= start + 8 && &header[start..start + 8] == b"OpusHead" {
            return Some("ogg");
        }
    }
    None
}

fn is_mov_or_avi(path: &Path) -> bool {
    path.extension().is_some_and(|ext| {
        ext.eq_ignore_ascii_case("avi") || ext.eq_ignore_ascii_case("mov")
    })
}

pub(crate) fn video_demuxer(path: &Path) -> &'static str {
    if path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("avi")) {
        "avi"
    } else {
        "mov" // QuickTime and MP4 share the same FFmpeg demuxer.
    }
}

fn is_mp4(path: &Path) -> bool {
    path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("mp4"))
}

pub(crate) fn open_decoder(path: &Path) -> Result<AudioDecoder, Box<dyn Error>> {
    if uses_ffmpeg_audio(path) {
        return video_audio::open(path, Duration::ZERO);
    }
    if is_mp4(path) {
        return mp4::open(path);
    }
    let file = File::open(path)?;
    if is_aac_file(path) {
        // With no byte length, Rodio won't clamp seeks to the estimated ADTS duration.
        return Ok(Box::new(Decoder::builder()
            .with_data(io::BufReader::new(file))
            .with_seekable(true)
            .with_hint("aac")
            .build()?));
    }
    Ok(Box::new(Decoder::try_from(file)?))
}

fn decoder_at(
    path: &Path,
    position: Duration,
    range: Option<&Range<Duration>>,
) -> Result<AudioDecoder, Box<dyn Error>> {
    let offset = range.map_or(position, |range| range.start + position);
    if uses_ffmpeg_audio(path) {
        return video_audio::open(path, offset);
    }
    seek_decoder(open_decoder(path)?, path, offset)
}

fn seek_decoder(
    mut decoder: AudioDecoder,
    path: &Path,
    offset: Duration,
) -> Result<AudioDecoder, Box<dyn Error>> {
    if !offset.is_zero() && uses_ffmpeg_audio(path) {
        return video_audio::open(path, offset);
    }
    if !offset.is_zero() && decoder.try_seek(offset).is_err() {
        // Some formats can be decoded sequentially but do not support seeking.
        decoder = open_decoder(path)?;
        let frames = (offset.as_secs_f64() * f64::from(decoder.sample_rate().get())).round();
        let samples = (frames as usize).saturating_mul(usize::from(decoder.channels().get()));
        if let Some(last) = samples.checked_sub(1) {
            decoder.nth(last);
        }
    }
    Ok(decoder)
}

fn queued_player(
    mixer: &Mixer,
    decoder: impl Source + Send + 'static,
    remaining: Option<Duration>,
    equalizer: Option<&Equalizer>,
    speed: u8,
) -> Player {
    let (player, source) = Player::new();
    player.pause();
    fn append(
        player: &Player,
        source: impl Source + Send + 'static,
        remaining: Option<Duration>,
        speed: u8,
    ) {
        // Trim in source time, then expose a fixed sample rate to the mixer's resampler.
        if let Some(remaining) = remaining {
            player.append(source.take_duration(remaining).speed(speed_factor(speed)));
        } else {
            player.append(source.speed(speed_factor(speed)));
        }
    }
    if let Some(equalizer) = equalizer {
        let track = Equalized::new(decoder, equalizer.clone());
        if let Some(output) = equalizer.output_stage() {
            append(&player, Equalized::new(track, output), remaining, speed);
        } else {
            append(&player, track, remaining, speed);
        }
    } else {
        append(&player, decoder, remaining, speed);
    }
    // Tap the player after EQ, normalization, volume and fades, including after seeks.
    if let Some(peak) = equalizer.and_then(|eq| eq.broadcast_peak.clone()) {
        mixer.add(crate::monitoring::Metered(source, peak));
    } else {
        mixer.add(source);
    }
    player
}

pub fn reveal(path: &Path, lang: Language) -> io::Result<()> {
    #[cfg(target_os = "macos")]
    {
        let status = std::process::Command::new("/usr/bin/open")
            .arg("-R")
            .arg(path)
            .status()?;
        if !status.success() {
            let message = lang.tr(
                "Finder returned an error",
                "Le Finder a renvoyé une erreur",
                "Finder devolvió un error",
            );
            return Err(io::Error::other(format!("{message}: {status}")));
        }
        Ok(())
    }
    #[cfg(not(target_os = "macos"))]
    {
        let parent = path.parent().ok_or_else(|| {
            io::Error::other(lang.tr(
                "Parent folder not found.",
                "Dossier parent introuvable.",
                "No se encontró la carpeta contenedora.",
            ))
        })?;
        open::that_detached(parent)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aac_duration_counts_frames_instead_of_estimating_from_packet_sizes() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("Variable.AAC");
        let mut bytes = Vec::new();
        for size in [32_u16; 100].into_iter().chain([256; 100]) {
            // ADTS AAC-LC at 44.1 kHz, stereo, with one 1024-sample frame per packet.
            bytes.extend([
                0xff,
                0xf1,
                0x50,
                0x80 | (size >> 11) as u8,
                (size >> 3) as u8,
                ((size & 7) << 5) as u8 | 0x1f,
                0xfc,
            ]);
            // The duration comes from the headers; the payload is never decoded here.
            bytes.resize(bytes.len() + usize::from(size) - 7, 0);
        }
        fs::write(&path, bytes).unwrap();
        let expected = Duration::from_secs_f64(200.0 * 1024.0 / 44_100.0);
        assert!(aac_duration(&path).unwrap().abs_diff(expected) <= Duration::from_nanos(1));
    }

    #[test]
    fn waveform_preserves_peaks_and_order_when_compacting_stereo_audio() {
        use rodio::buffer::SamplesBuffer;

        let mut samples = vec![0.0; 4000 * 20];
        samples.extend([0.2, -0.6].repeat(1000 * 10));
        let source = SamplesBuffer::new(rodio::nz!(2), rodio::nz!(1000), samples);
        let envelope = waveform_envelope(source, false, &AtomicBool::new(false))
            .unwrap()
            .envelope;
        assert_eq!(envelope.len(), 1024);
        assert!(envelope[..800].iter().all(|window| window.peak() == 0.0));
        assert!(envelope[830..].iter().all(|window| {
            window.min == -0.6
                && window.max == 0.2
                && (window.rms() - 0.2_f32.sqrt()).abs() < 1e-6
        }));
    }

    #[test]
    fn playback_speed_changes_pitch_and_output_duration_but_keeps_source_time() {
        for (speed, frequency, output_samples) in [(80, 352, 60_000), (120, 528, 40_000)] {
            let (mixer, mut output) = rodio::mixer::mixer(rodio::nz!(1), rodio::nz!(48_000));
            let duration = Duration::from_secs(1);
            let player = queued_player(
                &mixer,
                rodio::source::SineWave::new(440.0),
                Some(duration),
                None,
                speed,
            );
            let playing = Playing {
                title: String::new(),
                path: PathBuf::new(),
                player,
                duration: Some(duration),
                speed,
                initial_position: Duration::ZERO,
                start: Duration::ZERO,
                range: None,
            };
            playing.player.play();

            let first_half_second: Vec<_> = output.by_ref().take(24_000).collect();
            let cycles = first_half_second[12_000..]
                .windows(2)
                .filter(|samples| samples[0] <= 0.0 && samples[1] > 0.0)
                .count();
            assert!(
                cycles.abs_diff(frequency / 4) <= 1,
                "speed {speed}: {cycles} cycles"
            );
            let expected = Duration::from_millis(u64::from(speed) * 5);
            assert!(
                playing.position().abs_diff(expected) < Duration::from_millis(15),
                "speed {speed}: position {:?}, expected {expected:?}",
                playing.position(),
            );

            // Allow for the player's periodic updates and buffered samples at EOF.
            let remaining = (24_000..output_samples + 480)
                .take_while(|_| !playing.player.empty())
                .map(|_| output.next())
                .count();
            assert!(
                playing.player.empty() && (24_000 + remaining).abs_diff(output_samples) <= 480,
                "speed {speed}: player ran for {} samples",
                24_000 + remaining,
            );
        }
    }

    #[test]
    fn broadcast_trim_keeps_internal_silence_and_uses_the_shortened_timeline() {
        use std::io::Write;

        let mut file = tempfile::NamedTempFile::new().unwrap();
        // Mono PCM, 8 kHz: two 250 ms sections of sound in a two-second file.
        file.write_all(
            b"RIFF\x24\x7d\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1f\0\0\x80\x3e\0\0\x02\0\x10\0data\x00\x7d\0\0",
        ).unwrap();
        file.write_all(&[0; 8000]).unwrap();
        file.write_all(&[0, 64].repeat(2000)).unwrap();
        file.write_all(&[0; 8000]).unwrap();
        file.write_all(&[0, 64].repeat(2000)).unwrap();
        file.write_all(&[0; 8000]).unwrap();

        let cancelled = AtomicBool::new(false);
        let full = analyze_track(file.path(), false, None, &cancelled).unwrap();
        let replay = analyze_track(file.path(), false, None, &cancelled).unwrap();
        assert!(Arc::ptr_eq(&full.envelope, &replay.envelope));
        assert!(analyze_track(file.path(), false, None, &AtomicBool::new(true)).is_none());
        assert!(full.range.is_none());
        assert_eq!(full.envelope[10].peak(), 0.0);
        let trimmed = analyze_track(file.path(), true, None, &cancelled).unwrap();
        let range = trimmed.range.unwrap();
        assert_eq!(
            range,
            Duration::from_millis(480)..Duration::from_millis(1520)
        );
        assert_eq!(trimmed.envelope[10].peak(), 0.5);
        assert_eq!(trimmed.envelope[trimmed.envelope.len() / 2].peak(), 0.0);
        assert_eq!(trimmed.envelope[trimmed.envelope.len() - 10].peak(), 0.5);
        file.write_all(&[0; 2]).unwrap();
        let changed = analyze_track(file.path(), false, None, &cancelled).unwrap();
        assert!(!Arc::ptr_eq(&full.envelope, &changed.envelope));

        let (mixer, mut samples) = rodio::mixer::mixer(rodio::nz!(1), rodio::nz!(8000));
        let mut playing = Playing {
            title: "Trim test".into(),
            path: file.path().to_owned(),
            player: Player::connect_new(&mixer),
            duration: Some(range.end - range.start),
            speed: NORMAL_SPEED,
            initial_position: Duration::ZERO,
            start: Duration::ZERO,
            range: Some(range),
        };
        let position = Duration::from_millis(800);
        playing.seek(&mixer, position, None, None).unwrap();
        assert_eq!(playing.position(), position);
        assert!(samples.by_ref().take(80).all(|sample| sample > 0.45));
        // Playback ends after the remaining 240 ms, including the short safety margin.
        for _ in 80..(240 * 8 + 10) {
            samples.next();
        }
        assert!(playing.player.empty());
    }

    #[test]
    fn broadcast_loads_the_waveform_above_the_seek_slider() {
        use crate::{broadcast::Transport, ui};
        use rune::Env;
        use std::{io::Write, sync::mpsc};

        let directory = tempfile::tempdir().unwrap();
        let db = directory.path().join("broadcast.sqlite");
        fs::write(&db, include_bytes!("../tandalibredb.sqlite")).unwrap();
        let mut wav = tempfile::NamedTempFile::new_in(directory.path()).unwrap();
        wav.write_all(
            b"RIFF\x24\x7d\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1f\0\0\x80\x3e\0\0\x02\0\x10\0data\x00\x7d\0\0",
        ).unwrap();
        wav.write_all(&[0, 64].repeat(16_000)).unwrap();
        let mut runtime = rune::App::new(ui::spec())
            .init(move || ui::App::new(catalog::open(&db)))
            .headless_runtime((640.0, 480.0), Env::default());
        runtime.frame(0.0);
        let (x, y) = runtime.find("t-broadcast").unwrap();
        runtime.pointer_down(x, y);
        runtime.pointer_up(x, y);
        runtime.frame(0.3);
        assert!(runtime.find("broadcast-waveform").is_some());
        assert!(runtime.find("broadcast-seek").is_none());

        let (sender, completed) = mpsc::channel();
        runtime.state.audio.waker = Some(Arc::new(move || {
            let _ = sender.send(());
        }));
        let queue = &mut runtime.state.audio.broadcast;
        let (player, _source) = Player::new();
        player.append(rodio::source::SineWave::new(440.0));
        queue.playback.playing = Some(Playing {
            title: "Waveform test".into(),
            path: wav.path().to_owned(),
            player,
            duration: Some(Duration::from_secs(2)),
            speed: NORMAL_SPEED,
            initial_position: Duration::ZERO,
            start: Duration::ZERO,
            range: None,
        });
        queue.transport = Transport::Playing {
            id: 1,
            fade: None,
            paused_at: None,
        };
        runtime.frame(0.3);
        completed.recv_timeout(Duration::from_secs(5)).unwrap();
        runtime.frame(0.3);
        assert!(runtime.state.audio.broadcast.waveform().is_some());
        let (_, waveform_y) = runtime.find("broadcast-waveform").unwrap();
        let (_, slider_y) = runtime.find("broadcast-seek").unwrap();
        assert!(waveform_y < slider_y);
    }

    #[test]
    fn karaoke_trial_shows_track_credit_and_moves_the_next_line_into_focus() {
        use crate::{audio_ui::PreviewTrack, restoration::speech::Cue, secondary_display, ui};
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("trial.sqlite");
        catalog::seed_user_tracks(&db, &[-2005925]).unwrap();
        catalog::open(&db).unwrap().1.db.execute(
            "UPDATE tracks SET is_local=1,file_path=?1 WHERE id=-2005925",
            [dir.path().join("Test.wav").to_str()],
        ).unwrap();
        let path = dir.path().join("Test - karaoke version.flac");
        let lyrics_db = crate::track_edit::lyrics::database_path(&db);
        let spec = rune::AppSpec::new("Test", (960., 540.), || unreachable!(), secondary_display::window_view);
        let mut rt = rune::App::new(spec)
            .init(move || ui::App::new(catalog::open(&db)))
            .headless_runtime((960., 540.), rune::Env::default());
        let (catalog, settings) = rt.state.catalog.as_ref().unwrap();
        let track = catalog.find_track(-2005925).unwrap();
        let credit = format!("{} — {}", track.primary, track.display_title(settings.language()));
        let cues = vec![
            Cue { start: 0., end: 4., text: "Primera frase".into() },
            Cue { start: 4., end: 9., text: "Segunda frase".into() },
        ];
        let c = rusqlite::Connection::open(lyrics_db).unwrap();
        c.execute_batch("CREATE TABLE karaoke(backing TEXT PRIMARY KEY, original TEXT, cues TEXT)").unwrap();
        c.execute("INSERT INTO karaoke VALUES(?1,'test',?2)", rusqlite::params![path.to_str(), serde_json::to_string(&cues).unwrap()]).unwrap();
        let mut positions = Vec::new();
        for ms in [3000, 3830, 4000] {
            let (player, _source) = Player::new();
            player.append(rodio::source::SineWave::new(440.));
            player.pause();
            rt.update(|app, _| {
                app.audio.set_preview_for_test(
                    PreviewTrack { id: -2005925, playlist_entry: None, as_cortina: false },
                    Playing {
                        title: "Test".into(), path: path.clone(), player,
                        duration: Some(Duration::from_secs(9)), speed: NORMAL_SPEED,
                        initial_position: Duration::ZERO, start: Duration::from_millis(ms), range: None,
                    },
                );
                if ms == 3830 {
                    app.audio.broadcast.transport = crate::broadcast::Transport::Playing {
                        id: 1, fade: None, paused_at: None,
                    };
                }
                secondary_display::begin_trial(app);
                secondary_display::refresh(app);
            });
            rt.frame(0.1);
            let elements = rt.elements();
            let center = |label: &str| {
                let e = elements.iter().find(|e| e.text.as_deref() == Some(label)).unwrap();
                assert!(e.visible[3] > 0. && !e.text_cut, "{label}");
                e.rect[1] + e.rect[3] / 2.
            };
            assert!(center(&credit) < 70.);
            assert!(center("Primera frase") > 110.);
            positions.push(center("Segunda frase"));
        }
        assert!(positions.windows(2).all(|p| p[0] > p[1] + 30.), "{positions:?}");
    }

    #[test]
    fn statistics_top_track_controls_the_dialog_player() {
        use crate::{audio_ui::PreviewTrack, library, ui};
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("preview.sqlite");
        catalog::seed_user_tracks(&db, &[]).unwrap();
        let path = dir.path().join("preview.wav");
        library::tests::write_click_track(File::create(&path).unwrap());
        let (mut catalog, settings) = catalog::open(&db).unwrap();
        settings.db.execute("UPDATE builtin_tracks SET play_count=1 WHERE id=2", []).unwrap();
        catalog.tracks.iter_mut().find(|t| t.id == 2).unwrap().file_path = Some(path.clone());
        let mut rt = rune::App::new(ui::spec())
            .init(move || ui::App::new(Ok((catalog, settings))))
            .headless_runtime((900., 650.), rune::Env::default());
        let (player, _source) = Player::new();
        player.append(rodio::source::SineWave::new(440.));
        player.pause();
        rt.state.audio.set_preview_for_test(
            PreviewTrack { id: 2, playlist_entry: None, as_cortina: false },
            Playing {
                title: "Test".into(), path, player, duration: Some(Duration::from_secs(30)),
                speed: NORMAL_SPEED, initial_position: Duration::ZERO, start: Duration::ZERO, range: None,
            },
        );
        rt.frame(0.);
        let click = |rt: &mut rune::Runtime<ui::App>, key: &str| {
            let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.3);
        };
        click(&mut rt, "t-database");
        click(&mut rt, "discover-statistics");
        rt.update(|_, tx| tx.scroll_into_view("statistics-preview-2"));
        rt.frame(0.3);
        click(&mut rt, "statistics-preview-2");
        assert!(!rt.state.audio.palette_preview(&rt.state.kit, rt.state.language()).unwrap().paused);
        assert!(rt.find("statistics-player").is_some());
        click(&mut rt, "tanda-preview-transport");
        assert!(rt.state.audio.palette_preview(&rt.state.kit, rt.state.language()).unwrap().paused);
    }

    #[test]
    fn preview_lyrics_panel_stays_above_player_and_closes_on_track_change() {
        use crate::{appearance::{contrast, Palette}, audio_ui::PreviewTrack, library, ui};
        let directory = tempfile::tempdir().unwrap();
        let db = directory.path().join("preview.sqlite");
        catalog::seed_user_tracks(&db, &[]).unwrap();
        let path = directory.path().join("preview.wav");
        library::tests::write_click_track(File::create(&path).unwrap());
        let (catalog, mut settings) = catalog::open(&db).unwrap();
        settings.set_palette(Palette::read("tabs=#ededf7,surface=#2e2463,text=#2e2463")).unwrap();
        settings.set_language(Language::French).unwrap();
        let mut runtime = rune::App::new(ui::spec())
            .init(move || ui::App::new(Ok((catalog, settings))))
            .headless_runtime((640., 480.), rune::Env::default());
        let play = |app: &mut ui::App, id| {
            let (player, source) = Player::new();
            player.append(rodio::source::SineWave::new(440.));
            player.pause();
            app.audio.set_preview_for_test(
                PreviewTrack { id, playlist_entry: None, as_cortina: false },
                Playing {
                    title: "Test".into(), path: path.clone(), player,
                    duration: Some(Duration::from_secs(1)), speed: NORMAL_SPEED,
                    initial_position: Duration::ZERO, start: Duration::ZERO, range: None,
                },
            );
            source
        };
        let _first = play(&mut runtime.state, -2005925);
        runtime.frame(0.);
        runtime.frame(0.5);
        let click = |rt: &mut rune::Runtime<ui::App>, key| {
            let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.5);
        };
        click(&mut runtime, "preview-lyrics");
        let ([x, y, w, h], _) = runtime.presented("preview-lyrics-panel").unwrap();
        let ([_, top, _, _], _) = runtime.presented("preview-player").unwrap();
        assert!(x > 0. && y >= 0. && (x + w - 640.).abs() < 1. && (y + h - top).abs() < 1.);
        let ([mic, _, width, _], _) = runtime.presented("preview-lyrics").unwrap();
        let ([broadcast, _, _, _], _) = runtime.presented("preview-add-to-broadcast").unwrap();
        assert!((broadcast - mic - width - 8.).abs() < 1.);
        assert!(runtime.find("lyrics-transcribe").is_none());
        let readable = |rt: &rune::Runtime<ui::App>, label: &str| {
            let elements = rt.elements();
            let panel = elements.iter().find(|e| e.key.as_deref() == Some("preview-lyrics-panel")).unwrap();
            let line = elements.iter().find(|e| e.text.as_deref() == Some(label)).unwrap();
            assert!(line.visible[3] > 0. && !line.text_cut, "{label}");
            assert!(contrast(line.text_color.unwrap(), panel.fill) >= 4.5, "{label}");
        };
        runtime.update(|app, _| app.audio.lyrics.simulate_legacy_lyrics(
            (1..=26).map(|i| format!("Ligne {i}")).collect()));
        runtime.frame(0.5);
        readable(&runtime, "Ligne 1");
        runtime.state.audio.lyrics.simulate_translation(vec!["Translation".into()]);
        runtime.frame(0.5);
        readable(&runtime, "Translation");
        let elements = runtime.elements();
        let ink = |label| elements.iter().find(|e| e.text.as_deref() == Some(label)).unwrap().text_color;
        assert_ne!(ink("Ligne 1"), ink("Translation"));
        let fill = |key| elements.iter().find(|e| e.key.as_deref() == Some(key)).unwrap().fill;
        assert!(contrast(fill("lyrics-translation-options"), fill("preview-lyrics-panel")) >= 3.);
        assert!(fill("lyrics-translation-options").luminance() > 0.75);
        assert!(contrast(ink("Traduire").unwrap(), fill("lyrics-translation-options")) >= 4.5);
        click(&mut runtime, "lyrics-edit");
        click(&mut runtime, "lyrics-editor");
        runtime.paste("correction");
        runtime.frame(0.3);
        click(&mut runtime, "preview-lyrics-close");
        click(&mut runtime, "preview-lyrics");
        assert!(runtime.find("lyrics-editor").is_some());
        click(&mut runtime, "lyrics-save");
        assert!(runtime.find("lyrics-edit").is_some());
        assert!(runtime.elements().iter().any(|e| e.text.as_deref().is_some_and(|s| s.contains("correction"))));
        assert!(!runtime.elements().iter().any(|e| e.text.as_deref() == Some("Translation")));
        runtime.update(|_, tx| tx.scroll_to_bottom_instant("preview-lyrics-scroll"));
        runtime.frame(0.5);
        readable(&runtime, "Ligne 26");
        click(&mut runtime, "preview-lyrics-close");
        assert!(runtime.find("preview-lyrics-panel").is_none());
        click(&mut runtime, "preview-lyrics");
        assert!(runtime.find("preview-lyrics-panel").is_some());
        let _second = play(&mut runtime.state, 4660);
        runtime.frame(0.5);
        assert!(runtime.find("preview-lyrics-panel").is_none());
    }

    #[test]
    #[ignore = "requires FFmpeg and a GPU for the headless render"]
    fn mp4_players_show_independent_frames_before_the_waveforms() {
        check_video_players("Cortina.mp4", "aac");
    }

    #[test]
    #[ignore = "requires FFmpeg and a GPU for the headless render"]
    fn avi_players_show_independent_frames_before_the_waveforms() {
        check_video_players("Cortina.AVI", "pcm_s16le");
    }

    #[test]
    #[ignore = "requires FFmpeg and a GPU for the headless render"]
    fn mov_players_show_independent_frames_before_the_waveforms() {
        check_video_players("Cortina.mov", "aac");
    }

    fn check_video_players(file: &str, codec: &str) {
        use crate::{audio_ui::PreviewTrack, broadcast::Transport, catalog::Tab, ui};
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("players.sqlite");
        catalog::seed_user_tracks(&db, &[]).unwrap();
        let path = dir.path().join(file);
        assert!(crate::restoration::media::ffmpeg().unwrap()
            .args(["-f", "lavfi", "-i", "color=red:s=640x360:d=1",
                "-f", "lavfi", "-i", "color=blue:s=640x360:d=1",
                "-f", "lavfi", "-i", "anullsrc=r=44100:cl=mono:d=2",
                "-filter_complex", "[0:v][1:v]concat=n=2:v=1:a=0", "-c:v", "mpeg4", "-c:a", codec])
            .arg(&path).status().unwrap().success());
        let mut stepper = rune::App::new(ui::spec())
            .init(move || ui::App::new(catalog::open(&db)))
            .headless_stepper(Default::default()).unwrap();
        stepper.resize((1080., 740.), 1.).unwrap();
        let paused = |start| {
            let (player, source) = Player::new();
            player.append(rodio::source::SineWave::new(440.));
            player.pause();
            (Playing {
                title: "Test vidéo".into(), path: path.clone(), player,
                duration: Some(Duration::from_secs(2)), speed: NORMAL_SPEED,
                initial_position: start, start, range: None,
            }, source)
        };
        let (preview, _headphones) = paused(Duration::from_millis(1500));
        let (broadcast, _output) = paused(Duration::ZERO);
        stepper.update(|app, _| {
            app.active_tab = Tab::Broadcast;
            app.audio.set_preview_for_test(PreviewTrack {
                id: 4660, playlist_entry: None, as_cortina: true,
            }, preview);
            let queue = &mut app.audio.broadcast;
            queue.add(&app.catalog.as_ref().unwrap().1, 4660, &path).unwrap();
            queue.transport = Transport::Playing {
                id: queue.entries[0].id, fade: None, paused_at: Some(std::time::Instant::now()),
            };
            queue.playback.playing = Some(broadcast);
        });
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        loop {
            stepper.step_frames(5).unwrap();
            let frame = stepper.read_rgba_buffer().unwrap();
            let rt = stepper.runtime();
            let color = |art, wave| {
                let ([x,y,w,h], _) = rt.presented(art).unwrap();
                let ([left, ..], _) = rt.presented(wave).unwrap();
                assert!(x + w <= left);
                frame.pixel((x + w / 2.) as u32, (y + h / 2.) as u32).unwrap()
            };
            let small = color("preview-player-artwork", "preview-waveform");
            let large = color("broadcast-player-artwork", "broadcast-waveform");
            if small[2] > 230 && small[0] < 20 && large[0] > 230 && large[2] < 20 {
                break;
            }
            assert!(std::time::Instant::now() < deadline, "{small:?} {large:?}");
        }
    }

    #[test]
    fn track_settings_scrub_only_the_edited_preview() {
        use crate::{audio_ui::PreviewTrack, track_edit, ui};

        let directory = tempfile::tempdir().unwrap();
        let db = directory.path().join("settings.sqlite");
        catalog::seed_user_tracks(&db, &[1, 2]).unwrap();
        catalog::open(&db).unwrap().1.db.execute_batch(
            "UPDATE tracks SET is_local = 1, file_path = id || '.wav' WHERE id IN (1, 2);",
        ).unwrap();
        let mut app = ui::App::new(catalog::open(&db));
        track_edit::open(&mut app, 1);
        let mut rt = rune::App::new(ui::spec())
            .init(move || app)
            .headless_runtime((640.0, 620.0), rune::Env::default());
        rt.frame(0.0);
        rt.frame(0.3);
        let ([x, y, w, h], _) = rt.presented("track-preview-start").unwrap();
        for key in ["music-track-cancel", "music-track-save"] {
            let ([left, top, _, height], _) = rt.presented(key).unwrap();
            assert!(x + w < left && (y + h / 2.0 - top - height / 2.0).abs() < 1.0);
        }
        let (player, _source) = Player::new();
        player.append(rodio::source::SineWave::new(440.0));
        player.pause();
        rt.state.audio.set_preview_for_test(
            PreviewTrack { id: 1, playlist_entry: Some((21, 42)), as_cortina: false },
            Playing {
                title: "Test preview".into(),
                path: directory.path().join("1.wav"),
                player,
                duration: Some(Duration::from_secs(120)),
                speed: NORMAL_SPEED,
                initial_position: Duration::ZERO,
                start: Duration::ZERO,
                range: None,
            },
        );
        for width in [1080.0, 640.0] {
            rt.set_viewport((width, 620.0), 1.0);
            rt.frame(0.3);
            rt.frame(0.3);
            let ([x, y, w, h], _) = rt.presented("track-preview-seek").unwrap();
            let ([_, save_y, _, _], _) = rt.presented("music-track-save").unwrap();
            assert!(w >= 270.0 && x + w <= width && y + h <= save_y);
        }
        let (x, y) = rt.find("track-preview-seek").unwrap();
        rt.pointer_down(x - 50.0, y);
        rt.pointer_move(x, y);
        rt.frame(0.3);
        assert!(rt.elements().iter().any(|el| el.text.as_deref() == Some("1:00 / 2:00")));
        rt.pointer_up(x, y);
        track_edit::open(&mut rt.state, 2);
        rt.frame(0.3);
        assert!(rt.find("track-preview-seek").is_none());
        assert!(rt.find("track-preview-start").is_some());
    }

    #[test]
    fn tanda_inspiration_can_scrub_a_paused_preview() {
        use crate::{audio_ui::PreviewTrack, tandas, ui};

        let directory = tempfile::tempdir().unwrap();
        let db = directory.path().join("tanda.sqlite");
        catalog::seed_user_tracks(&db, &[1]).unwrap();
        let catalog = catalog::open(&db);
        catalog.as_ref().unwrap().1.db.execute_batch(
            "UPDATE tracks SET is_local = 1, file_path = 'preview.wav' WHERE id = 1;
             BEGIN;
             INSERT INTO tandas (id, title, musical_type_id)
             SELECT 41, 'Example', min(id) FROM musical_types;
             INSERT INTO tanda_tracks (tanda_id, position, track_id) VALUES (41, 1, 1);
             COMMIT;",
        ).unwrap();
        let mut app = ui::App::new(catalog);
        tandas::open_edit(&mut app, 41);
        let mut runtime = rune::App::new(ui::spec())
            .init(move || app)
            .headless_runtime((1080.0, 740.0), rune::Env::default());
        runtime.frame(0.0);
        runtime.frame(0.3);
        runtime.click("tanda-tab-inspiration");
        runtime.frame(0.3);
        assert!(runtime.find("tanda-preview-seek").is_none());
        let (player, _source) = Player::new();
        player.append(rodio::source::SineWave::new(440.0));
        player.pause();
        runtime.state.audio.set_preview_for_test(
            PreviewTrack { id: 1, playlist_entry: None, as_cortina: false },
            Playing {
                title: "Test preview".into(),
                path: directory.path().join("preview.wav"),
                player,
                duration: Some(Duration::from_secs(120)),
                speed: NORMAL_SPEED,
                initial_position: Duration::ZERO,
                start: Duration::ZERO,
                range: None,
            },
        );
        for width in [1080.0, 640.0] {
            runtime.set_viewport((width, 640.0), 1.0);
            runtime.frame(0.3);
            runtime.frame(0.3);
            let ([x, y, w, h], _) = runtime.presented("tanda-preview-seek").unwrap();
            let ([close, cy, cw, _], _) = runtime.presented("tanda-cancel").unwrap();
            let ([_, dy, _, _], _) = runtime.presented("tanda-delete-request").unwrap();
            assert!(y + h <= cy.min(dy));
            assert!(w >= 270.0 && (x + w - close - cw).abs() <= 1.0 && close + cw <= width);
        }
        let (x, y) = runtime.find("tanda-preview-seek").unwrap();
        runtime.pointer_down(x - 50.0, y);
        runtime.pointer_move(x, y);
        runtime.frame(0.3);
        assert!(runtime.elements().iter().any(|el| el.text.as_deref() == Some("1:00 / 2:00")));
        runtime.pointer_up(x, y);
    }

    #[test]
    fn preview_loads_a_compact_waveform_beside_the_artwork_even_while_paused() {
        use crate::{audio_ui::PreviewTrack, library, ui};
        use rune::Env;
        use std::sync::mpsc;

        let directory = tempfile::tempdir().unwrap();
        let db = directory.path().join("preview.sqlite");
        crate::catalog::seed_user_tracks(&db, &[]).unwrap();
        let path = directory.path().join("preview.wav");
        library::tests::write_click_track(File::create(&path).unwrap());
        let mut runtime = rune::App::new(ui::spec())
            .on_key_capture(ui::commands::capture)
            .init(move || ui::App::new(catalog::open(&db)))
            .headless_runtime((640.0, 480.0), Env::default());
        runtime.frame(0.0);

        let (sender, completed) = mpsc::channel();
        runtime.state.audio.waker = Some(Arc::new(move || {
            let _ = sender.send(());
        }));
        let (player, _source) = Player::new();
        player.append(rodio::source::SineWave::new(440.0));
        player.pause();
        runtime.state.audio.set_preview_for_test(
            PreviewTrack {
                id: 4660, // A recording with an orchestra portrait.
                playlist_entry: None,
                as_cortina: false,
            },
            Playing {
                title: "Preview waveform test".into(),
                path,
                player,
                duration: Some(Duration::from_secs(1)),
                speed: NORMAL_SPEED,
                initial_position: Duration::ZERO,
                start: Duration::ZERO,
                range: Some(Duration::from_secs(1)..Duration::from_secs(2)),
            },
        );
        runtime.state.notify("Morceau ajouté à la tanda");
        runtime.frame(0.3);
        completed.recv_timeout(Duration::from_secs(5)).unwrap();
        runtime.frame(0.3);

        let ([_, player_top, _, _], _) = runtime.presented("preview-player").unwrap();
        let ([_, sidebar_top, _, sidebar_height], _) =
            runtime.presented("music-playlist-sidebar").unwrap();
        assert!((sidebar_top + sidebar_height - player_top).abs() <= 1.0);
        let ([_, top, _, height], _) = runtime.presented("operation-1").unwrap();
        assert!(top + height <= player_top - 15.0);
        let ([art_x, art_y, art_width, art_height], _) =
            runtime.presented("preview-player-artwork").unwrap();
        let ([wave_x, wave_y, wave_width, wave_height], _) =
            runtime.presented("preview-waveform").unwrap();
        let ([seek_x, _, seek_width, _], _) = runtime.presented("seek-0").unwrap();
        assert!((wave_x - (art_x + art_width) - 8.0).abs() <= 1.0);
        assert!((wave_y + wave_height / 2.0 - (art_y + art_height / 2.0)).abs() <= 1.0);
        assert!((wave_width - 122.88).abs() <= 1.0 && seek_x >= wave_x + wave_width);
        assert!(seek_width > 3.0 * wave_width && seek_x + seek_width <= 640.0);
        let label = runtime.state.language().tr(
            "Audio waveform",
            "Forme d’onde audio",
            "Forma de onda de audio",
        );
        assert!(runtime
            .accessibility_tree()
            .nodes
            .iter()
            .any(|(_, node)| node.label() == Some(label)));
        // An unidentified recording still gets the logo and keeps the waveform in place.
        runtime.update(|app, _| {
            let (player, _source) = Player::new();
            player.pause();
            app.audio.set_preview_for_test(
                PreviewTrack { id: i64::MAX, playlist_entry: None, as_cortina: false },
                Playing {
                    title: "Unknown".into(),
                    path: directory.path().join("preview.wav"),
                    player,
                    duration: Some(Duration::from_secs(2)),
                    speed: NORMAL_SPEED,
                    initial_position: Duration::ZERO,
                    start: Duration::ZERO,
                    range: None,
                },
            );
        });
        runtime.frame(0.3);
        assert!(runtime.presented("preview-player-artwork").is_some());
        let ([new_x, ..], _) = runtime.presented("preview-waveform").unwrap();
        assert!((wave_x - new_x).abs() <= 1.);
        runtime.update(|app, tx| {
            ui::commands::capture(app, &rune::KeyEvent {
                key: rune::Key::Command('p'),
                mods: rune::Mods { cmd: true, ..Default::default() },
            }, tx);
        });
        runtime.frame(0.3);
        for key in ["command-waveform", "command-audio-Ending", "command-transport", "command-search"] {
            assert!(runtime.find(key).is_some(), "{key}");
        }
        let volume = |rt: &rune::Runtime<ui::App>, mode| rt.state.catalog.as_ref().unwrap().1.audio_volume(mode);
        let broadcast = volume(&runtime, PlaybackMode::Broadcast);
        let preview = volume(&runtime, PlaybackMode::Preview);
        let space = rune::KeyEvent {
            key: rune::Key::Text(" ".into()),
            mods: Default::default(),
        };
        runtime.key(space.clone());
        runtime.frame(0.3);
        assert!(runtime.state.audio.preview_track().is_some());
        runtime.click("command-audio-Quieter");
        assert_eq!(volume(&runtime, PlaybackMode::Preview), preview.saturating_sub(5));
        assert_eq!(volume(&runtime, PlaybackMode::Broadcast), broadcast);
        runtime.update(|_, tx| tx.focus("command-transport", true));
        runtime.frame(0.3);
        runtime.key(space);
        runtime.frame(0.3);
        assert!(runtime.state.audio.preview_track().is_none());
        assert!(runtime.find("command-search").is_some());
    }

    #[test]
    fn disconnected_preview_uses_system_output_without_rerouting_broadcast() {
        let resolve = |mode, requested, available, system| {
            resolve_output(requested, mode, |_| available, || system, Language::French)
        };
        assert_eq!(
            resolve(PlaybackMode::Preview, Some("headphones"), None, Some("speakers")),
            Ok(("speakers", true)),
        );
        assert_eq!(
            resolve(PlaybackMode::Preview, Some("headphones"), Some("headphones"), Some("speakers")),
            Ok(("headphones", false)),
        );
        assert_eq!(
            resolve(PlaybackMode::Broadcast, None, None, Some("speakers")),
            Ok(("speakers", false)),
        );
        assert!(resolve(PlaybackMode::Broadcast, Some("mixer"), None, Some("speakers")).is_err());
        assert!(resolve(PlaybackMode::Preview, Some("headphones"), None, None).is_err());
    }

    #[test]
    fn player_controls_save_independent_volumes_and_broadcast_eq() {
        use crate::{audio_ui::PreviewTrack, ui};
        use rune::{
            a11y::{Action, ActionData},
            Env,
        };

        let directory = tempfile::tempdir().unwrap();
        let db_path = directory.path().join("audio-settings.sqlite");
        fs::write(&db_path, include_bytes!("../tandalibredb.sqlite")).unwrap();
        let catalog = catalog::open(&db_path);
        assert_eq!(
            catalog.as_ref().unwrap().1.audio_volume(PlaybackMode::Broadcast),
            70
        );
        let mut app = ui::App::new(catalog);
        let (player, _source) = Player::new();
        player.append(rodio::source::SineWave::new(440.0));
        app.audio.set_preview_for_test(
            PreviewTrack {
                id: 1,
                playlist_entry: None,
                as_cortina: false,
            },
            Playing {
                title: "Preview track".into(),
                path: directory.path().join("preview.wav"),
                player,
                duration: None,
                speed: NORMAL_SPEED,
                initial_position: Duration::ZERO,
                start: Duration::ZERO,
                range: None,
            },
        );
        let mut runtime = rune::App::new(ui::spec())
            .init(move || app)
            .headless_runtime((640.0, 480.0), Env::default());
        runtime.frame(0.0);
        let (x, y) = runtime.find("t-broadcast").unwrap();
        runtime.pointer_down(x, y);
        runtime.pointer_up(x, y);
        runtime.frame(0.3);

        assert!(runtime.find("broadcast-volume-popover-trigger").is_none());
        let (x, y) = runtime.find("broadcast-volume").unwrap();
        runtime.pointer_down(x, y);
        runtime.frame(0.3);
        let (_, settings) = runtime.state.catalog.as_ref().unwrap();
        assert!((1..100).contains(&settings.audio_volume(PlaybackMode::Broadcast)));
        assert_eq!(settings.audio_volume(PlaybackMode::Preview), 100);
        runtime.pointer_up(x, y);
        runtime.frame(0.3);

        let (_, settings) = runtime.state.catalog.as_ref().unwrap();
        let broadcast_volume = settings.audio_volume(PlaybackMode::Broadcast);
        assert!((1..100).contains(&broadcast_volume));
        let set_slider = |runtime: &mut rune::Runtime<ui::App>, key, value| {
            assert!(runtime.accessibility_action(
                key,
                Action::SetValue,
                Some(ActionData::NumericValue(value)),
            ));
            runtime.frame(0.3);
        };
        assert!(runtime.find("preview-volume").is_none());
        let (x, y) = runtime.find("preview-volume-popover-trigger").unwrap();
        runtime.pointer_down(x, y);
        runtime.pointer_up(x, y);
        runtime.frame(0.3);
        set_slider(&mut runtime, "preview-volume", 35.0);
        runtime.pointer_down(x, y);
        runtime.pointer_up(x, y);
        runtime.frame(0.3);
        assert!(runtime.find("preview-volume").is_none());
        assert!(runtime.find("broadcast-bass").is_none());
        let (x, y) = runtime.find("broadcast-eq-button").unwrap();
        runtime.pointer_down(x, y);
        runtime.pointer_up(x, y);
        runtime.frame(0.3);
        set_slider(&mut runtime, "broadcast-bass", 6.0);
        set_slider(&mut runtime, "broadcast-treble", -4.0);

        let (_, settings) = catalog::open(&db_path).unwrap();
        assert_eq!(
            settings.audio_volume(PlaybackMode::Broadcast),
            broadcast_volume
        );
        assert_eq!(settings.audio_volume(PlaybackMode::Preview), 35);
        assert_eq!(settings.broadcast_eq(), [6, 0, -4]);

        assert!(runtime.accessibility_action("broadcast-eq-reset", Action::Click, None));
        runtime.frame(0.3);
        let (_, settings) = catalog::open(&db_path).unwrap();
        assert_eq!(settings.broadcast_eq(), [0; 3]);
        assert_eq!(
            settings.audio_volume(PlaybackMode::Broadcast),
            broadcast_volume
        );

        runtime.pointer_down(x, y);
        runtime.pointer_up(x, y);
        runtime.frame(0.3);
        assert!(runtime.find("broadcast-bass").is_none());
        let (x, y) = runtime.find("settings").unwrap();
        runtime.pointer_down(x, y);
        runtime.pointer_up(x, y);
        runtime.frame(0.3);
        assert!(runtime.state.catalog.as_ref().unwrap().1.normalize_playback());
        assert!(runtime.accessibility_action("normalize-playback", Action::Click, None));
        runtime.frame(0.3);
        assert!(!catalog::open(&db_path).unwrap().1.normalize_playback());
    }

    #[test]
    fn preview_menu_adds_the_playing_version_to_a_playlist_and_tanda() {
        use crate::{audio_ui::PreviewTrack, ui};
        use rune::Env;

        let directory = tempfile::tempdir().unwrap();
        let db_path = directory.path().join("preview.sqlite");
        crate::catalog::seed_user_tracks(&db_path, &[2, 3]).unwrap();
        let db = catalog::connect(&db_path).unwrap();
        db.execute_batch(
            "BEGIN;
             UPDATE builtin_tracks SET title = 'Test preview', is_local = 1 WHERE id = 1;
             UPDATE tracks SET title = 'Test preview', is_local = 1 WHERE id IN (2, 3);
             UPDATE tracks SET file_path = '/music/first.wav' WHERE id = 2;
             UPDATE tracks SET is_cortina = 0, file_path = '/music/second.wav' WHERE id = 3;
             INSERT INTO playlists (id, name) VALUES
                 (10, 'Preview playlist'), (11, 'Same version'), (12, 'Other version');
             INSERT INTO playlist_tracks (playlist_id, track_id, position) VALUES
                 (11, 3, 1), (12, 2, 1);
             INSERT INTO tandas (id, title, musical_type_id) VALUES (10, 'Preview tanda', 1);
             INSERT INTO tanda_tracks (tanda_id, track_id, position) VALUES (10, 2, 1);
             COMMIT;",
        )
        .unwrap();

        let mut runtime = rune::App::new(ui::spec())
            .init(move || ui::App::new(catalog::open(&db_path)))
            .headless_runtime((640.0, 480.0), Env::default());
        runtime.frame(0.0);
        let click = |runtime: &mut rune::Runtime<ui::App>, key: &str| {
            let (x, y) = runtime
                .find(key)
                .unwrap_or_else(|| panic!("Missing control: {key}"));
            runtime.pointer_down(x, y);
            runtime.pointer_up(x, y);
            runtime.frame(0.3);
        };
        click(&mut runtime, "t-music");
        let weight = |runtime: &rune::Runtime<ui::App>, name| {
            runtime
                .elements()
                .into_iter()
                .find(|element| {
                    element.path.contains("/select-playlist/")
                        && element.text.as_deref() == Some(name)
                })
                .and_then(|element| element.text_style)
                .unwrap()
                .weight
        };
        let normal_weight = weight(&runtime, "Same version");

        let (player, _source) = Player::new();
        player.append(rodio::source::SineWave::new(440.0));
        runtime.state.audio.set_preview_for_test(
            PreviewTrack {
                id: 1,
                playlist_entry: None,
                as_cortina: false,
            },
            Playing {
                title: "Test preview".into(),
                path: PathBuf::from("/music/second.wav"),
                player,
                duration: None,
                speed: NORMAL_SPEED,
                initial_position: Duration::ZERO,
                start: Duration::ZERO,
                range: None,
            },
        );
        runtime.frame(0.3);
        assert_eq!(weight(&runtime, "Same version"), 700.0);
        assert_eq!(weight(&runtime, "Other version"), normal_weight);
        assert_eq!(weight(&runtime, "Preview playlist"), normal_weight);

        crate::music_ui::right_click_track(&mut runtime, "preview-track-actions-trigger");
        for key in [
            "music-menu-create-playlist",
            "music-menu-edit-track",
            "music-menu-youtube",
            "music-menu-reveal",
            "music-menu-delete-track",
        ] {
            assert!(runtime.find(key).is_some(), "Missing control: {key}");
        }
        assert!(runtime.find("music-menu-spotify").is_none());
        click(&mut runtime, "music-menu-add-existing");
        click(&mut runtime, "music-add-to-10");
        let (_, settings) = runtime.state.catalog.as_mut().unwrap();
        let playlists = settings.playlists().unwrap();
        let playlist = playlists
            .items
            .iter()
            .find(|playlist| playlist.id == 10)
            .unwrap();
        assert_eq!(playlist.tracks.len(), 1);
        assert_eq!(playlist.tracks[0].track, 3);
        assert_eq!(weight(&runtime, "Preview playlist"), 700.0);

        click(&mut runtime, "t-broadcast");
        crate::music_ui::right_click_track(&mut runtime, "preview-track-actions-trigger");
        let (_, tanda_y) = runtime.find("music-menu-add-tanda").unwrap();
        let (_, playlist_y) = runtime.find("music-menu-add-existing").unwrap();
        assert!(tanda_y < playlist_y);
        assert!(runtime.find("music-menu-reveal").is_some());
        assert!(runtime.find("music-menu-delete-track").is_none());
        click(&mut runtime, "music-menu-add-tanda");
        click(&mut runtime, "tanda-add-choice-10");
        click(&mut runtime, "tanda-add-submit");
        let (_, settings) = runtime.state.catalog.as_ref().unwrap();
        let added_track: i64 = settings
            .db
            .query_row(
                "SELECT track_id FROM tanda_tracks WHERE tanda_id = 10 AND position = 2",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(added_track, 3);
        click(&mut runtime, "t-music");
        click(&mut runtime, "close-player");
        assert_eq!(weight(&runtime, "Same version"), normal_weight);
        assert_eq!(weight(&runtime, "Preview playlist"), normal_weight);
    }

    #[test]
    fn preview_speed_updates_live_and_broadcast_uses_the_saved_speed() {
        use crate::{audio_ui::PreviewTrack, broadcast, ui};
        use rune::{
            a11y::{Action, ActionData},
            Env, Runtime,
        };

        let directory = tempfile::tempdir().unwrap();
        let db_path = directory.path().join("preview.sqlite");
        crate::catalog::seed_user_tracks(&db_path, &[1]).unwrap();
        let (_, settings) = catalog::open(&db_path).unwrap();
        settings.db.execute(
            "UPDATE tracks SET is_local = 1 WHERE id = 1", [],
        ).unwrap();
        let audio_path = directory.path().join("preview.wav");
        settings
            .set_track_audio(1, catalog::TrackAudio { speed: 104, ..Default::default() }, None)
            .unwrap();
        let app_path = db_path.clone();
        let mut runtime = rune::App::new(ui::spec())
            .init(move || ui::App::new(catalog::open(&app_path)))
            .headless_runtime((640.0, 480.0), Env::default());
        let click = |runtime: &mut Runtime<ui::App>, key: &str| {
            let (x, y) = runtime
                .find(key)
                .unwrap_or_else(|| panic!("Missing control: {key}"));
            runtime.pointer_down(x, y);
            runtime.pointer_up(x, y);
            runtime.frame(0.3);
        };
        let set_preview = |runtime: &mut Runtime<ui::App>, speed| {
            let (player, _) = Player::new();
            runtime.state.audio.set_preview_for_test(
                PreviewTrack {
                    id: 1,
                    playlist_entry: None,
                    as_cortina: false,
                },
                Playing {
                    title: "Test preview".into(),
                    path: audio_path.clone(),
                    player,
                    duration: None,
                    speed,
                    initial_position: Duration::ZERO,
                    start: Duration::ZERO,
                    range: None,
                },
            );
            runtime.frame(0.3);
        };

        let add = "preview-add-to-broadcast";
        set_preview(&mut runtime, 104);
        assert!(runtime.find("preview-speed-popover-trigger").is_none());
        click(&mut runtime, add);
        assert_eq!(runtime.state.audio.broadcast.entries.len(), 1);
        click(&mut runtime, add);

        let entries = broadcast::read_entries(&settings.db).unwrap();
        assert!(entries.iter().map(|entry| entry.speed).eq([104, 104]));
        assert!(entries
            .iter()
            .all(|entry| entry.track == 1 && entry.path.as_deref() == Some(audio_path.as_path())));
        click(&mut runtime, "preview-track-equalizer");
        click(&mut runtime, "track-tab-playback");
        assert!(runtime.accessibility_action(
            "track-audio-speed",
            Action::SetValue,
            Some(ActionData::NumericValue(120.0)),
        ));
        runtime.frame(0.3);
        assert_eq!(runtime.state.audio.preview_speed_for_test(), Some(120));
        assert_eq!(settings.track_audio(1).unwrap().speed, 104);
        let entries = broadcast::read_entries(&settings.db).unwrap();
        assert!(entries.iter().map(|entry| entry.speed).eq([104, 104]));
        click(&mut runtime, "music-track-edit-dialog/header/close");
        assert_eq!(runtime.state.audio.preview_speed_for_test(), Some(104));

        click(&mut runtime, "preview-track-equalizer");
        click(&mut runtime, "track-tab-playback");
        click(&mut runtime, "track-audio-reset");
        assert_eq!(runtime.state.audio.preview_speed_for_test(), Some(100));
        click(&mut runtime, "music-track-save");
        assert_eq!(runtime.state.audio.preview_speed_for_test(), Some(100));
        let entries = broadcast::read_entries(&settings.db).unwrap();
        assert!(entries.iter().map(|entry| entry.speed).eq([100, 100]));
    }

    #[test]
    fn preview_navigates_playlists_and_tandas_in_saved_order() {
        use crate::{
            audio_ui::{PreviewSource, PreviewTrack},
            ui,
        };
        use rune::{Env, Runtime};

        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("preview.sqlite");
        crate::catalog::seed_user_tracks(&path, &[1, 2, 3]).unwrap();
        let (_, settings) = catalog::open(&path).unwrap();
        settings
            .db
            .execute_batch(
                "UPDATE tracks SET is_local = 1 WHERE id IN (1, 2, 3);
                 UPDATE tracks SET title = 'First in playlist' WHERE id = 2;
                 UPDATE tracks SET title = 'Second in playlist' WHERE id = 1;
                 UPDATE tracks SET title = 'Cortina in playlist', is_cortina = 1 WHERE id = 3;
                 INSERT INTO playlists (id, name, icon)
                 VALUES (21, 'Preview test', 'headphones'), (22, 'Other playlist', NULL);
                 INSERT INTO playlist_tracks (rowid, playlist_id, position, track_id)
                 VALUES (41, 21, 1, 2), (43, 21, 2, 3), (42, 21, 3, 1), (44, 22, 1, 1);
                 BEGIN;
                 INSERT INTO tandas (id, title, musical_type_id)
                 SELECT 41, 'Preview test tanda', min(id) FROM musical_types;
                 INSERT INTO tanda_tracks (tanda_id, position, track_id)
                 VALUES (41, 1, 2), (41, 2, 1);
                 COMMIT;",
            )
            .unwrap();
        let mut runtime = rune::App::new(ui::spec())
            .on_key_capture(ui::commands::capture)
            .init(move || ui::App::new(catalog::open(&path)))
            .headless_runtime((640.0, 600.0), Env::default());
        let press = |runtime: &mut Runtime<ui::App>, key| {
            runtime.key(rune::KeyEvent { key, mods: rune::Mods::default() });
            runtime.frame(0.3);
        };
        let space = || rune::Key::Text(" ".into());
        runtime.frame(0.0);
        let click = |runtime: &mut Runtime<ui::App>, key: &str| {
            let (x, y) = runtime.find(key).unwrap_or_else(|| panic!("missing {key}"));
            runtime.pointer_down(x, y);
            runtime.pointer_up(x, y);
            runtime.frame(0.3);
        };
        let has_notice = |runtime: &Runtime<ui::App>, title: &str| {
            runtime
                .accessibility_tree()
                .nodes
                .iter()
                .any(|(_, node)| node.description() == Some(title))
        };
        let has_button_label = |runtime: &Runtime<ui::App>, label: &str| {
            runtime
                .accessibility_tree()
                .nodes
                .iter()
                .any(|(_, node)| node.label() == Some(label))
        };
        click(&mut runtime, "t-music");
        click(&mut runtime, "music-playlist-root-21/select-playlist");
        runtime.update(|app, _| {
            app.music.search_mut(app.active_tab).query.text = "Second in playlist".into();
        });
        runtime.frame(0.3);
        assert!(runtime.find("music-playlist-track-41").is_none());
        click(&mut runtime, "playlist-preview");
        assert!(has_notice(&runtime, "First in playlist"));

        // Simulate playback without a system audio device.
        let simulate_playback = |runtime: &mut Runtime<ui::App>, id, entry: Option<i64>, title: &str| {
            let (player, source) = Player::new();
            player
                .append(rodio::source::SineWave::new(440.0).take_duration(Duration::from_millis(1)));
            runtime.update(|app, _| {
                app.audio.set_preview_for_test(
                    PreviewTrack {
                        id,
                        playlist_entry: entry.map(|entry| (21, entry)),
                        as_cortina: false,
                    },
                    Playing {
                        title: title.into(),
                        path: directory.path().join("track.wav"),
                        player,
                        duration: Some(Duration::from_secs(180)),
                        speed: NORMAL_SPEED,
                        initial_position: Duration::ZERO,
                        start: Duration::ZERO,
                        range: None,
                    },
                );
            });
            source
        };
        let mut source = simulate_playback(&mut runtime, 2, Some(41), "First in playlist");
        click(&mut runtime, "audio-notice-dialog/header/close");
        let disabled = |runtime: &Runtime<ui::App>, label: &str| {
            let tree = runtime.accessibility_tree();
            let (_, node) = tree
                .nodes
                .iter()
                .find(|(_, node)| node.label() == Some(label))
                .unwrap_or_else(|| panic!("missing {label}"));
            node.is_disabled()
        };
        let is_highlighted = |runtime: &Runtime<ui::App>, entry| {
            let (catalog, _) = runtime.state.catalog.as_ref().unwrap();
            let track = catalog.find_track(2).unwrap();
            runtime.state.music.is_previewing(track, entry)
        };
        assert!(is_highlighted(&runtime, None));
        assert!(is_highlighted(&runtime, Some((21, 41))));
        assert!(!is_highlighted(&runtime, Some((21, 42))));
        assert!(!has_notice(&runtime, "Second in playlist"));
        assert!(disabled(&runtime, "Previous track"));
        assert!(!disabled(&runtime, "Next track"));
        assert!(has_button_label(&runtime, "Pause preview"));
        click(&mut runtime, "playlist-preview");
        assert!(has_button_label(&runtime, "Resume preview"));
        assert!(has_button_label(&runtime, "Resume"));
        click(&mut runtime, "playlist-preview");
        assert!(has_button_label(&runtime, "Pause preview"));

        source.by_ref().take(1000).for_each(drop);
        runtime.frame(0.3);
        assert!(!is_highlighted(&runtime, None));
        assert!(has_notice(&runtime, "Cortina in playlist"));

        let _source = simulate_playback(&mut runtime, 3, Some(43), "Cortina in playlist");
        click(&mut runtime, "audio-notice-dialog/header/close");
        click(&mut runtime, "preview-next");
        assert!(has_notice(&runtime, "Second in playlist"));

        let frame = "music-playlist-track-42/track-preview-frame";
        assert!(runtime.find(frame).is_none());
        let _source = simulate_playback(&mut runtime, 1, Some(42), "Second in playlist");
        click(&mut runtime, "audio-notice-dialog/header/close");
        assert!(has_button_label(&runtime, "In preview"));
        assert!(runtime.find(frame).is_some());
        click(&mut runtime, "music-select-track-0");
        press(&mut runtime, space());
        assert!(has_button_label(&runtime, "Resume"));
        press(&mut runtime, space());
        assert!(has_button_label(&runtime, "Pause preview"));
        assert_eq!(runtime.state.music.selected_ids(), [1]);
        let playlist_button = "music-playlist-root-21/select-playlist";
        assert!(runtime.find(&format!("{playlist_button}/icon")).is_some());
        let ([indicator_x, _, indicator_width, _], _) = runtime
            .presented(&format!("{playlist_button}/playlist-preview-indicator"))
            .unwrap();
        let ([label_x, _, _, _], _) = runtime
            .presented(&format!("{playlist_button}/playlist-preview-label"))
            .unwrap();
        assert!(indicator_x + indicator_width <= label_x);
        assert!(!disabled(&runtime, "Previous track"));
        assert!(disabled(&runtime, "Next track"));
        click(&mut runtime, "music-playlist-root-22/select-playlist");
        assert!(runtime.find("music-playlist-track-44/track-preview-frame").is_some());
        click(&mut runtime, "music-playlist-root-21/select-playlist");
        click(&mut runtime, "music-playlist-track-42/preview_output");
        assert!(has_button_label(&runtime, "Resume"));
        click(&mut runtime, "transport");
        assert!(has_button_label(&runtime, "Pause preview"));
        click(&mut runtime, "preview-previous");
        assert!(!has_button_label(&runtime, "In preview"));
        assert!(has_notice(&runtime, "Cortina in playlist"));

        click(&mut runtime, "audio-notice-dialog/header/close");
        runtime.update(|app, _| {
            let (_, settings) = app.catalog.as_ref().unwrap();
            app.audio.play_preview(
                PreviewSource::Broadcast(1),
                PreviewTrack {
                    id: 1,
                    playlist_entry: Some((21, 42)),
                    as_cortina: false,
                },
                "Second in playlist".into(),
                directory.path().join("track.wav"),
                settings,
            );
        });
        runtime.frame(0.3);
        click(&mut runtime, "audio-notice-dialog/header/close");
        assert!(runtime.find("transport").is_some());
        assert!(runtime.find("preview-previous").is_none());
        assert!(runtime.find("preview-next").is_none());

        // A preview launched from a single row can navigate the saved playlist,
        // including tracks hidden by the search.
        runtime.update(|app, _| app.audio.clear_preview());
        runtime.frame(0.3);
        click(&mut runtime, "music-playlist-track-42/preview_output");
        let _source = simulate_playback(&mut runtime, 1, Some(42), "Second in playlist");
        runtime.update(|app, _| crate::audio_ui::close_dialog(app));
        runtime.frame(0.3);
        let (previous_x, _) = runtime.find("preview-previous").unwrap();
        let (transport_x, _) = runtime.find("transport").unwrap();
        let (next_x, _) = runtime.find("preview-next").unwrap();
        assert!(previous_x < transport_x && transport_x < next_x);
        assert!(!disabled(&runtime, "Previous track"));
        assert!(disabled(&runtime, "Next track"));
        click(&mut runtime, "preview-previous");
        assert!(has_notice(&runtime, "Cortina in playlist"));
        let mut source = simulate_playback(&mut runtime, 3, Some(43), "Cortina in playlist");
        click(&mut runtime, "audio-notice-dialog/header/close");
        source.by_ref().take(1000).for_each(drop);
        runtime.frame(0.3);
        assert!(!has_notice(&runtime, "Second in playlist"));
        click(&mut runtime, "preview-next");
        assert!(has_notice(&runtime, "Second in playlist"));

        click(&mut runtime, "audio-notice-dialog/header/close");
        runtime.update(|app, _| app.audio.clear_preview());
        runtime.frame(0.3);
        click(&mut runtime, "t-tandas");
        click(&mut runtime, "tandas-search");
        runtime.key(rune::KeyEvent {
            key: rune::Key::Text("Preview test tanda".into()),
            mods: rune::Mods::default(),
        });
        runtime.frame(0.3);
        runtime.update(|_, tx| tx.blur());
        runtime.frame(0.3);
        press(&mut runtime, rune::Key::Down);
        assert_eq!(runtime.state.commands.tanda, Some(41));
        press(&mut runtime, rune::Key::Enter);
        press(&mut runtime, rune::Key::Down);
        runtime.update(|_, tx| assert!(tx.focus_within("tanda-browse-41-1"), "{:?}", tx.focused_path()));
        press(&mut runtime, space());
        let selected_source = |id| Some(PreviewSource::TandaTrack(Some(41),
            PreviewTrack { id, playlist_entry: None, as_cortina: false }));
        assert!(runtime.state.audio.preview_sequence_source_for_test() == selected_source(1));
        let _source = simulate_playback(&mut runtime, 1, None, "Second in playlist");
        runtime.update(|app, _| crate::audio_ui::close_dialog(app));
        runtime.frame(0.3);
        assert!(!disabled(&runtime, "Previous track"));
        assert!(disabled(&runtime, "Next track"));
        runtime.update(|_, tx| tx.focus("tanda-browse-41-1", true));
        runtime.frame(0.3);
        press(&mut runtime, space());
        assert!(has_button_label(&runtime, "Resume"));
        press(&mut runtime, space());
        assert!(!has_button_label(&runtime, "Resume"));
        press(&mut runtime, rune::Key::Up);
        press(&mut runtime, space());
        assert!(runtime.state.audio.preview_sequence_source_for_test() == selected_source(2));
        runtime.update(|app, _| crate::audio_ui::close_dialog(app));
        runtime.frame(0.3);
        click(&mut runtime, "tanda-41/tanda-track-1/preview");
        let _source = simulate_playback(&mut runtime, 1, None, "Second in playlist");
        runtime.update(|app, _| crate::audio_ui::close_dialog(app));
        runtime.frame(0.3);
        click(&mut runtime, "preview-previous");
        assert!(has_notice(&runtime, "First in playlist"));
    }

    #[test]
    fn space_toggles_preview_even_with_a_broadcast_button_focused() {
        use crate::{audio_ui::PreviewTrack, broadcast::Transport, ui};
        use rune::{Env, Key, KeyEvent, Mods};

        let directory = tempfile::tempdir().unwrap();
        let db_path = directory.path().join("space.sqlite");
        let path = directory.path().join("recording.wav");
        crate::catalog::seed_user_tracks(&db_path, &[]).unwrap();
        let (_, mut settings) = catalog::open(&db_path).unwrap();
        settings.set_language(Language::English).unwrap();

        let mut runtime = rune::App::new(ui::spec())
            .on_key_capture(ui::commands::capture)
            .init(move || ui::App::new(catalog::open(&db_path)))
            .headless_runtime((640.0, 480.0), Env::default());
        runtime.state.active_tab = catalog::Tab::Broadcast;
        let (_, settings) = runtime.state.catalog.as_ref().unwrap();
        let broadcast = &mut runtime.state.audio.broadcast;
        broadcast.add(settings, 1, &path).unwrap();
        let (broadcast_player, _broadcast_source) = Player::new();
        broadcast_player.append(rodio::source::SineWave::new(440.0));
        broadcast.playback.playing = Some(Playing {
            title: "Broadcast track".into(),
            path: path.clone(),
            player: broadcast_player,
            duration: None,
            speed: NORMAL_SPEED,
            initial_position: Duration::ZERO,
            start: Duration::ZERO,
            range: None,
        });
        broadcast.transport = Transport::Playing {
            id: broadcast.entries[0].id,
            fade: None,
            paused_at: None,
        };
        runtime.frame(0.0);
        runtime.update(|_, tx| tx.focus("broadcast-pause", true));
        runtime.frame(0.3);

        let space = |runtime: &mut rune::Runtime<ui::App>| {
            runtime.key(KeyEvent {
                key: Key::Text(" ".into()),
                mods: Mods::default(),
            });
            runtime.frame(0.3);
            assert!(!runtime.state.audio.broadcast.is_paused());
        };
        space(&mut runtime);

        let (preview_player, _preview_source) = Player::new();
        preview_player.append(rodio::source::SineWave::new(440.0));
        runtime.state.audio.set_preview_for_test(
            PreviewTrack {
                id: 1,
                playlist_entry: None,
                as_cortina: false,
            },
            Playing {
                title: "Preview track".into(),
                path,
                player: preview_player,
                duration: None,
                speed: NORMAL_SPEED,
                initial_position: Duration::ZERO,
                start: Duration::ZERO,
                range: None,
            },
        );
        runtime.frame(0.3);
        let preview_is_paused = |runtime: &rune::Runtime<ui::App>| {
            runtime
                .accessibility_tree()
                .nodes
                .iter()
                .any(|(_, node)| node.label() == Some("Resume"))
        };

        space(&mut runtime);
        assert!(preview_is_paused(&runtime));
        runtime.update(|_, tx| tx.blur());
        runtime.frame(0.3);
        space(&mut runtime);
        assert!(!preview_is_paused(&runtime));
        runtime.update(|app, _| {
            let queue = &mut app.audio.broadcast;
            let (_, settings) = app.catalog.as_ref().unwrap();
            queue.add(settings, 2, &directory.path().join("other.wav")).unwrap();
            let id = queue.entries[0].id;
            app.commands.queue_card = Some(id);
            app.commands.queue_track = Some(id);
            app.audio.set_broadcast_preview_for_test(id);
        });
        runtime.frame(0.3);
        space(&mut runtime);
        assert!(preview_is_paused(&runtime));
        space(&mut runtime);
        assert!(!preview_is_paused(&runtime));
        runtime.update(|app, _| app.commands.queue_track = Some(app.audio.broadcast.entries[1].id));
        space(&mut runtime);
        assert!(runtime.find("audio-notice-dialog/header/close").is_some());
        let queue = &runtime.state.audio.broadcast;
        assert_eq!(queue.current(), Some(queue.entries[0].id));
    }

    #[test]
    fn broadcast_waits_at_natural_end_and_bypasses_the_gap_on_manual_transitions() {
        use crate::broadcast::{Broadcast, Transport};
        use std::time::Instant;

        let directory = tempfile::tempdir().unwrap();
        let db = directory.path().join("broadcast.sqlite");
        crate::catalog::seed_user_tracks(&db, &[]).unwrap();
        let (_, settings) = catalog::open(&db).unwrap();
        let mut queue = Broadcast::default();
        queue.trim_silence = false;
        let missing = directory.path().join("missing.wav");
        for track in [1, 2, 3] {
            queue.add(&settings, track, &missing).unwrap();
        }
        let (mut tx, now) = (rune::Tx::default(), Instant::now());
        let (player, _source) = Player::new();
        queue.playback.playing = Some(Playing {
            title: String::new(),
            path: missing.clone(),
            player,
            duration: None,
            speed: NORMAL_SPEED,
            initial_position: Duration::ZERO,
            start: Duration::ZERO,
            range: None,
        });
        queue.transport = Transport::Playing {
            id: queue.entries[0].id,
            fade: None,
            paused_at: None,
        };
        assert!(queue.poll(&settings, now, &mut tx));
        assert!(
            matches!(queue.transport, Transport::Waiting(until) if until == now + Duration::from_secs(2))
        );
        assert!(queue.entries[0].played);
        assert!(queue.poll(&settings, now + Duration::from_secs(1), &mut tx));
        assert_eq!(queue.previous(), Some(queue.entries[0].id));
        queue.toggle_pause(now + Duration::from_secs(1), &mut tx);
        assert!(
            matches!(queue.transport, Transport::PausedGap(remaining) if remaining == Duration::from_secs(1))
        );
        assert!(!queue.poll(&settings, now + Duration::from_secs(5), &mut tx));
        queue.toggle_pause(now + Duration::from_secs(5), &mut tx);
        assert!(
            matches!(queue.transport, Transport::Waiting(until) if until == now + Duration::from_secs(6))
        );
        queue.skip(&settings, false, now + Duration::from_secs(1), &mut tx);
        assert!(matches!(queue.transport, Transport::Idle));
        assert!(queue.error.is_some()); // The requested next track was attempted immediately.
        let history = settings
            .db
            .query_row(
                "SELECT play_count, last_played_at FROM builtin_tracks WHERE id = 2",
                [],
                |row| Ok((row.get::<_, i64>(0)?, row.get::<_, Option<String>>(1)?)),
            )
            .unwrap();
        assert_eq!(history, (0, None));

        let (player, _source) = Player::new();
        player.append(rodio::source::SineWave::new(440.0));
        queue.playback.playing = Some(Playing {
            title: String::new(),
            path: missing,
            player,
            duration: None,
            speed: NORMAL_SPEED,
            initial_position: Duration::ZERO,
            start: Duration::ZERO,
            range: None,
        });
        queue.transport = Transport::Playing {
            id: queue.entries[1].id,
            fade: None,
            paused_at: None,
        };
        queue.skip(&settings, true, now, &mut tx);
        queue.poll(&settings, now + Duration::from_millis(1500), &mut tx);
        assert_eq!(
            queue.playback.playing.as_ref().unwrap().player.volume(),
            0.35
        );
        queue.toggle_pause(now + Duration::from_millis(1500), &mut tx);
        queue.poll(&settings, now + Duration::from_secs(3), &mut tx);
        assert!(!queue.entries[1].played);
        queue.toggle_pause(now + Duration::from_secs(5), &mut tx);
        queue.poll(&settings, now + Duration::from_millis(6500), &mut tx);
        assert!(queue.entries[1].played);
        assert!(!queue.entries[2].played);
        assert!(matches!(queue.transport, Transport::Idle));
        assert!(queue.error.is_some());
    }

    #[test]
    fn broadcast_can_pause_at_the_end_of_a_tanda_and_keeps_the_next_track_pending() {
        use crate::{broadcast::Transport, ui};
        use rune::Env;

        let directory = tempfile::tempdir().unwrap();
        let db = directory.path().join("pause.sqlite");
        crate::catalog::seed_user_tracks(&db, &[]).unwrap();
        let mut app = ui::App::new(catalog::open(&db));
        let (_, settings) = app.catalog.as_ref().unwrap();
        settings.db.execute("UPDATE builtin_tracks SET is_cortina = 0 WHERE id IN (1, 2, 3)", []).unwrap();
        let path = directory.path().join("recording.wav");
        let queue = &mut app.audio.broadcast;
        queue.trim_silence = false;
        queue.add_tanda(settings, &[(1, &path), (2, &path)], None).unwrap();
        queue.add_tanda(settings, &[(3, &path)], None).unwrap();
        let [first, last, next] = std::array::from_fn(|index| queue.entries[index].id);
        let now = std::time::Instant::now();
        let (player, _source) = Player::new();
        let playing = |player| Playing {
            title: "Test track".into(),
            path: path.clone(),
            player,
            duration: Some(Duration::from_secs(2)),
            speed: NORMAL_SPEED,
            initial_position: Duration::ZERO,
            start: Duration::ZERO,
            range: None,
        };
        queue.playback.playing = Some(playing(player));
        queue.transport = Transport::Playing { id: first, fade: None, paused_at: None };
        assert!(queue.poll(settings, now, &mut rune::Tx::default()));
        assert!(!queue.collapsed_tandas.contains(&first));
        let (player, _source) = Player::new();
        player.append(rodio::source::SineWave::new(440.0));
        queue.playback.playing = Some(playing(player));
        queue.transport = Transport::Playing { id: last, fade: None, paused_at: None };
        app.active_tab = catalog::Tab::Broadcast;
        let mut runtime = rune::App::new(ui::spec())
            .init(move || app)
            .headless_runtime((850.0, 620.0), Env::default());
        runtime.frame(0.0);
        let click = |runtime: &mut rune::Runtime<ui::App>, key| {
            let (x, y) = runtime.find(key).unwrap_or_else(|| panic!("missing {key}"));
            runtime.pointer_down(x, y);
            runtime.pointer_up(x, y);
            runtime.frame(0.3);
        };
        click(&mut runtime, "broadcast-pause");
        let elements = runtime.elements();
        let menu = elements.iter()
            .find(|el| el.key.as_deref() == Some("broadcast-pause-options-menu"))
            .unwrap();
        let player = runtime.state.panel_kit(crate::appearance::Role::Surface);
        assert!(crate::appearance::contrast(menu.fill, player.c.layer_01) >= 4.5);
        click(&mut runtime, "broadcast-pause-after-track");
        assert_eq!(runtime.state.audio.broadcast.pause_after, Some(last));
        click(&mut runtime, "broadcast-pause");
        click(&mut runtime, "broadcast-pause-after-track");
        assert_eq!(runtime.state.audio.broadcast.pause_after, None);
        click(&mut runtime, "broadcast-pause");
        click(&mut runtime, "broadcast-pause-after-track");
        runtime.update(move |app, tx| {
            let queue = &mut app.audio.broadcast;
            let (_, settings) = app.catalog.as_ref().unwrap();
            queue.playback.playing.as_mut().unwrap().player = Player::new().0;
            assert!(queue.poll(settings, now, tx));
        });
        let queue = &runtime.state.audio.broadcast;
        assert!(matches!(queue.transport, Transport::PausedGap(left) if left == Duration::from_secs(2)));
        assert!(queue.collapsed_tandas.contains(&first));
        assert_eq!(queue.next().unwrap().id, next);
        assert_eq!(
            queue.timing(now + Duration::from_secs(10), |_| Some(Duration::from_secs(2))),
            (Some(Duration::from_secs(10)), Some(Duration::from_secs(4))),
        );
        runtime.update(move |app, _| {
            let queue = &mut app.audio.broadcast;
            let (_, settings) = app.catalog.as_mut().unwrap();
            queue.edit(settings, crate::broadcast::Edit::Cortina(next, true));
            let timing = queue.timing(now, |entry| {
                assert!(!entry.cortina);
                Some(Duration::from_secs(2))
            });
            assert_eq!(timing, (Some(Duration::from_secs(6)), Some(Duration::ZERO)));
        });
    }

    #[test]
    fn auto_fade_uses_the_cortina_position_and_keeps_the_inter_track_gap() {
        use crate::broadcast::{Broadcast, Edit, Transport};
        use std::time::Instant;

        let directory = tempfile::tempdir().unwrap();
        let db = directory.path().join("broadcast.sqlite");
        crate::catalog::seed_user_tracks(&db, &[]).unwrap();
        let (_, mut settings) = catalog::open(&db).unwrap();
        let mut queue = Broadcast::default();
        let path = directory.path().join("cortina.wav");
        for track in [1, 2] {
            queue.add(&settings, track, &path).unwrap();
        }
        let id = queue.entries[0].id;
        let (player, _source) = Player::new();
        player.append(rodio::source::SineWave::new(440.0));
        queue.playback.playing = Some(Playing {
            title: String::new(),
            path,
            player,
            duration: None,
            speed: NORMAL_SPEED,
            initial_position: Duration::from_secs(10),
            start: Duration::from_secs(40),
            range: None,
        });
        queue.transport = Transport::Playing {
            id,
            fade: None,
            paused_at: None,
        };
        let (mut tx, now) = (rune::Tx::default(), Instant::now());
        settings
            .set_audio_volume(PlaybackMode::Broadcast, 40, false)
            .unwrap();
        queue.edit(&mut settings, Edit::Cortina(id, true));
        queue.poll(&settings, now, &mut tx);
        assert!(matches!(
            queue.transport,
            Transport::Playing { fade: None, .. }
        ));

        queue.toggle_auto_cortina(&settings);
        queue.playback.playing.as_mut().unwrap().start = Duration::from_secs(39);
        queue.poll(&settings, now, &mut tx);
        assert!(matches!(
            queue.transport,
            Transport::Playing { fade: None, .. }
        ));
        queue.playback.playing.as_mut().unwrap().start = Duration::from_secs(40);
        queue.poll(&settings, now, &mut tx);
        queue.poll(&settings, now + Duration::from_millis(1500), &mut tx);
        assert_eq!(
            queue.playback.playing.as_ref().unwrap().player.volume(),
            0.2
        );
        queue.sync_track_audio(&settings, &[1], None, Some(6), false);
        assert!((queue.playback.playing.as_ref().unwrap().player.volume() - 0.399).abs() < 0.001);

        queue.playback.playing.as_mut().unwrap().start = Duration::from_secs(39);
        queue.poll(&settings, now + Duration::from_secs(2), &mut tx);
        assert!(matches!(
            queue.transport,
            Transport::Playing { fade: None, .. }
        ));
        assert!((queue.playback.playing.as_ref().unwrap().player.volume() - 0.798).abs() < 0.001);

        queue.playback.playing.as_mut().unwrap().start = Duration::from_secs(40);
        queue.poll(&settings, now + Duration::from_secs(3), &mut tx);
        queue.poll(&settings, now + Duration::from_secs(6), &mut tx);
        assert!(queue.entries[0].played);
        assert!(
            matches!(queue.transport, Transport::Waiting(until) if until == now + Duration::from_secs(8))
        );
    }

    #[test]
    fn seeks_to_audio_samples_preserving_pause_volume_and_equalizer() {
        use std::io::Write;

        let mut file = tempfile::NamedTempFile::new().unwrap();
        // Mono PCM, 8 kHz: one second of silence followed by one second at half amplitude.
        let wav_header =
            b"RIFF\x24\x7d\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1f\0\0\x80\x3e\0\0\x02\0\x10\0data\x00\x7d\0\0";
        file.write_all(wav_header).unwrap();
        file.write_all(&[0; 16_000]).unwrap();
        file.write_all(&[0, 64].repeat(8000)).unwrap();
        let second_half = Duration::from_millis(1500);
        let mut source =
            PlaybackSource::open(file.path(), 1500, None, None, Language::English).unwrap();
        assert_eq!(source.start, second_half);
        assert_eq!(source.duration, Some(Duration::from_secs(2)));
        assert!(source.decoder.next().unwrap() > 0.49);

        let range = Duration::from_secs(1)..Duration::from_secs(2);
        let mut source =
            PlaybackSource::open(file.path(), 1500, None, Some(range.clone()), Language::English)
                .unwrap();
        assert_eq!(source.start, Duration::from_millis(500));
        assert_eq!(source.duration, Some(Duration::from_secs(1)));
        assert!(source.decoder.next().unwrap() > 0.49);

        let source =
            PlaybackSource::open(file.path(), 500, None, Some(range), Language::English).unwrap();
        assert_eq!(source.start, Duration::from_millis(500));
        assert!(source.range.is_none());
        assert!(PlaybackSource::open(file.path(), 2000, None, None, Language::English).is_err());

        let end = Duration::from_millis(1750);
        let source =
            PlaybackSource::open(file.path(), 1500, Some(1750), None, Language::English).unwrap();
        assert_eq!(source.range, Some(Duration::ZERO..end));
        assert_eq!(source.start, second_half);
        assert_eq!(source.duration, Some(end));
        assert!(
            PlaybackSource::open(file.path(), 1500, Some(1500), None, Language::English).is_err()
        );
        assert!(
            PlaybackSource::open(file.path(), 1500, Some(2001), None, Language::English).is_err()
        );

        let (mixer, mut samples) = rodio::mixer::mixer(rodio::nz!(1), rodio::nz!(8000));
        let mut playing = Playing {
            title: "Seek test".into(),
            path: file.path().to_owned(),
            player: Player::connect_new(&mixer),
            duration: Some(Duration::from_secs(2)),
            speed: NORMAL_SPEED,
            initial_position: Duration::ZERO,
            start: Duration::ZERO,
            range: None,
        };
        playing.player.pause();
        playing.player.set_volume(0.5);

        playing.seek(&mixer, second_half, None, None).unwrap();
        assert!(playing.player.is_paused());
        assert_eq!(playing.player.volume(), 0.5);
        assert_eq!(playing.position(), second_half);
        assert_eq!(samples.next(), Some(0.0));

        playing.player.play();
        assert!(samples
            .by_ref()
            .take(80)
            .any(|sample| (0.20..0.30).contains(&sample)));
        playing.player.set_volume(1.0);
        let end = playing.duration.unwrap();
        playing.seek(&mixer, end, None, None).unwrap();
        for _ in 0..80 {
            samples.next();
        }
        assert!(playing.player.empty());
        assert_eq!(playing.position(), end);

        let equalizer = Equalizer::default();
        equalizer.set([-6, 0, 0]);
        playing.seek(&mixer, second_half, Some(&equalizer), None).unwrap();
        assert!(!playing.player.is_paused());
        let settled = samples.nth(400).unwrap();
        assert!((0.24..0.26).contains(&settled));
    }

    #[test]
    fn finds_audio_recursively_and_prefers_exact_titles() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let orchestra = "Juan D’Arienzo";
        let names = [orchestra.to_owned()];
        fs::create_dir(root.join("Juan D’Arienzo")).unwrap();
        for file in [
            "Juan D’Arienzo/01 - Ché BandoNEÓn - 1944.MP3",
            "Juan D’Arienzo/Che_Bandoneonista.mp3",
            "Juan D’Arienzo/che bandoneon.flac",
            "Juan D’Arienzo/Che bandoneón.txt",
        ] {
            File::create(root.join(file)).unwrap();
        }
        let cancelled = AtomicBool::new(false);
        assert_eq!(
            find_files(
                root,
                "Ché bandonéon",
                orchestra,
                &names,
                &cancelled,
                Language::English
            )
            .unwrap(),
            [
                root.join("Juan D’Arienzo/che bandoneon.flac"),
                root.join("Juan D’Arienzo/01 - Ché BandoNEÓn - 1944.MP3"),
            ]
        );
        assert!(find_files(
            root,
            "Inconnu",
            orchestra,
            &names,
            &cancelled,
            Language::English
        )
        .unwrap()
        .is_empty());
    }

    #[test]
    fn only_offers_versions_identified_as_the_selected_orchestra() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let matches = [
            "De Angelis/Floreal Ruiz/Marioneta.flac",
            "Alfredo De Angelis/MARIONETA - Alfredo De Angelis-Floreal Ruiz-(1943).mp3",
        ];
        for file in matches.into_iter().chain([
            "Alfredo De Angelis/Canaro - Marioneta.mp3",
            "Alfredo De Angelis/Marioneta - Francisco CANARO.mp3",
            "Canaro, Francisco/Marioneta.mp3",
            "francisco-lomuto-amor-y-celos-2006/03 - Marioneta.mp3",
            "Marioneta.wav",
            "Sexteto Fantasma - Marioneta.flac",
        ]) {
            let path = root.join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            File::create(path).unwrap();
        }
        let names =
            ["Alfredo DE ANGELIS", "Francisco CANARO", "Francisco LOMUTO"].map(str::to_owned);
        let cancelled = AtomicBool::new(false);
        assert_eq!(
            find_files(
                root,
                "Marioneta",
                "Alfredo DE ANGELIS",
                &names,
                &cancelled,
                Language::English
            )
            .unwrap(),
            matches.map(|relative| root.join(relative)),
        );
        assert_eq!(
            find_files(
                root,
                "Marioneta",
                "Francisco CANARO",
                &names,
                &cancelled,
                Language::English
            )
            .unwrap(),
            [
                root.join("Canaro, Francisco/Marioneta.mp3"),
                root.join("Alfredo De Angelis/Canaro - Marioneta.mp3"),
                root.join("Alfredo De Angelis/Marioneta - Francisco CANARO.mp3"),
            ],
        );
    }
}
