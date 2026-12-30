use crate::{
    audio::{LoudnessAnalysis, Playback, VolumeNormalization, Waveform, WaveformWindow},
    catalog::{PlaybackMode, Settings, TrackPlayback},
    diagnostics,
    i18n::Language,
    playlist_import::{self, PastOrchestras, PastSet},
    playlists,
    track_color::TrackColor,
    ui::DragViewport,
};
use rune::{Tx, Waker};
use rune_kit::NumberFieldState;
use rusqlite::{params, Connection, OptionalExtension};
use std::{
    collections::{HashMap, HashSet},
    ops::Range,
    path::{Path, PathBuf},
    sync::{
        mpsc::{self, Receiver, TryRecvError},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};

pub(crate) const MAX_SECONDS: u32 = 3600;
const TIMING_KEYS: [&str; 3] = [
    "broadcast_fade_seconds",
    "broadcast_gap_seconds",
    "broadcast_cortina_seconds",
];
const DEFAULT_SECONDS: [u32; 3] = [3, 2, 30];
const AUTO_CORTINA_KEY: &str = "broadcast_auto_cortina";
const TRIM_SILENCE_KEY: &str = "broadcast_trim_silence";

mod alternatives;

#[derive(Clone)]
pub(crate) struct Entry {
    pub id: i64,
    pub track: i64,
    pub title: String,
    display_title: Option<String>,
    pub orchestra_id: i64,
    pub orchestra_name: String,
    pub musical_type_id: i64,
    pub musical_type: String,
    pub color: Option<TrackColor>,
    pub artist: Option<String>,
    pub rating: Option<u8>,
    pub path: Option<PathBuf>,
    pub cortina: bool,
    tanda_start: bool,
    // Consecutive groups sharing a slot are alternatives. Only the chosen
    // group's tracks are active; skipped alternatives are never marked played.
    pub slot: Option<i64>,
    pub active: bool,
    catalog_cortina: bool,
    pub played: bool,
    pub speed: u8,
    pub bpm: Option<f64>,
    pub start_ms: u32,
    pub end_ms: Option<u32>,
    pub audio_modified: bool,
    pub(crate) equalizer: Option<[i8; 3]>,
}

pub(crate) fn graph_groups(entries: &[Entry]) -> impl Iterator<Item = &[Entry]> {
    entries.chunk_by(|left, right| {
        !left.cortina && !right.cortina && !right.tanda_start && left.slot == right.slot
    })
}

pub(crate) fn graph_tandas(entries: &[Entry]) -> impl Iterator<Item = &[Entry]> {
    graph_groups(entries).filter(|group| !group[0].cortina)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum QueueTarget {
    End,
    Before(i64),
    Track { anchor: i64, after: bool },
    Parallel(i64),
}

#[test]
fn dropped_tracks_respect_the_playback_position_and_tanda_boundaries() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("drop.sqlite");
    crate::catalog::seed_user_tracks(&db, &[]).unwrap();
    let (_, settings) = crate::catalog::open(&db).unwrap();
    settings.db.execute("UPDATE builtin_tracks SET is_cortina=0 WHERE id BETWEEN 1 AND 6", []).unwrap();
    let path = dir.path().join("track.wav");
    let mut queue = Broadcast::default();
    queue.add_tanda(&settings, &[(1, &path)], None).unwrap();
    queue.add_tanda(&settings, &[(2, &path), (3, &path)], None).unwrap();
    let anchor = queue.entries[1].id;
    queue.transport = Transport::Preparing(queue.entries[0].id);
    assert!(queue.complete_current(&settings));
    queue.transport = Transport::Preparing(anchor);
    for (after, track) in [(false, 4), (true, 5)] {
        queue.enqueue_tracks(&settings, &[(track, &path)], false, None,
            QueueTarget::Track { anchor, after }).unwrap();
    }
    assert_eq!(queue.current(), Some(anchor));
    assert_eq!(queue.next().unwrap().track, 5);
    assert!(queue.entries[1].played);
    assert!(!queue.entries[3].played);
    let groups: Vec<Vec<_>> = graph_groups(&queue.entries)
        .map(|group| group.iter().map(|e| e.track).collect()).collect();
    assert_eq!(groups, [vec![1], vec![4, 2, 5, 3]]);
    assert!(queue.enqueue_tracks(&settings, &[(6, &path)], false, None,
        QueueTarget::Track { anchor: -1, after: true }).is_err());
    queue.refresh(&settings);
    assert_eq!(queue.entries.len(), 5);
}

#[test]
fn broadcast_insertion_before_the_current_tanda_is_already_played() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("insert.sqlite");
    crate::catalog::seed_user_tracks(&db, &[]).unwrap();
    let (_, settings) = crate::catalog::open(&db).unwrap();
    settings.db.execute(
        "UPDATE builtin_tracks SET is_cortina=0 WHERE id BETWEEN 1 AND 7", [],
    ).unwrap();
    let path = dir.path().join("track.wav");
    let mut queue = Broadcast::default();
    queue.add_tanda(&settings, &[(1, &path)], None).unwrap();
    queue.add_tanda(&settings, &[(2, &path), (3, &path)], None).unwrap();
    queue.add_tanda(&settings, &[(4, &path)], None).unwrap();
    let [first, current, remaining, future] = std::array::from_fn(|i| queue.entries[i].id);
    queue.transport = Transport::Preparing(first);
    assert!(queue.complete_current(&settings));
    queue.transport = Transport::Preparing(current);
    assert_eq!(queue.tanda_end(), Some(remaining));
    assert_eq!(queue.after_next_tanda(), Some(QueueTarget::End));
    queue.enqueue_tracks(
        &settings, &[(5, &path), (6, &path)], true, None, QueueTarget::Before(current),
    ).unwrap();
    assert_eq!(queue.current(), Some(current));
    assert_eq!(queue.next().unwrap().id, remaining);
    assert!(queue.entries[1..3].iter().all(|e| e.played));

    queue.enqueue_tracks(
        &settings, &[(7, &path)], true, None, QueueTarget::Before(future),
    ).unwrap();
    assert_eq!(queue.after_next_tanda(), Some(QueueTarget::Before(future)));
    assert!(queue.complete_current(&settings));
    queue.transport = Transport::Preparing(remaining);
    assert_eq!(queue.next().unwrap().track, 7);
}

pub(crate) struct BroadcastTanda {
    pub title: String,
    pub orchestra: i64,
    pub musical_type: i64,
    pub entries: Vec<Entry>,
}

impl Entry {
    pub(crate) fn playback(&self, settings: &Settings) -> rusqlite::Result<TrackPlayback> {
        let mut playback = settings.track_playback(self.track)?;
        playback.audio.speed = self.speed;
        if let Some(gains) = self.equalizer {
            playback.audio.gains = gains;
        }
        Ok(playback)
    }

    pub fn title(&self, lang: Language) -> &str {
        if let Some(title) = &self.display_title {
            title
        } else if self.title.is_empty() {
            lang.tr("Untitled", "Sans titre", "Sin título")
        } else {
            &self.title
        }
    }

    pub fn label(&self, lang: Language) -> String {
        let title = self.title(lang);
        let credit = self.credit();
        if credit.is_empty() {
            title.to_owned()
        } else {
            format!("{title} — {credit}")
        }
    }

    pub fn credit(&self) -> &str {
        self.artist.as_deref().unwrap_or(if self.catalog_cortina {
            ""
        } else {
            &self.orchestra_name
        })
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Fade {
    start: Instant,
    duration: Duration,
    automatic: bool,
}

impl Fade {
    fn gain(self, now: Instant) -> f32 {
        if self.duration.is_zero() {
            return 0.0;
        }
        let elapsed = now.saturating_duration_since(self.start);
        (1.0 - elapsed.as_secs_f32() / self.duration.as_secs_f32()).max(0.0)
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Edit<'a> {
    Choose(i64),
    Alternative { ids: &'a HashSet<i64>, target: i64 },
    Move {
        ids: &'a HashSet<i64>,
        anchor: i64,
        after: bool,
        whole_tanda: bool,
    },
    Cortina(i64, bool),
    Remove(Removal),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Removal {
    Track(i64),
    Tanda(i64),
    All,
}

#[derive(Default)]
pub(crate) enum Transport {
    #[default]
    Idle,
    Preparing(i64),
    Playing {
        id: i64,
        fade: Option<Fade>,
        paused_at: Option<Instant>,
    },
    Waiting(Instant),
    PausedGap(Duration),
}

pub(crate) struct QueueDrag {
    pub preview_at: Option<[f32; 2]>,
    pub alternative: Option<i64>,
    pub source: i64,
    pub ids: HashSet<i64>,
    pub target: Option<(i64, bool)>,
    pub whole_tanda: bool,
}

#[derive(Default)]
pub(crate) struct History {
    pub sets: Vec<(PathBuf, PastSet)>,
    pub errors: Vec<String>,
    pub preview_path: Option<PathBuf>,
    loading: Option<Receiver<HistoryResult>>,
}

struct HistoryResult {
    sets: Vec<(PathBuf, PastSet)>,
    errors: Vec<String>,
}

impl History {
    pub fn is_loading(&self) -> bool {
        self.loading.is_some()
    }

    pub fn load(
        &mut self,
        paths: Vec<PathBuf>,
        lang: Language,
        orchestras: PastOrchestras,
        waker: Option<Waker>,
    ) {
        if paths.is_empty() || self.is_loading() {
            return;
        }
        self.errors.clear();
        let (sender, receiver) = mpsc::channel();
        let worker = thread::Builder::new()
            .name("broadcast-history".into())
            .spawn(move || {
                let mut result = HistoryResult {
                    sets: Vec::new(),
                    errors: Vec::new(),
                };
                for path in paths {
                    match playlist_import::read_past_set(&path, lang, &orchestras) {
                        Ok(set) => result.sets.push((path, set)),
                        Err(error) => result.errors.push(format!("{} : {error}", path.display())),
                    }
                }
                if sender.send(result).is_ok() {
                    if let Some(wake) = waker {
                        wake();
                    }
                }
            });
        match worker {
            Ok(_) => self.loading = Some(receiver),
            Err(error) => self.errors.push(error.to_string()),
        }
    }

    pub fn poll(&mut self, lang: Language) -> bool {
        let Some(receiver) = &self.loading else {
            return false;
        };
        match receiver.try_recv() {
            Ok(result) => {
                self.errors = result.errors;
                for (path, set) in result.sets {
                    if let Some((_, previous)) =
                        self.sets.iter_mut().find(|(file, _)| *file == path)
                    {
                        *previous = set;
                    } else {
                        self.sets.push((path, set));
                    }
                }
            }
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => self.errors.push(
                lang.tr(
                    "Playlist loading was interrupted.",
                    "Le chargement des playlists a été interrompu.",
                    "La carga de las listas se interrumpió.",
                )
                .into(),
            ),
        }
        self.loading = None;
        true
    }
}

pub(crate) struct Broadcast {
    pub ball: crate::ball::State,
    pub backup_notice: Option<String>,
    pub entries: Vec<Entry>,
    scheduled: HashSet<i64>,
    scheduled_paths: HashSet<PathBuf>,
    pub schedule_revision: u64,
    pub playback: Playback,
    pub monitor: crate::monitoring::Monitor,
    pub transport: Transport,
    pub pending_removal: Option<Removal>,
    pub pause_menu_open: bool,
    pub pause_after: Option<i64>,
    pub playlist_picker: Option<PlaylistPicker>,
    pub fields: [NumberFieldState; 3],
    pub seconds: [u32; 3],
    pub auto_cortina: bool,
    pub trim_silence: bool,
    pub add_menu: Option<QueueTarget>,
    pub cortina_picker: Option<QueueTarget>,
    pub collapsed_tandas: HashSet<i64>,
    pub scrub_position: Option<Duration>,
    pub error: Option<String>,
    pub history: History,
    pub selected: HashSet<i64>,
    pub drag: Option<QueueDrag>,
    pub viewport: DragViewport,
    elapsed: u64,
    last_finished: Option<i64>,
    waveform: Option<Waveform>,
    next_waveform: Option<Waveform>,
    next_loudness: Option<LoudnessAnalysis>,
}

#[derive(Default)]
pub(crate) struct PlaylistPicker {
    pub selected: Option<i64>,
    pub error: Option<String>,
}

impl Default for Broadcast {
    fn default() -> Self {
        Self {
            backup_notice: None,
            entries: Vec::new(),
            scheduled: HashSet::new(),
            scheduled_paths: HashSet::new(),
            schedule_revision: 0,
            ball: Default::default(),
            playback: Playback::default(),
            transport: Transport::Idle,
            pending_removal: None,
            pause_menu_open: false,
            pause_after: None,
            playlist_picker: None,
            fields: DEFAULT_SECONDS.map(|value| NumberFieldState::new(Some(f64::from(value)))),
            monitor: Default::default(),
            seconds: DEFAULT_SECONDS,
            auto_cortina: false,
            trim_silence: true,
            add_menu: None,
            cortina_picker: None,
            collapsed_tandas: HashSet::new(),
            scrub_position: None,
            error: None,
            history: History::default(),
            selected: HashSet::new(),
            drag: None,
            viewport: DragViewport::default(),
            elapsed: 0,
            last_finished: None,
            waveform: None,
            next_waveform: None,
            next_loudness: None,
        }
    }
}

impl Broadcast {
    pub fn is_scheduled(&self, track: i64, path: Option<&Path>) -> bool {
        self.scheduled.contains(&track) || path.is_some_and(|path| self.scheduled_paths.contains(path))
    }

    fn set_entries(&mut self, entries: Vec<Entry>) {
        let scheduled = entries.iter().map(|entry| entry.track).collect();
        let paths = entries.iter().filter_map(|entry| entry.path.clone()).collect();
        if self.scheduled != scheduled || self.scheduled_paths != paths {
            self.scheduled = scheduled;
            self.scheduled_paths = paths;
            self.schedule_revision += 1;
        }
        self.entries = entries;
    }

    fn cortina_limit(&self, entry: &Entry) -> Option<Duration> {
        (self.auto_cortina && entry.cortina).then(|| Duration::from_secs(u64::from(self.seconds[2])))
    }

    pub fn scheduled_duration(&self, entry: &Entry, source: Option<Duration>) -> Option<Duration> {
        let current = self.playback.playing.as_ref()
            .filter(|_| self.current() == Some(entry.id));
        let source = current
            .and_then(|playing| {
                playing.duration.map(|duration| duration.saturating_sub(playing.initial_position))
            })
            .or(source)?;
        let speed = crate::audio::speed_factor(current.map_or(entry.speed, |playing| playing.speed));
        let duration = source.div_f32(speed);
        Some(self.cortina_limit(entry).map_or(duration, |cutoff| {
            duration.min(cutoff.div_f32(speed) + Duration::from_secs(u64::from(self.seconds[0])))
        }))
    }

    /// End of the current broadcast in the player's source-time coordinate system.
    pub(crate) fn public_end(&self, entry: &Entry, now: Instant) -> Option<Duration> {
        let playing = self.playback.playing.as_ref()?;
        let speed = crate::audio::speed_factor(playing.speed);
        let scheduled = self.scheduled_duration(entry, playing.duration)
            .map(|duration| playing.initial_position + duration.mul_f32(speed));
        if let Transport::Playing { fade: Some(fade), paused_at, .. } = self.transport {
            let elapsed = paused_at.unwrap_or(now).saturating_duration_since(fade.start);
            let fade_end = playing.position() + fade.duration.saturating_sub(elapsed).mul_f32(speed);
            return Some(scheduled.map_or(fade_end, |end| end.min(fade_end)));
        }
        scheduled
    }

    pub(crate) fn current_remaining(
        &self,
        entry: &Entry,
        scheduled: Option<Duration>,
        now: Instant,
    ) -> Option<Duration> {
        let Transport::Playing { fade, paused_at, .. } = self.transport else {
            return scheduled;
        };
        let playing = self.playback.playing.as_ref()?;
        let speed = crate::audio::speed_factor(playing.speed);
        let position = playing.position();
        let elapsed = position.saturating_sub(playing.initial_position).div_f32(speed);
        let until_end = playing.duration
            .map(|duration| duration.saturating_sub(position).div_f32(speed))
            .or_else(|| scheduled.map(|total| total.saturating_sub(elapsed)));
        if let Some(fade) = fade {
            let elapsed = paused_at.unwrap_or(now).saturating_duration_since(fade.start);
            let until_fade = fade.duration.saturating_sub(elapsed);
            return Some(until_end.map_or(until_fade, |end| end.min(until_fade)));
        }
        let until_cortina_end = self.cortina_limit(entry).map(|cutoff| {
            cutoff.div_f32(speed).saturating_sub(elapsed)
                + Duration::from_secs(u64::from(self.seconds[0]))
        });
        match (until_end, until_cortina_end) {
            (Some(end), Some(cortina)) => Some(end.min(cortina)),
            _ => until_end.or(until_cortina_end),
        }
    }

    pub fn timing(
        &self,
        now: Instant,
        duration: impl Fn(&Entry) -> Option<Duration>,
    ) -> (Option<Duration>, Option<Duration>) {
        let gap = Duration::from_secs(u64::from(self.seconds[1]));
        let mut total = Some(Duration::ZERO);
        let current = self.current();
        let current_music = self.entries.iter()
            .find(|entry| Some(entry.id) == current && !entry.cortina);
        let mut remaining = match current_music {
            Some(entry) => self.current_remaining(entry, duration(entry), now),
            None => Some(Duration::ZERO),
        };
        let mut previous_is_music = false;
        let mut previous_pending_is_music = current_music.is_some()
            && !matches!(self.transport, Transport::Playing { fade: Some(fade), .. } if !fade.automatic);
        for entry in self.entries.iter().filter(|entry| entry.active) {
            let length = if entry.cortina { None } else { duration(entry) };
            if !entry.cortina {
                let interlude = if previous_is_music { gap } else { Duration::ZERO };
                total = total.zip(length).map(|(total, length)| total + length + interlude);
            }
            previous_is_music = !entry.cortina;
            if entry.played || Some(entry.id) == current {
                continue;
            }
            if !entry.cortina {
                let interlude = if previous_pending_is_music { gap } else { Duration::ZERO };
                remaining = remaining.zip(length).map(|(total, length)| total + length + interlude);
            }
            previous_pending_is_music = !entry.cortina;
        }
        let previous_was_music = self.last_finished.is_some_and(|id| {
            self.entries.iter().any(|entry| entry.id == id && !entry.cortina)
        });
        let extra = if previous_was_music && self.next().is_some_and(|entry| !entry.cortina) {
            match self.transport {
                Transport::Waiting(until) => until.saturating_duration_since(now),
                Transport::PausedGap(left) => left,
                _ => Duration::ZERO,
            }
        } else {
            Duration::ZERO
        };
        (total, remaining.map(|remaining| remaining + extra))
    }

    pub fn poll_waveform(
        &mut self,
        settings: &Settings,
        tx: &mut Tx,
        waker: Option<&Waker>,
    ) -> bool {
        if let Transport::Preparing(id) = self.transport {
            let path = self
                .entries
                .iter()
                .find(|entry| entry.id == id)
                .and_then(|entry| entry.path.as_deref());
            let Some(path) = path else {
                self.begin_track(settings, id, None, tx);
                return true;
            };
            if self
                .waveform
                .as_ref()
                .is_some_and(|waveform| waveform.path != path)
            {
                self.waveform = None;
            }
            let waveform = self
                .waveform
                .get_or_insert_with(|| Waveform::start(path, true, None, waker.cloned()));
            waveform.poll(tx);
            if waveform.loading() {
                return false;
            }
            let range = waveform
                .result
                .as_ref()
                .and_then(|analysis| analysis.range.clone());
            self.begin_track(settings, id, range, tx);
            return true;
        }

        // Analyze the next track during playback or the gap, so trimming does not add
        // a delay at the transition when that analysis is already complete.
        let next_path = if self.trim_silence && !matches!(self.transport, Transport::Idle) {
            self.next().and_then(|entry| entry.path.as_deref())
        } else {
            None
        };
        let previous_path = self
            .next_waveform
            .as_ref()
            .map(|waveform| waveform.path.as_path());
        if previous_path != next_path {
            self.next_waveform =
                next_path.map(|path| Waveform::start(path, true, None, waker.cloned()));
        }
        if settings.normalize_playback() && !matches!(self.transport, Transport::Idle) {
            if let Some(waveform) = &mut self.next_waveform {
                waveform.poll(tx);
            }
            self.prepare_next_loudness(settings);
        } else {
            self.next_loudness = None;
        }

        let Some(playing) = &self.playback.playing else {
            return self.waveform.take().is_some();
        };
        let started = self
            .waveform
            .as_ref()
            .is_none_or(|waveform| waveform.path != playing.path);
        if started {
            self.waveform = Some(Waveform::start(
                &playing.path,
                false,
                playing.range.clone(),
                waker.cloned(),
            ));
        }
        let completed = self.waveform.as_mut().is_some_and(|waveform| waveform.poll(tx));
        if completed {
            self.update_decoded_duration();
        }
        started || completed
    }

    fn update_decoded_duration(&mut self) {
        let Some(playing) = self.playback.playing.as_mut() else { return };
        if playing.range.is_none() {
            if let Some(result) = self.waveform.as_ref()
                .filter(|waveform| waveform.path == playing.path)
                .and_then(|waveform| waveform.result.as_ref())
            {
                playing.duration = Some(result.duration);
            }
        }
    }

    fn prepare_next_loudness(&mut self, settings: &Settings) {
        let next = self.next().and_then(|entry| {
            let path = entry.path.clone()?;
            let playback = settings.track_playback(entry.track).ok()?;
            Some((path, playback, self.normalization(settings, entry)))
        });
        if let Some((path, playback, normalization)) = next {
            if self.next_waveform.as_ref().is_some_and(Waveform::loading) {
                self.next_loudness = None;
                return;
            }
            let range = self
                .next_waveform
                .as_ref()
                .and_then(|waveform| waveform.result.as_ref())
                .and_then(|analysis| analysis.range.clone());
            normalization.prepare(&mut self.next_loudness, &path, playback, range);
        } else {
            self.next_loudness = None;
        }
    }

    fn normalization(&self, settings: &Settings, entry: &Entry) -> VolumeNormalization {
        if !settings.normalize_playback() {
            VolumeNormalization::Off
        } else if self.auto_cortina && entry.cortina {
            // The automatic fade starts in source time but runs in output time.
            let before_fade = Duration::from_secs(u64::from(self.seconds[2]));
            let fade = Duration::from_secs(u64::from(self.seconds[0]))
                .mul_f64(f64::from(entry.speed) / f64::from(crate::audio::NORMAL_SPEED));
            VolumeNormalization::Excerpt(before_fade + fade)
        } else {
            VolumeNormalization::Track
        }
    }

    pub fn waveform(&self) -> Option<&Arc<[WaveformWindow]>> {
        let waveform = self.waveform.as_ref()?;
        let playing = self.playback.playing.as_ref()?;
        if waveform.path == playing.path {
            waveform.result.as_ref().map(|analysis| &analysis.envelope)
        } else {
            None
        }
    }

    pub fn waveform_loading(&self) -> bool {
        self.waveform.as_ref().is_none_or(|waveform| {
            waveform.loading()
                || self
                    .playback
                    .playing
                    .as_ref()
                    .is_some_and(|playing| playing.path != waveform.path)
        })
    }

    fn collapse_finished_tandas(&mut self, finished_track: Option<i64>) {
        // Only collapse the newly finished slot during playback, so manually
        // expanded earlier tandas stay open. On startup restore all slots.
        let mut finished_slots = HashSet::new();
        for group in graph_tandas(&self.entries) {
            if group[0].active
                && finished_track.is_none_or(|id| group.iter().any(|e| e.id == id))
                && group.iter().all(|e| e.played)
            {
                self.collapsed_tandas.insert(group[0].id);
                if let Some(slot) = group[0].slot {
                    finished_slots.insert(slot);
                }
            }
        }
        if !finished_slots.is_empty() {
            self.collapsed_tandas.extend(
                graph_tandas(&self.entries)
                    .filter(|g| g[0].slot.is_some_and(|slot| finished_slots.contains(&slot)))
                    .map(|g| g[0].id),
            );
        }
    }

    pub fn load(&mut self, settings: &Settings) {
        self.monitor.load(settings);
        self.refresh(settings);
        self.collapse_finished_tandas(None);
        for (key, enabled, default) in [
            (AUTO_CORTINA_KEY, &mut self.auto_cortina, false),
            (TRIM_SILENCE_KEY, &mut self.trim_silence, true),
        ] {
            match settings
                .db
                .query_row("SELECT value FROM settings WHERE key = ?1", [key], |row| {
                    row.get::<_, String>(0)
                })
                .optional()
            {
                Ok(value) => {
                    *enabled = value
                        .and_then(|value| value.parse().ok())
                        .unwrap_or(default)
                }
                Err(error) => self.error = Some(error.to_string()),
            }
        }
        for (index, key) in TIMING_KEYS.into_iter().enumerate() {
            let value =
                settings
                    .db
                    .query_row("SELECT value FROM settings WHERE key = ?1", [key], |row| {
                        row.get::<_, String>(0)
                    });
            match value.optional() {
                Ok(Some(value)) => {
                    if let Ok(seconds) = value.parse::<u32>() {
                        self.seconds[index] = seconds.min(MAX_SECONDS);
                        self.fields[index].set_value(Some(f64::from(self.seconds[index])));
                    }
                }
                Ok(None) => {}
                Err(error) => self.error = Some(error.to_string()),
            }
        }
    }

    pub(crate) fn set_karaoke(
        &mut self,
        settings: &Settings,
        id: i64,
        track: i64,
        backing: Option<&Path>,
    ) -> Result<(), Box<dyn std::error::Error>> {
        let tx = settings.db.unchecked_transaction()?;
        if tx.execute(
            "UPDATE playlist_tracks SET broadcast_karaoke=?1 WHERE rowid=?2 AND track_id=?3 AND NOT is_cortina",
            params![backing.and_then(Path::to_str), id, track],
        )? != 1 {
            return Err(rusqlite::Error::QueryReturnedNoRows.into());
        }
        if self.current() != Some(id) {
            tx.commit()?;
            self.refresh(settings);
            return Ok(());
        }

        // Resolve the classic version through the same restoration preferences as playback.
        let entries = read_entries(&tx)?;
        let entry = entries.iter().find(|e| e.id == id).ok_or(rusqlite::Error::QueryReturnedNoRows)?;
        let path = entry.path.as_deref().ok_or("Missing audio file")?;
        if backing.is_some_and(|p| p != path) || !Self::karaoke_available(settings, path) {
            return Err(Self::karaoke_error(settings).into());
        }
        // Prepare a paused player before committing. A failed seek leaves the live audio intact.
        let change = if matches!(self.transport, Transport::Playing { .. }) {
            Some(self.playback.prepare_source(settings, path, entry.label(settings.language()))?)
        } else {
            None
        };
        tx.commit()?;
        if let Some(change) = change {
            self.playback.apply_source(change);
        }
        self.waveform = None;
        self.set_entries(entries);
        self.error = None;
        Ok(())
    }

    pub fn refresh(&mut self, settings: &Settings) {
        match read_entries(&settings.db) {
            Ok(mut entries) => {
                if let Transport::Playing {id,..} = self.transport {
                    if let (Some(active),Some(previous)) = (entries.iter_mut().find(|e|e.id==id),self.entries.iter().find(|e|e.id==id)) {
                        active.path.clone_from(&previous.path);
                        active.display_title.clone_from(&previous.display_title);
                    }
                }
                if !self.selected.is_empty() {
                    let current = self.current();
                    self.selected = entries
                        .iter()
                        .map(|entry| entry.id)
                        .filter(|id| Some(*id) != current && self.selected.contains(id))
                        .collect();
                }
                if !self.collapsed_tandas.is_empty() {
                    let heads: HashSet<_> = graph_tandas(&entries).map(|group| group[0].id).collect();
                    self.collapsed_tandas.retain(|id| heads.contains(id));
                }
                self.set_entries(entries);
            }
            Err(error) => self.error = Some(error.to_string()),
        }
    }

    pub fn set_seconds(&mut self, settings: &Settings, index: usize, value: Option<f64>) {
        let seconds = value.map_or(self.seconds[index], |value| (value as u32).min(MAX_SECONDS));
        if seconds != self.seconds[index] {
            match settings.write(TIMING_KEYS[index], &seconds.to_string()) {
                Ok(()) => self.seconds[index] = seconds,
                Err(error) => self.error = Some(error.to_string()),
            }
        }
        self.fields[index].set_value(Some(f64::from(self.seconds[index])));
    }

    pub fn toggle_auto_cortina(&mut self, settings: &Settings) {
        let enabled = !self.auto_cortina;
        match settings.write(AUTO_CORTINA_KEY, if enabled { "true" } else { "false" }) {
            Ok(()) => self.auto_cortina = enabled,
            Err(error) => self.error = Some(error.to_string()),
        }
    }

    pub fn toggle_trim_silence(&mut self, settings: &Settings) {
        let enabled = !self.trim_silence;
        match settings.write(TRIM_SILENCE_KEY, if enabled { "true" } else { "false" }) {
            Ok(()) => self.trim_silence = enabled,
            Err(error) => self.error = Some(error.to_string()),
        }
    }

    pub fn scrub(&mut self, id: i64, position: Duration, done: bool, lang: Language, tx: &mut Tx) {
        if self.current() != Some(id) {
            return;
        }
        self.scrub_position = (!done).then_some(position);
        if done {
            match self.playback.seek(position) {
                Ok(()) => {
                    self.elapsed = position.as_secs();
                    tx.wake_after(Duration::ZERO);
                }
                Err(error) => {
                    self.error = Some(format!(
                        "{} : {error}",
                        lang.tr(
                            "Could not change the playback position",
                            "Impossible de changer la position de lecture",
                            "No se pudo cambiar la posición de reproducción",
                        )
                    ))
                }
            }
        }
    }

    pub fn add(
        &mut self,
        settings: &Settings,
        track: i64,
        path: &Path,
    ) -> Result<Vec<String>, String> {
        self.add_tracks(settings, &[(track, path)])
    }

    pub(crate) fn add_tracks(
        &mut self,
        settings: &Settings,
        tracks: &[(i64, &Path)],
    ) -> Result<Vec<String>, String> {
        self.enqueue_tracks(settings, tracks, false, None, QueueTarget::End)
    }

    pub(crate) fn add_tanda(
        &mut self,
        settings: &Settings,
        tracks: &[(i64, &Path)],
        equalizer: Option<[i8; 3]>,
    ) -> Result<Vec<String>, String> {
        self.enqueue_tracks(settings, tracks, true, equalizer, QueueTarget::End)
    }

    pub(crate) fn enqueue_tracks(
        &mut self,
        settings: &Settings,
        tracks: &[(i64, &Path)],
        starts_tanda: bool,
        equalizer: Option<[i8; 3]>,
        destination: QueueTarget,
    ) -> Result<Vec<String>, String> {
        self.enqueue_batch(settings, tracks, starts_tanda, equalizer, destination, &[])
    }

    pub(crate) fn enqueue_ball(
        &mut self,
        settings: &Settings,
        items: &[crate::ball::Item],
    ) -> Result<(), String> {
        let tracks: Vec<_> = items.iter().map(|item| (item.id, item.path.as_path())).collect();
        self.enqueue_batch(settings, &tracks, false, None, QueueTarget::End, items)
            .map(|_| ())
    }

    fn enqueue_batch(
        &mut self,
        settings: &Settings,
        tracks: &[(i64, &Path)],
        starts_tanda: bool,
        equalizer: Option<[i8; 3]>,
        destination: QueueTarget,
        items: &[crate::ball::Item],
    ) -> Result<Vec<String>, String> {
        let fingerprints = if items.is_empty() {
            tracks
                .iter()
                .map(|&(_, path)| crate::library_repair::new_fingerprint(&settings.db, path))
                .collect::<rusqlite::Result<Vec<_>>>()
                .map_err(|error| error.to_string())?
        } else {
            items.iter().map(|item| item.fingerprint).collect()
        };
        let tx = settings.record(crate::history::Action::QueueAdd)
            .map_err(|error| error.to_string())?;
        let existing = read_entries(&tx).map_err(|error| error.to_string())?;
        // Between tracks, the last played entry marks how far playback has advanced.
        let played = match destination {
            QueueTarget::Before(target) | QueueTarget::Track { anchor: target, .. } => {
                let current = self.current();
                let after = matches!(destination, QueueTarget::Track { after: true, .. });
                existing.iter().skip_while(|e| e.id != target)
                    .skip(usize::from(after))
                    .any(|e| current.map_or(e.played, |id| e.id == id))
            }
            QueueTarget::End | QueueTarget::Parallel(_) => false,
        };
        let mut scheduled: HashSet<_> = existing.iter().map(|entry| entry.track).collect();
        let mut paths: HashSet<_> = existing.iter().filter_map(|entry| entry.path.as_deref()).collect();
        let mut duplicates = Vec::new();
        let mut added = HashSet::new();
        let mut insert = tx.prepare(
            "INSERT INTO playlist_tracks
                 (playlist_id, track_id, position, is_system, broadcast_path, is_cortina,
                  broadcast_tanda_start, broadcast_eq_bass, broadcast_eq_mid, broadcast_eq_treble,
                  broadcast_played)
             SELECT p.id, t.id, coalesce((
                 SELECT max(position) FROM playlist_tracks WHERE playlist_id = p.id
             ), 0) + 1, 1, coalesce((SELECT file_path FROM tracks
                  WHERE restored_file_path=?2 ORDER BY id LIMIT 1), ?2), t.is_cortina, ?3, ?4, ?5, ?6, ?7
             FROM playlists p CROSS JOIN all_tracks t
             WHERE p.name = 'broadcast' AND p.is_system = 1 AND t.id = ?1"
        ).map_err(|error| error.to_string())?;
        for (index, &(track, path)) in tracks.iter().enumerate() {
            let item = items.get(index);
            let start = item.map_or(starts_tanda && index == 0, |item| item.start);
            let [bass, mid, treble] = item.and_then(|item| item.eq).or(equalizer)
                .map_or([None; 3], |gains| gains.map(Some));
            let new_track = scheduled.insert(track);
            let new_path = paths.insert(path);
            let path = path.to_str().ok_or_else(|| {
                settings.language().tr(
                    "The file path is not valid UTF-8.",
                    "Le chemin du fichier n’est pas en UTF-8.",
                    "La ruta del archivo no es texto UTF-8 válido.",
                )
            })?;
            let changed = insert
                .execute(params![track, path, start, bass, mid, treble, played])
                .map_err(|error| error.to_string())?;
            if changed == 0 {
                return Err(rusqlite::Error::QueryReturnedNoRows.to_string());
            }
            if destination != QueueTarget::End {
                added.insert(tx.last_insert_rowid());
            }
            if !new_track || !new_path {
                let title = tx.query_row(
                    "SELECT coalesce(nullif(title, ''), ?2) FROM all_tracks WHERE id = ?1",
                    params![track, settings.language().tr("Untitled", "Sans titre", "Sin título")],
                    |row| row.get::<_, String>(0),
                ).map_err(|error| error.to_string())?;
                duplicates.push(title);
            }
            crate::library_repair::save_fingerprint(&tx, path, fingerprints[index])
                .map_err(|error| error.to_string())?;
        }
        drop(insert);
        if let QueueTarget::Track { anchor, after } = destination {
            // Reuse the queue's track move rules in the same undoable insertion.
            if !existing.iter().any(|e| e.id == anchor) {
                return Err(settings.language().tr(
                    "This position is no longer available.",
                    "Cet emplacement n’est plus disponible.",
                    "Esta posición ya no está disponible.",
                ).into());
            }
            move_entries_in(&tx, &added, anchor, after, None, false)
                .map_err(|error| error.to_string())?;
        } else if let QueueTarget::Before(target) = destination {
            // A tanda after a cortina may have no explicit start marker.
            let head = graph_groups(&existing)
                .find(|group| group[0].id == target)
                .map(|group| &group[0])
                .ok_or_else(|| settings.language().tr(
                    "This position is no longer available.",
                    "Cet emplacement n’est plus disponible.",
                    "Esta posición ya no está disponible.",
                ))?;
            let playlist = tx.query_row(
                "SELECT playlist_id FROM playlist_tracks WHERE rowid=?1",
                [target], |row| row.get(0),
            ).map_err(|e| e.to_string())?;
            playlists::move_tracks(&tx, playlist, &added, target, false, None)
                .map_err(|e| e.to_string())?;
            if !head.cortina && !head.tanda_start {
                tx.execute("UPDATE playlist_tracks SET broadcast_tanda_start=1 WHERE rowid=?1", [target])
                    .map_err(|e| e.to_string())?;
            }
        } else if let QueueTarget::Parallel(target) = destination {
            if !alternatives::attach(&tx, &added, target, self.current()).map_err(|e| e.to_string())? {
                return Err(settings.language().tr(
                    "This slot cannot accept another choice.",
                    "Ce créneau ne peut plus recevoir de choix supplémentaire.",
                    "Este espacio no admite otra opción.",
                ).into());
            }
        }
        tx.commit().map_err(|error| error.to_string())?;
        self.refresh(settings);
        Ok(duplicates)
    }

    pub fn current(&self) -> Option<i64> {
        match self.transport {
            Transport::Playing { id, .. } | Transport::Preparing(id) => Some(id),
            _ => None,
        }
    }

    pub fn next(&self) -> Option<&Entry> {
        let current = self.current();
        self.entries
            .iter()
            .find(|entry| entry.active && !entry.played && Some(entry.id) != current)
    }

    pub(crate) fn after_next_tanda(&self) -> Option<QueueTarget> {
        let next = graph_tandas(&self.entries).find(|group| {
            group[0].active && !group.iter().any(|e| e.played || Some(e.id) == self.current())
        })?;
        // Keep all alternative tandas in the same slot together.
        let slot = next[0].slot;
        let last = next.last()?.id;
        let mut rest = self.entries.iter().skip_while(|e| e.id != last).skip(1);
        Some(rest.find(|e| slot.is_none() || e.slot != slot)
            .map_or(QueueTarget::End, |e| QueueTarget::Before(e.id)))
    }

    pub(crate) fn tanda_end(&self) -> Option<i64> {
        let id = self.current()?;
        graph_tandas(&self.entries).find(|g| g.iter().any(|e| e.id == id))
            .and_then(|g| g.last()).map(|e| e.id)
    }

    pub fn previous(&self) -> Option<i64> {
        match self.transport {
            Transport::Playing { id, .. } | Transport::Preparing(id) => {
                let index = self.entries.iter().position(|entry| entry.id == id)?;
                self.entries[..index].iter().rev().find(|entry| entry.active)
                    .map(|entry| entry.id)
            }
            Transport::Waiting(_) | Transport::PausedGap(_) => self
                .last_finished
                .filter(|id| self.entries.iter().any(|entry| entry.id == *id)),
            Transport::Idle => None,
        }
    }

    pub fn play_previous(&mut self, settings: &Settings, tx: &mut Tx) {
        let Some(id) = self.previous() else {
            return;
        };
        if let Err(error) = settings.db.execute(
            "UPDATE playlist_tracks AS entry SET broadcast_played = 0
             WHERE entry.playlist_id = (SELECT id FROM playlists WHERE name = 'broadcast' AND is_system = 1)
               AND entry.broadcast_played = 1
               AND entry.position > (SELECT target.position FROM playlist_tracks AS target
                                     WHERE target.rowid = ?1 AND target.playlist_id = entry.playlist_id)",
            [id],
        ) {
            self.error = Some(error.to_string());
            return;
        }
        self.playback.clear_playing();
        self.start_track(settings, id, tx);
    }

    pub fn is_paused(&self) -> bool {
        matches!(
            self.transport,
            Transport::Playing {
                paused_at: Some(_),
                ..
            } | Transport::PausedGap(_)
        )
    }

    pub(crate) fn set_volume(&mut self, percent: u8, now: Instant) {
        let gain = match self.transport {
            Transport::Playing {
                fade: Some(fade),
                paused_at,
                ..
            } => fade.gain(paused_at.unwrap_or(now)),
            _ => 1.0,
        };
        self.playback.set_volume(f32::from(percent) / 100.0 * gain);
    }

    pub fn toggle_pause(&mut self, now: Instant, tx: &mut Tx) {
        self.pause_menu_open = false;
        self.pause_after = None;
        match &mut self.transport {
            Transport::Playing {
                fade, paused_at, ..
            } => {
                if self.playback.playing.is_none() {
                    return;
                }
                if let Some(paused) = paused_at.take() {
                    if let Some(fade) = fade {
                        fade.start += now.saturating_duration_since(paused);
                    }
                    self.playback.set_paused(false);
                    tx.wake_after(Duration::from_millis(20));
                } else {
                    self.playback.set_paused(true);
                    *paused_at = Some(now);
                }
            }
            Transport::Waiting(until) => {
                self.transport = Transport::PausedGap(until.saturating_duration_since(now));
            }
            Transport::PausedGap(remaining) => {
                let remaining = *remaining;
                self.transport = Transport::Waiting(now + remaining);
                tx.wake_after(remaining.min(Duration::from_secs(1)));
            }
            Transport::Idle | Transport::Preparing(_) => {}
        }
    }

    pub fn edit(&mut self, settings: &mut Settings, edit: Edit<'_>) -> bool {
        let current = self.current();
        // A started branch owns its slot until the next reset. Removing it
        // must never promote an unplayed alternative into the live queue.
        for group in graph_groups(&self.entries).filter(|g| g[0].slot.is_some() && g[0].active) {
            if group.iter().any(|e| e.played || Some(e.id) == current) {
                match edit {
                    Edit::Remove(Removal::Tanda(id)) if id == group[0].id => return false,
                    Edit::Remove(Removal::Track(id)) if group.iter().any(|e| e.id == id && e.played) => return false,
                    Edit::Move { ids, .. } | Edit::Alternative { ids, .. }
                        if group.iter().any(|e| ids.contains(&e.id) && e.played) => return false,
                    _ => {}
                }
            }
        }
        match edit {
            Edit::Move { ids, anchor, .. }
                if current.is_some_and(|id| anchor == id || ids.contains(&id)) =>
            {
                return false;
            }
            Edit::Remove(Removal::Track(id)) if Some(id) == current => return false,
            _ => {}
        }
        let result = match edit {
            Edit::Choose(first) => alternatives::choose(settings, first, current),
            Edit::Alternative { ids, target } => alternatives::add(settings, ids, target, current),
            Edit::Cortina(id, _) if self.entries.iter().any(|e| e.id == id && e.slot.is_some()) => return false,
            Edit::Move {
                ids,
                anchor,
                after,
                whole_tanda,
            } => move_entries(settings, ids, anchor, after, current, whole_tanda),
            Edit::Cortina(id, value) => settings.recorded(crate::history::Action::QueueCortina, |db| db.execute(
                    "UPDATE playlist_tracks SET is_cortina = ?2 WHERE rowid = ?1 AND playlist_id =
                 (SELECT id FROM playlists WHERE name = 'broadcast' AND is_system = 1)
                 AND is_cortina IS NOT ?2",
                    params![id, value],
                ))
                .map(|changed| changed > 0),
            Edit::Remove(Removal::All) => {
                if !matches!(self.transport, Transport::Idle) {
                    return false;
                }
                settings.recorded(crate::history::Action::QueueClear, |db| db.execute(
                        "DELETE FROM playlist_tracks WHERE playlist_id =
                         (SELECT id FROM playlists WHERE name = 'broadcast' AND is_system = 1)",
                        [],
                    ))
                    .map(|changed| changed > 0)
            }
            Edit::Remove(Removal::Track(id)) => {
                let next_head = graph_tandas(&self.entries)
                    .find(|group| group[0].id == id && group[0].tanda_start)
                    .and_then(|group| group.get(1))
                    .map(|entry| entry.id);
                remove_entries(settings, [id], next_head)
            }
            Edit::Remove(Removal::Tanda(first)) => {
                let Some(tanda) = graph_tandas(&self.entries).find(|group| group[0].id == first)
                else {
                    return false;
                };
                if tanda.iter().any(|entry| Some(entry.id) == current) {
                    return false;
                }
                remove_entries(settings, tanda.iter().map(|entry| entry.id), None)
            }
        };
        match result {
            Ok(changed) if matches!(edit, Edit::Remove(Removal::All)) => {
                self.reset_queue();
                changed
            }
            Ok(changed) => {
                self.pending_removal = None;
                self.refresh(settings);
                changed
            }
            Err(error) => {
                self.error = Some(error.to_string());
                false
            }
        }
    }

    pub(crate) fn sync_track_audio(
        &mut self,
        settings: &Settings,
        changed: &[i64],
        gains: Option<[i8; 3]>,
        gain_db: Option<i8>,
        update_speed: bool,
    ) {
        self.refresh(settings);
        let Transport::Playing { id, .. } = self.transport else {
            return;
        };
        if let Some(entry) = self
            .entries
            .iter()
            .find(|entry| entry.id == id && changed.contains(&entry.track))
        {
            if let Some(gains) = gains.filter(|_| entry.equalizer.is_none()) {
                self.playback.set_track_equalizer(gains);
            }
            if let Some(gain_db) = gain_db {
                self.playback.set_track_gain(gain_db);
            }
            if update_speed {
                match self.playback.prepare_speed(entry.speed) {
                    Ok(change) => self.playback.apply_speed(change),
                    Err(error) => self.error = Some(error.to_string()),
                }
            }
        }
    }

    pub fn start(&mut self, settings: &Settings, tx: &mut Tx) {
        if !matches!(self.transport, Transport::Idle) {
            return;
        }
        self.error = None;
        if self.next().is_none() && !self.entries.is_empty() && !self.reset_playback(settings) {
            return;
        }
        self.start_next(settings, tx);
    }

    pub fn reset_playback(&mut self, settings: &Settings) -> bool {
        if let Err(error) = settings.db.execute(
            "UPDATE playlist_tracks SET broadcast_played = 0, is_last_track_played = 0
             WHERE playlist_id = (SELECT id FROM playlists WHERE name = 'broadcast' AND is_system = 1)
               AND (broadcast_played = 1 OR is_last_track_played = 1)",
            [],
        ) {
            self.error = Some(error.to_string());
            return false;
        }
        self.stop();
        self.collapsed_tandas.clear();
        self.last_finished = None;
        self.error = None;
        for entry in &mut self.entries {
            entry.played = false;
        }
        true
    }

    pub(crate) fn load_playlist(
        &mut self,
        settings: &mut Settings,
        playlist: i64,
    ) -> Result<Vec<String>, Box<dyn std::error::Error>> {
        let lang = settings.language();
        if !matches!(self.transport, Transport::Idle) {
            return Err(lang
                .tr(
                    "Stop playback before loading a playlist.",
                    "Arrêtez la lecture avant de charger une playlist.",
                    "Detén la reproducción antes de cargar una lista.",
                )
                .into());
        }
        let tx = settings.record(crate::history::Action::QueueLoad)?;
        let queue: i64 = tx.query_row(
            "SELECT id FROM playlists WHERE name = 'broadcast' AND is_system = 1",
            [],
            |row| row.get(0),
        )?;
        tx.execute("DELETE FROM playlist_tracks WHERE playlist_id = ?1", [queue])?;
        let inserted = tx.execute(
            "INSERT INTO playlist_tracks
                 (playlist_id, track_id, position, is_system, is_cortina,
                  broadcast_tanda_start, broadcast_slot, broadcast_active, broadcast_speed, has_broadcast_speed_override,
                  broadcast_eq_bass, broadcast_eq_mid, broadcast_eq_treble)
             SELECT ?1, pt.track_id, pt.position, 1, pt.is_cortina OR t.is_cortina,
                    pt.broadcast_tanda_start, pt.broadcast_slot, pt.broadcast_active, pt.broadcast_speed, pt.has_broadcast_speed_override,
                    pt.broadcast_eq_bass, pt.broadcast_eq_mid, pt.broadcast_eq_treble
             FROM playlist_tracks pt
             JOIN playlists p ON p.id = pt.playlist_id
             JOIN all_tracks t ON t.id = pt.track_id
             WHERE p.id = ?2 AND p.is_system = 0",
            params![queue, playlist],
        )?;
        if inserted == 0 {
            return Err(lang
                .tr(
                    "This playlist is empty or no longer exists.",
                    "Cette playlist est vide ou n’existe plus.",
                    "Esta lista está vacía o ya no existe.",
                )
                .into());
        }
        let entries = read_entries(&tx)?;
        let mut scheduled = HashSet::new();
        let mut paths = HashSet::new();
        let duplicates = entries.iter()
            .filter(|entry| {
                let new_track = scheduled.insert(entry.track);
                let new_path = entry.path.as_deref().is_none_or(|path| paths.insert(path));
                !new_track || !new_path
            })
            .map(|entry| entry.title(lang).to_owned())
            .collect();
        tx.commit()?;
        self.reset_queue();
        self.set_entries(entries);
        Ok(duplicates)
    }

    pub fn stop(&mut self) {
        self.pause_menu_open = false;
        self.pause_after = None;
        self.transport = Transport::Idle;
        self.playback = Playback::default();
        self.waveform = None;
        self.next_waveform = None;
        self.next_loudness = None;
        self.elapsed = 0;
        self.scrub_position = None;
    }

    pub(crate) fn reset_queue(&mut self) {
        self.add_menu = None;
        self.cortina_picker = None;
        self.stop();
        self.set_entries(Vec::new());
        self.selected.clear();
        self.collapsed_tandas.clear();
        self.pending_removal = None;
        self.playlist_picker = None;
        self.ball = Default::default();
        self.drag = None;
        self.last_finished = None;
        self.error = None;
    }

    pub fn can_skip(&self, fade: bool) -> bool {
        !matches!(self.transport, Transport::Idle)
            && self.next().is_some()
            && !(fade && matches!(self.transport, Transport::Playing { fade: Some(_), paused_at: None, .. }))
    }

    pub fn skip(&mut self, settings: &Settings, fade: bool, now: Instant, tx: &mut Tx) {
        if self.next().is_none() {
            return;
        }
        self.pause_menu_open = false;
        self.pause_after = None;
        match &mut self.transport {
            Transport::Playing {
                fade: active,
                paused_at: None,
                ..
            } if fade && self.seconds[0] > 0 && !self.playback.is_normalizing() => {
                if active.is_none() {
                    *active = Some(Fade {
                        start: now,
                        duration: Duration::from_secs(u64::from(self.seconds[0])),
                        automatic: false,
                    });
                    tx.wake_after(Duration::from_millis(20));
                }
            }
            Transport::Playing { .. } | Transport::Preparing(_) => {
                if self.complete_current(settings) {
                    self.start_next(settings, tx);
                } else {
                    self.stop();
                }
            }
            Transport::Waiting(_) | Transport::PausedGap(_) => self.start_next(settings, tx),
            Transport::Idle => {}
        }
    }

    pub fn poll(&mut self, settings: &Settings, now: Instant, tx: &mut Tx) -> bool {
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        if let Some(delay) = self.playback.maintain_output_volume(settings, now) {
            tx.wake_after(delay);
        }
        match self.transport {
            Transport::Idle | Transport::PausedGap(_) | Transport::Preparing(_) => false,
            Transport::Waiting(until) => {
                if now >= until {
                    self.start_next(settings, tx);
                    true
                } else {
                    let remaining = until.duration_since(now);
                    tx.wake_after(remaining.min(Duration::from_secs(1)));
                    true
                }
            }
            Transport::Playing {
                id,
                mut fade,
                paused_at,
            } => {
                if self.playback.output_failed() {
                    diagnostics::error("audio.broadcast", "Output stream interrupted");
                    self.stop();
                    self.error = Some(
                        settings
                            .language()
                            .tr(
                                "The broadcast output was interrupted.",
                                "La sortie de diffusion a été interrompue.",
                                "La salida de difusión se interrumpió.",
                            )
                            .into(),
                    );
                    return true;
                }
                let normalization_changed = self.playback.poll_normalization(tx);
                if self.playback.is_normalizing() {
                    return false;
                }
                let Some(playing) = self.playback.playing.as_ref() else {
                    return false;
                };
                let position = playing.position();
                let player_empty = playing.player.empty();
                let auto_due = self.auto_cortina
                    && position.saturating_sub(playing.initial_position)
                        >= Duration::from_secs(u64::from(self.seconds[2]))
                    && self
                        .entries
                        .iter()
                        .any(|entry| entry.id == id && entry.cortina);
                let mut fade_changed = false;
                if fade.is_some_and(|fade| fade.automatic) && !auto_due {
                    fade = None;
                    fade_changed = true;
                    let percent = settings.audio_volume(PlaybackMode::Broadcast);
                    self.playback.set_volume(f32::from(percent) / 100.0);
                } else if fade.is_none()
                    && paused_at.is_none()
                    && !player_empty
                    && auto_due
                {
                    fade = Some(Fade {
                        start: now,
                        duration: Duration::from_secs(u64::from(self.seconds[0])),
                        automatic: true,
                    });
                    fade_changed = true;
                }
                if fade_changed {
                    self.transport = Transport::Playing {
                        id,
                        fade,
                        paused_at,
                    };
                }
                if paused_at.is_some() {
                    tx.wake_after(Duration::from_millis(600));
                    return fade_changed || normalization_changed;
                }
                let fading = fade.map(|fade| (fade, now.saturating_duration_since(fade.start)));
                if player_empty
                    || fading.is_some_and(|(fade, elapsed)| elapsed >= fade.duration)
                {
                    let pause_after = self.pause_after == Some(id);
                    if !self.complete_current(settings) || self.next().is_none() {
                        self.stop();
                    } else {
                        let gap = Duration::from_secs(u64::from(self.seconds[1]));
                        if pause_after {
                            self.transport = Transport::PausedGap(gap);
                        } else if fade.is_some_and(|fade| !fade.automatic) || gap.is_zero() {
                            self.start_next(settings, tx);
                        } else {
                            self.transport = Transport::Waiting(now + gap);
                            tx.wake_after(gap.min(Duration::from_secs(1)));
                        }
                    }
                    return true;
                }
                if fade.is_some() {
                    self.set_volume(settings.audio_volume(PlaybackMode::Broadcast), now);
                }
                tx.wake_after(Duration::from_millis(if fade.is_some() { 20 } else { 100 }));
                let elapsed = position.as_secs();
                let changed = fade_changed || normalization_changed || elapsed != self.elapsed;
                self.elapsed = elapsed;
                changed
            }
        }
    }

    fn complete_current(&mut self, settings: &Settings) -> bool {
        let Some(id) = self.current() else {
            return false;
        };
        self.playback.clear_playing();
        self.pause_menu_open = false;
        if self.pause_after == Some(id) {
            self.pause_after = None;
        }
        self.transport = Transport::Idle;
        self.scrub_position = None;
        let result = settings.db.execute(
            "UPDATE playlist_tracks SET broadcast_played = 1 WHERE rowid = ?1 AND playlist_id =
             (SELECT id FROM playlists WHERE name = 'broadcast' AND is_system = 1)",
            [id],
        );
        match result {
            Ok(_) => {
                self.last_finished = Some(id);
                if let Some(entry) = self.entries.iter_mut().find(|entry| entry.id == id) {
                    entry.played = true;
                }
                self.collapse_finished_tandas(Some(id));
                true
            }
            Err(error) => {
                self.error = Some(error.to_string());
                false
            }
        }
    }

    fn start_next(&mut self, settings: &Settings, tx: &mut Tx) {
        self.transport = Transport::Idle;
        let Some(id) = self.next().map(|entry| entry.id) else {
            self.stop();
            return;
        };
        self.start_track(settings, id, tx);
    }

    fn karaoke_available(settings: &Settings, path: &Path) -> bool {
        !crate::karaoke::is_backing(path) || (path.is_file()
            && crate::karaoke::cues(settings, path).is_ok_and(|lines| !lines.is_empty()))
    }

    fn karaoke_error(settings: &Settings) -> &'static str {
        settings.language().tr("Karaoke file or timed lyrics unavailable. Check track settings.",
            "Fichier karaoké ou paroles minutées introuvables. Vérifie les réglages de la piste.",
            "Falta el archivo de karaoke o la letra sincronizada. Revisa los ajustes del tema.")
    }

    fn start_track(&mut self, settings: &Settings, id: i64, tx: &mut Tx) {
        self.pause_menu_open = false;
        self.refresh(settings);
        // A scheduled tanda pause survives only while its target is still ahead
        // in the same group, including across a gap between tracks.
        if self.pause_after.is_some_and(|target| !graph_tandas(&self.entries).any(|g| {
            g.iter().skip_while(|e| e.id != id).any(|e| e.id == target)
        })) {
            self.pause_after = None;
        }
        self.selected.remove(&id);
        if self
            .drag
            .as_ref()
            .is_some_and(|drag| drag.ids.contains(&id))
        {
            self.drag = None;
        }
        self.waveform = None;
        if self.entries.iter().find(|e|e.id==id).and_then(|e|e.path.as_deref())
            .is_some_and(|path| !Self::karaoke_available(settings, path)) {
            self.stop();
            self.error = Some(Self::karaoke_error(settings).into());
            return;
        }
        if self.trim_silence {
            if let Some(path) = self
                .entries
                .iter()
                .find(|entry| entry.id == id)
                .and_then(|entry| entry.path.as_deref())
            {
                self.waveform = self
                    .next_waveform
                    .take()
                    .filter(|waveform| waveform.path == path);
                self.transport = Transport::Preparing(id);
                tx.wake_after(Duration::ZERO);
                return;
            }
        }
        self.begin_track(settings, id, None, tx);
    }

    fn begin_track(
        &mut self,
        settings: &Settings,
        id: i64,
        range: Option<Range<Duration>>,
        tx: &mut Tx,
    ) {
        let Some(entry) = self.entries.iter().find(|entry| entry.id == id) else {
            self.stop();
            return;
        };
        let lang = settings.language();
        let label = entry.label(lang);
        let track = entry.track;
        let path = entry.path.clone();
        let mode = PlaybackMode::Broadcast;
        let normalization = self.normalization(settings, entry);
        self.error = None;
        let mut result = match path {
            Some(path) => entry
                .playback(settings)
                .map_err(Into::into)
                .and_then(|playback| {
                    self.playback.play(
                        label.clone(),
                        path,
                        settings,
                        mode,
                        range.clone(),
                        playback,
                        normalization,
                    )
                }),
            None => {
                diagnostics::error("audio.broadcast", "Queue entry has no audio file");
                Err(lang.tr(
                    "No audio file is associated with this entry. Add the track again from the library.",
                    "Aucun fichier audio n’est associé à cette entrée. Ajoutez de nouveau le morceau depuis la bibliothèque.",
                    "Esta entrada no tiene archivo de audio. Añade el tema de nuevo desde la biblioteca.",
                ).into())
            }
        };
        if result.is_err() {
            for (file, mut playback) in crate::versions::fallback(&settings.db, track, entry.path.as_deref()) {
                if let Some(gains) = entry.equalizer {
                    playback.audio.gains = gains;
                }
                if self.playback.play(
                    label.clone(), file.clone(), settings, mode, None, playback,
                    VolumeNormalization::for_playback(settings.normalize_playback()),
                ).is_ok() {
                    self.backup_notice = Some(file.display().to_string());
                    if let Some(active) = self.entries.iter_mut().find(|e| e.id == id) {
                        active.path = Some(file);
                    }
                    self.waveform = None;
                    result = Ok(());
                    break;
                }
            }
        }
        match result {
            Ok(()) => {
                self.transport = Transport::Playing {
                    id,
                    fade: None,
                    paused_at: None,
                };
                if self.pending_removal == Some(Removal::Track(id)) {
                    self.pending_removal = None;
                }
                if let Some(playing) = &self.playback.playing {
                    if playing.range != range {
                        self.waveform = None;
                    }
                    self.elapsed = playing.initial_position.as_secs();
                }
                self.update_decoded_duration();
                self.scrub_position = None;
                let history = (|| -> rusqlite::Result<()> {
                    let tx = settings.db.unchecked_transaction()?;
                    let changed = tx.execute(
                        "UPDATE tracks SET play_count = play_count + 1, last_played_at = CURRENT_TIMESTAMP
                         WHERE id = ?1",
                        [track],
                    )?;
                    if changed == 0 {
                        tx.execute(
                            "UPDATE builtin_tracks SET play_count = play_count + 1,
                             last_played_at = CURRENT_TIMESTAMP WHERE id = ?1",
                            [track],
                        )?;
                    }
                    let (position, size) = graph_tandas(&self.entries)
                        .find_map(|g| g.iter().position(|e| e.id == id).map(|p| (p + 1, g.len())))
                        .unwrap_or((0, 0));
                    tx.execute(
                        "INSERT INTO broadcast_plays(track_id,group_position,group_size) VALUES(?1,?2,?3)",
                        params![track, position, size],
                    )?;
                    tx.commit()
                })();
                if let Err(error) = history {
                    let message = lang.tr(
                        "Could not save playback history",
                        "Impossible d’enregistrer l’historique de lecture",
                        "No se pudo guardar el historial de reproducción",
                    );
                    self.error = Some(format!("{message} : {error}"));
                }
                tx.wake_after(Duration::from_millis(100));
            }
            Err(error) => {
                self.stop();
                self.error = Some(format!("{label} : {error}"));
            }
        }
    }
}

fn remove_entries(
    settings: &mut Settings,
    ids: impl IntoIterator<Item = i64>,
    next_head: Option<i64>,
) -> rusqlite::Result<bool> {
    let tx = settings.record(crate::history::Action::QueueRemove)?;
    let before = read_entries(&tx)?;
    let mut removed = 0;
    {
        let mut delete = tx.prepare(
            "DELETE FROM playlist_tracks WHERE rowid = ?1 AND playlist_id =
             (SELECT id FROM playlists WHERE name = 'broadcast' AND is_system = 1)",
        )?;
        for id in ids {
            removed += delete.execute([id])?;
        }
    }
    if let Some(id) = next_head {
        tx.execute(
            "UPDATE playlist_tracks SET broadcast_tanda_start = 1 WHERE rowid = ?1",
            [id],
        )?;
    }
    alternatives::repair(&tx, &before)?;
    tx.commit()?;
    Ok(removed > 0)
}

pub(crate) fn read_entries(db: &Connection) -> rusqlite::Result<Vec<Entry>> {
    db.prepare(
         "SELECT pt.rowid, t.id, coalesce(t.title, ''), t.is_cortina,
                coalesce(nullif(v.file_path,''),pt.broadcast_path,nullif(t.file_path,'')), pt.is_cortina,
                 pt.broadcast_played, t.artist,
                 CASE WHEN pt.has_broadcast_speed_override THEN pt.broadcast_speed ELSE t.playback_speed END,
                   t.rating, (coalesce(pt.broadcast_eq_bass, t.eq_bass) != 0
                     OR coalesce(pt.broadcast_eq_mid, t.eq_mid) != 0
                     OR coalesce(pt.broadcast_eq_treble, t.eq_treble) != 0
                     OR t.playback_speed != 100 OR t.playback_gain_db != 0),
                   o.id, o.name, ty.id, ty.name, pt.broadcast_tanda_start, t.display_color,
                   v.restored_file_path, (v.prefer_restored OR EXISTS(SELECT 1 FROM settings WHERE key='always_restored' AND value='true')), coalesce(v.original_restored,0),
                    (SELECT value FROM settings WHERE key='language'),
                    pt.broadcast_eq_bass, pt.broadcast_eq_mid, pt.broadcast_eq_treble,
                    t.playback_start_ms, t.playback_end_ms, t.bpm, pt.broadcast_slot, pt.broadcast_active,
                    CASE WHEN NOT pt.is_cortina THEN pt.broadcast_karaoke END
         FROM playlist_tracks pt JOIN playlists p ON p.id = pt.playlist_id
         JOIN all_tracks t ON t.id = pt.track_id JOIN orchestras o ON o.id = t.primary_orchestra_id
         JOIN musical_types ty ON ty.id = t.musical_type_id
         LEFT JOIN all_tracks v ON v.id = CASE WHEN pt.broadcast_path IS NULL OR pt.broadcast_path IN(t.file_path,t.restored_file_path) THEN t.id ELSE
             (SELECT id FROM tracks WHERE file_path=pt.broadcast_path OR restored_file_path=pt.broadcast_path LIMIT 1) END
         WHERE p.name = 'broadcast' AND p.is_system = 1 ORDER BY pt.position",
    )?
    .query_map([], |row| {
        let version = crate::restoration::Version {
            copy: row.get::<_,Option<String>>(17)?.map(Into::into),
            prefer: row.get::<_,Option<bool>>(18)?.unwrap_or(false),
            replaced: row.get(19)?,
        };
        let title: String = row.get(2)?;
        let display_title = if version.restored() {
            let lang = row.get::<_,Option<String>>(20)?.as_deref().and_then(Language::from_code).unwrap_or_default();
            Some(format!("{title} · {}",crate::restoration::badge(lang)))
        } else {None};
        Ok(Entry {
            id: row.get(0)?,
            track: row.get(1)?,
            title,
            display_title,
            catalog_cortina: row.get(3)?,
            orchestra_id: row.get(11)?,
            orchestra_name: row.get(12)?,
            musical_type_id: row.get(13)?,
            musical_type: row.get(14)?,
            color: TrackColor::from_id(row.get::<_, Option<String>>(16)?.as_deref()),
            path: row.get::<_,Option<String>>(29)?.map(PathBuf::from)
                .filter(|path| crate::karaoke::is_backing(path) && row.get::<_,Option<String>>(4).ok().flatten()
                    .is_some_and(|p| crate::karaoke::matches_original(Path::new(&p), path)))
                .or_else(|| version.chosen().map(Path::to_owned)).or(row.get::<_, Option<String>>(4)?.map(PathBuf::from)),
             cortina: row.get(5)?,
             tanda_start: row.get(15)?,
            slot: row.get(27)?,
            active: row.get(28)?,
            played: row.get(6)?,
            artist: row.get(7)?,
            speed: row.get(8)?,
            start_ms: row.get(24)?,
            end_ms: row.get(25)?,
            bpm: row.get(26)?,
            rating: row.get(9)?,
            audio_modified: row.get(10)?,
            equalizer: crate::catalog::read_equalizer_override(row, 21)?,
        })
    })?
    .collect()
}

fn move_entries(
    settings: &mut Settings,
    ids: &HashSet<i64>,
    anchor: i64,
    after: bool,
    current: Option<i64>,
    whole_tanda: bool,
) -> rusqlite::Result<bool> {
    let tx = settings.record(crate::history::Action::QueueMove)?;
    let changed = move_entries_in(&tx, ids, anchor, after, current, whole_tanda)?;
    tx.commit()?;
    Ok(changed)
}

fn move_entries_in(
    tx: &rusqlite::Transaction<'_>,
    ids: &HashSet<i64>,
    anchor: i64,
    after: bool,
    current: Option<i64>,
    whole_tanda: bool,
) -> rusqlite::Result<bool> {
    let playlist: i64 = tx.query_row(
        "SELECT id FROM playlists WHERE name = 'broadcast' AND is_system = 1",
        [],
        |row| row.get(0),
    )?;
    let previous = read_entries(tx)?;
    let Some(destination) = previous.iter().find(|e| e.id == anchor) else {
        return Ok(false);
    };
    if ids.contains(&anchor) || ids.is_empty() {
        return Ok(false);
    }
    // A cortina is always one whole card; no track can join its branch.
    let whole_tanda = whole_tanda || (destination.cortina && destination.slot.is_some());
    if !whole_tanda && destination.slot.is_some()
        && previous.iter().any(|e| ids.contains(&e.id) && e.cortina)
    {
        return Ok(false);
    }
    // A whole tanda goes before or after the entire fork. A single track
    // dropped inside a card inherits that particular branch instead.
    let anchor = if whole_tanda && destination.slot.is_some() {
        let mut edges = previous.iter().filter(|e| e.slot == destination.slot && !ids.contains(&e.id));
        let edge = if after { edges.next_back() } else { edges.next() };
        let Some(edge) = edge else { return Ok(false) };
        edge.id
    } else { anchor };
    let moving: Vec<_> = previous.iter().filter(|e| ids.contains(&e.id)).collect();
    if moving.len() != ids.len() {
        return Ok(false);
    }
    // Pinning the current position when a spare branch crosses it would
    // split the on-air tanda. Its row id remains stable during the move.
    let pinned = current.filter(|id| {
        moving.iter().any(|e| e.active)
            && !previous.iter().any(|e| e.id == *id && e.slot.is_some())
    });
    let changed = playlists::move_tracks(tx, playlist, ids, anchor, after, pinned)?;
    let (slot, active) = if whole_tanda {
        (None, true)
    } else {
        (destination.slot, destination.active)
    };
    let mut reassigned = false;
    for entry in moving {
        if (entry.slot, entry.active) != (slot, active) {
            tx.execute("UPDATE playlist_tracks SET broadcast_slot=?2, broadcast_active=?3 WHERE rowid=?1",
                params![entry.id, slot, active])?;
            reassigned = true;
        }
    }
    let reordered = read_entries(tx)?;
    if reassigned || changed || (!whole_tanda && slot.is_some()) {
        let old_heads: HashSet<_> = previous
            .iter()
            .filter(|entry| entry.tanda_start)
            .map(|entry| entry.id)
            .collect();
        let new_heads = if whole_tanda {
            // Preserve each original tanda where the move creates a new adjacency.
            let groups: HashMap<_, _> = graph_tandas(&previous)
                .flat_map(|group| group.iter().map(|entry| (entry.id, group[0].id)))
                .collect();
            let mut heads = old_heads.clone();
            for pair in reordered.windows(2) {
                let [left, right] = [&pair[0], &pair[1]];
                if !left.cortina && !right.cortina && groups[&left.id] != groups[&right.id] {
                    heads.insert(right.id);
                }
            }
            heads
        } else {
            track_move_heads(&previous, &reordered, ids, anchor, after, &old_heads)
        };
        let mut update = tx.prepare(
            "UPDATE playlist_tracks SET broadcast_tanda_start = ?2 WHERE rowid = ?1",
        )?;
        for id in old_heads.symmetric_difference(&new_heads) {
            update.execute(params![id, new_heads.contains(id)])?;
            reassigned = true;
        }
    }
    alternatives::repair(tx, &previous)?;
    Ok(changed || reassigned)
}

fn track_move_heads(
    previous: &[Entry],
    reordered: &[Entry],
    ids: &HashSet<i64>,
    anchor: i64,
    after: bool,
    old_heads: &HashSet<i64>,
) -> HashSet<i64> {
    let mut heads = old_heads.clone();
    // A boundary belongs to its tanda, even when its first track is moved out.
    for group in graph_tandas(previous) {
        if ids.contains(&group[0].id) && heads.remove(&group[0].id) {
            if let Some(first) = group.iter().find(|entry| !ids.contains(&entry.id)) {
                heads.insert(first.id);
            }
        }
    }
    // A track drop before a tanda's head, or after its leading cortina, joins the tanda.
    if let Some(index) = reordered.iter().position(|entry| entry.id == anchor) {
        let head_index = if !after {
            Some(index)
        } else if reordered[index].cortina {
            (index + 1..reordered.len()).find(|&index| !ids.contains(&reordered[index].id))
        } else {
            None
        };
        if let Some(index) = head_index.filter(|&index| {
            !reordered[index].cortina && heads.contains(&reordered[index].id)
        }) {
            let first = reordered[..index]
                .iter()
                .rev()
                .take_while(|entry| !entry.cortina && ids.contains(&entry.id))
                .last();
            if let Some(first) = first {
                heads.remove(&reordered[index].id);
                heads.insert(first.id);
            }
        }
    }
    heads
}
