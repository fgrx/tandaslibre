use crate::{
    appearance::{contrasting_tint, IconButton, Role},
    appearance_ui,
    audio::{self, OutputDevice, Playback},
    broadcast::Broadcast,
    catalog::{Catalog, ListeningService, PlaybackMode, Settings, Track},
    diagnostics,
    i18n::Language,
    library::{self, ScanReport},
    library_repair::relocation::Plan as FolderPlan,
    library_repair_ui::Repair,
    music_ui,
    reference_ui::{self, SettingsSection},
    track_audio_ui::{equalizer_sliders, EQUALIZER_ICON},
    ui::{self, action, copy, App, BROADCAST_TAB_ICON, HEADPHONES_ICON},
    video::Video,
};
use rune::{
    col, icon, row, spacer, text, Color, Cursor, Cx, El, FileDialogOptions, HasPopup, Icon, ScrollSpec,
    TextEdit, Tx, Waker,
};
use rune_kit::{
    ButtonVariant, ControlSize, Dialog, Divider, IconButtonVariant, Kit,
    Placement, Popover, SelectAppearance, Slider, Switch, TextInput,
};
use std::{
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, TryRecvError},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};

mod backup;
pub(crate) mod folders;
mod bpm;
mod durations;
mod metadata;
mod organize;

enum PreviewSurface<'a> {
    Main(f32, &'a mut Vec<El>),
    Tanda,
    Track,
}
pub(crate) mod waveform;
pub(crate) mod local_models;
pub(crate) mod video_component;

const PLAYERS: &str = "audio-players";
const PLAYER_INSET: f32 = 10.0;
const PREVIEW_ARTWORK_SIZE: f32 = 44.0;
const PREVIEW_MIN_BODY_WIDTH: f32 = 360.0;
const PREVIEW_WAVEFORM_MAX_WIDTH: f32 = 163.2;

pub(crate) const VOLUME_ICON: Icon = Icon::svg(
    "tangodb-volume",
    r#"<svg viewBox="0 0 24 24"><path d="M3 9v6h4l5 4V5L7 9H3Zm12 .5a3.5 3.5 0 0 1 0 5m2.5-7.5a7 7 0 0 1 0 10" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/></svg>"#,
);

pub(crate) const PLAY_ICON: Icon = Icon::svg(
    "tangodb-play",
    r#"<svg viewBox="0 0 24 24"><path d="M7 4v16l13-8Z" fill="currentColor"/></svg>"#,
);
pub(crate) const PAUSE_ICON: Icon = Icon::svg(
    "tangodb-pause",
    r#"<svg viewBox="0 0 24 24">
        <rect x="6" y="4" width="4" height="16" rx="1" fill="currentColor"/>
        <rect x="14" y="4" width="4" height="16" rx="1" fill="currentColor"/>
    </svg>"#,
);
pub(crate) const PREVIOUS_ICON: Icon = Icon::svg(
    "tangodb-previous",
    r#"<svg viewBox="0 0 24 24"><path d="M18 5v14L8 12Zm-13 0h2v14H5z" fill="currentColor"/></svg>"#,
);
pub(crate) const NEXT_ICON: Icon = Icon::svg(
    "tangodb-next",
    r#"<svg viewBox="0 0 24 24"><path d="M6 5v14l10-7Zm13 0h-2v14h2z" fill="currentColor"/></svg>"#,
);
const REPLAY_ICON: Icon = Icon::svg(
    "tangodb-replay",
    r#"<svg viewBox="0 0 24 24">
        <path d="M4 11a8 8 0 1 1 2 7m-2-7V5m0 6h6" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/>
    </svg>"#,
);
pub(crate) const FOLDER_ICON: Icon = Icon::svg(
    "tangodb-folder",
    r#"<svg viewBox="0 0 24 24">
        <path d="M3 6a2 2 0 0 1 2-2h4l2 3h8a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2Z" fill="none" stroke="currentColor" stroke-width="2" stroke-linejoin="round"/>
    </svg>"#,
);
#[derive(Clone, Copy, Default)]
struct PreviewTrackDraft {
    gains: Option<[i8; 3]>,
    speed: Option<u8>,
}

#[derive(Default)]
pub struct AudioUi {
    pub(crate) lyrics: crate::track_edit::lyrics::Session,
    karaoke_end: Option<Duration>,
    pub(crate) karaoke_trial: bool,
    pub(crate) waker: Option<Waker>,
    pub(crate) operation_notices: crate::ui::OperationNotices,
    pub(crate) addition: crate::motion::Addition,
    dialog: Option<AudioDialog>,
    scan: Option<LibraryScan>,
    folders: folders::State,
    backup: backup::Backup,
    bpm_scan: bpm::Scan,
    local_models: local_models::Panel,
    pub(crate) video_component: video_component::Panel,
    metadata_scan: metadata::Scan,
    organize: organize::Organize,
    pub(crate) repair: Repair,
    preview: Playback,
    preview_video: Option<Video>,
    pub(crate) broadcast_video: Option<Video>,
    durations: durations::Durations,
    pub(crate) durations_revision: u64,
    duplicate_audio: Option<rodio::Player>,
    preview_waveform: Option<audio::Waveform>,
    preview_track: Option<PreviewTrack>,
    preview_track_draft: Option<(i64, PreviewTrackDraft)>,
    preview_source: Option<PreviewSource>,
    preview_sequence: Option<PreviewSequence>,
    candidate_preview_error: Option<(PathBuf, String)>,
    status: Option<PlayerStatus>,
    scrub_position: Option<Duration>,
    preview_volume_open: bool,
    pub(crate) broadcast: Broadcast,
}

pub(crate) struct PalettePreview {
    pub waveform: Option<El>,
    pub time: String,
    pub paused: bool,
    pub fallback: bool,
}

fn volume_label(mode: PlaybackMode, lang: Language) -> &'static str {
    match mode {
        PlaybackMode::Preview => lang.tr(
            "Preview volume",
            "Volume de préécoute",
            "Volumen de preescucha",
        ),
        PlaybackMode::Broadcast => lang.tr(
            "Broadcast volume",
            "Volume de diffusion",
            "Volumen de difusión",
        ),
    }
}

fn preview_volume_button(app: &App, layers: &mut Vec<El>) -> El {
    let label = volume_label(PlaybackMode::Preview, app.language());
    let open = app.audio.preview_volume_open;
    let trigger = IconButton::new(&VOLUME_ICON)
        .label(label)
        .help(label)
        .control_size(ControlSize::Large)
        .variant(IconButtonVariant::Ghost)
        .on_press(move |app: &mut App| {
            app.audio.preview_volume_open = !app.audio.preview_volume_open;
        })
        .build(&app.panel_kit(Role::Surface))
        .has_popup(HasPopup::Dialog);
    let mut popover = Popover::new("preview-volume-popover")
        .title(label)
        .trigger(trigger)
        .placement(Placement::TopEnd)
        .open(open)
        .on_close(|app: &mut App| app.audio.preview_volume_open = false);
    if open {
        popover = popover.child(volume_control(app, PlaybackMode::Preview));
    }
    popover.build(&app.panel_kit(Role::Surface), layers)
}

enum ScanUpdate {
    Counting(usize),
    Progress(usize, usize),
    Finished(Result<ScanReport, String>),
}

enum LibraryScan {
    Running {
        receiver: Receiver<ScanUpdate>,
        folder: usize,
        progress: Option<(usize, usize)>,
    },
    Finished(Result<ScanReport, String>),
    Checking(Receiver<Result<FolderPlan, String>>),
    Review(FolderPlan),
    FolderError(String),
    FolderChanged,
}

enum AudioDialog {
    Settings {
        error: Option<String>,
        custom_url_draft: Option<TextEdit>,
        outputs: Result<Vec<OutputDevice>, rodio::cpal::Error>,
        references: reference_ui::Panel,
        confirm_reset: bool,
        confirm_bpm: Option<bpm::Operation>,
        confirm_metadata: bool,
    },
    Searching(Search),
    Choose {
        action: FileAction,
        title: String,
        files: Vec<PathBuf>,
    },
    Notice {
        heading: &'static str,
        message: String,
    },
}

struct Search {
    action: FileAction,
    title: String,
    cancelled: Arc<AtomicBool>,
    result: Receiver<Result<Vec<PathBuf>, String>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct PreviewTrack {
    pub id: i64,
    pub playlist_entry: Option<(i64, i64)>, // (playlist ID, entry row ID)
    pub as_cortina: bool, // the broadcast entry marks this as a cortina
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum PreviewSource {
    Suggestion(PreviewTrack, Option<[i8; 3]>),
    Track(PreviewTrack),
    Broadcast(i64),
    Playlist(i64),
    Tanda(i64),
    TandaTrack(Option<i64>, PreviewTrack),
}

struct PreviewSequence {
    source: PreviewSource,
    tracks: Vec<PreviewTrack>,
    auto_advance: bool,
    current: Option<usize>,
    // Keep progressing past unavailable files without losing the position of the playing track.
    next: usize,
}

impl PreviewSequence {
    fn source_for(&self, track: PreviewTrack) -> PreviewSource {
        match self.source {
            PreviewSource::Track(_) => PreviewSource::Track(track),
            PreviewSource::TandaTrack(id, _) => PreviewSource::TandaTrack(id, track),
            source => source,
        }
    }
}

#[derive(Clone, Copy)]
enum FileAction {
    Preview {
        track: PreviewTrack,
        source: PreviewSource,
        sequence_index: Option<usize>,
    },
    Queue(i64),
    Reveal,
}

impl Drop for Search {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

#[derive(Clone, Copy, PartialEq)]
struct PlayerStatus {
    failed: bool,
    ended: bool,
    paused: bool,
    elapsed: Duration,
    offset: Duration,
    duration: Option<Duration>,
}

impl PlayerStatus {
    // Keep karaoke, video and the decoder on the original file clock.
    fn source_position(self, elapsed: Duration) -> Duration {
        self.offset + elapsed
    }

    fn apply_analysis(&mut self, analysis: &audio::TrackAnalysis) {
        let range = analysis.range.clone().unwrap_or(Duration::ZERO..analysis.duration);
        self.offset = range.start;
        let duration = range.end - range.start;
        self.duration = Some(duration);
        self.elapsed = if self.ended {
            duration
        } else {
            self.elapsed.saturating_sub(range.start).min(duration)
        };
    }
}

#[test]
fn preview_clock_and_seeks_follow_the_audible_range() {
    let seconds = Duration::from_secs;
    let mut status = PlayerStatus {
        failed: false,
        ended: false,
        paused: false,
        elapsed: seconds(32),
        offset: Duration::ZERO,
        duration: Some(seconds(646)),
    };
    let mut analysis = audio::TrackAnalysis {
        duration: seconds(646),
        range: Some(seconds(5)..seconds(155)),
        envelope: Arc::from([]),
    };
    status.apply_analysis(&analysis);
    assert_eq!(timestamp(status.elapsed), "0:27");
    assert_eq!(timestamp(status.duration.unwrap()), "2:30");
    assert_eq!(status.source_position(seconds(75)), seconds(80));
    status.ended = true;
    status.apply_analysis(&analysis);
    assert_eq!(status.elapsed, seconds(150));

    // A bad file header can overstate the duration even without silent samples.
    analysis.range = None;
    analysis.duration = seconds(151);
    status.apply_analysis(&analysis);
    assert_eq!(status.duration, Some(seconds(151)));
    assert_eq!(status.source_position(seconds(75)), seconds(75));
}

impl AudioUi {
    pub fn settings(&mut self, section: Option<SettingsSection>) {
        self.stop_candidate_preview();
        if !matches!(self.dialog, Some(AudioDialog::Settings { .. })) {
            self.dialog = Some(AudioDialog::Settings {
                error: None,
                custom_url_draft: None,
                outputs: audio::output_devices(),
                references: reference_ui::Panel::default(),
                confirm_reset: false,
                confirm_bpm: None,
                confirm_metadata: false,
            });
        }
        if let (Some(section), Some(panel)) = (section, self.reference_panel_mut()) {
            panel.section = section;
        }
    }

    pub(crate) fn reference_panel_mut(&mut self) -> Option<&mut reference_ui::Panel> {
        match &mut self.dialog {
            Some(AudioDialog::Settings { references, .. }) => Some(references),
            _ => None,
        }
    }

    pub fn search(
        &mut self,
        settings: &Settings,
        db: &Catalog,
        track: &Track,
        mode: PlaybackMode,
        playlist_entry: Option<(i64, i64)>,
    ) {
        let action = match mode {
            PlaybackMode::Preview => {
                let track = PreviewTrack {
                    id: track.id,
                    playlist_entry,
                    as_cortina: false,
                };
                if self.toggle_preview_source(PreviewSource::Track(track)) {
                    return;
                }
                self.preview_sequence = None;
                FileAction::Preview {
                    track,
                    source: PreviewSource::Track(track),
                    sequence_index: None,
                }
            }
            PlaybackMode::Broadcast => FileAction::Queue(track.id),
        };
        self.find_track(settings, db, track, action);
    }

    pub(crate) fn preview_list_track(
        &mut self,
        settings: &Settings,
        catalog: &Catalog,
        track: &Track,
        preview: PreviewTrack,
        source: PreviewSource,
        tracks: impl IntoIterator<Item = PreviewTrack>,
    ) {
        if self.toggle_preview_source(source) {
            return;
        }
        let tracks: Vec<_> = tracks.into_iter().collect();
        let sequence_index = tracks.iter().position(|&entry| entry == preview);
        self.preview_sequence = sequence_index.map(|index| PreviewSequence {
            source,
            tracks,
            auto_advance: false,
            current: None,
            next: index + 1,
        });
        self.find_track(
            settings,
            catalog,
            track,
            FileAction::Preview {
                track: preview,
                source,
                sequence_index,
            },
        );
    }

    pub(crate) fn reveal_track(&mut self, settings: &Settings, db: &Catalog, track: &Track) {
        self.find_track(settings, db, track, FileAction::Reveal);
    }

    fn find_track(&mut self, settings: &Settings, db: &Catalog, track: &Track, action: FileAction) {
        let credit = track.credit();
        let title = track.display_title(settings.language());
        let label = if credit.is_empty() {
            title
        } else {
            format!("{title} — {credit}")
        };
        if let Some(path) = track.playback_path() {
            self.use_file(action, label, path, settings);
            return;
        }
        if let Ok(versions) = library::music_versions(settings, db, track.id) {
            let files: Vec<_> = versions
                .into_iter()
                .filter_map(|id| db.find_track(id)?.playback_path().map(Path::to_owned))
                .collect();
            if !files.is_empty() {
                self.use_files(action, label, files, settings);
                return;
            }
        }
        let Some(directory) = settings.music_directory().map(PathBuf::from) else {
            self.settings(Some(SettingsSection::Management));
            return;
        };
        let wake = self.waker.clone();
        let cancelled = Arc::new(AtomicBool::new(false));
        let worker_cancelled = Arc::clone(&cancelled);
        let title = track.title.clone();
        let lang = settings.language();
        let orchestra = track.primary.clone();
        let mut orchestra_names: Vec<_> = db
            .orchestras
            .iter()
            .map(|entry| entry.name.clone())
            .collect();
        if !orchestra_names.contains(&orchestra) {
            orchestra_names.push(orchestra.clone());
        }
        let (sender, result) = mpsc::channel();
        let worker = thread::Builder::new()
            .name("music-search".into())
            .spawn(move || {
                let result = audio::find_files(
                    &directory,
                    &title,
                    &orchestra,
                    &orchestra_names,
                    &worker_cancelled,
                    lang,
                )
                .map_err(|error| format!("{}\n{error}", directory.display()));
                if sender.send(result).is_ok() {
                    if let Some(wake) = wake {
                        wake();
                    }
                }
            });
        match worker {
            Ok(_) => {
                self.dialog = Some(AudioDialog::Searching(Search {
                    action,
                    title: label,
                    cancelled,
                    result,
                }))
            }
            Err(error) => self.notice(
                lang.tr(
                    "Audio search unavailable",
                    "Recherche audio indisponible",
                    "Búsqueda de audio no disponible",
                ),
                error.to_string(),
            ),
        }
    }

    pub fn poll(&mut self, catalog: &Catalog, settings: &Settings, tx: &mut Tx) -> bool {
        if let Some(end) = self.karaoke_end {
            if self.preview.playing.as_ref().is_some_and(|p|p.position()>=end) {
                self.preview.set_paused(true);
                self.karaoke_end=None;
            } else if !self.preview.is_paused() {
                tx.wake_after(Duration::from_millis(40));
            }
        }
        let durations_changed = self.durations.poll(tx, self.waker.as_ref());
        if durations_changed {
            self.durations_revision += 1;
        }
        if self.duplicate_audio.as_ref().is_some_and(rodio::Player::empty) {
            self.duplicate_audio = None;
        }
        let normalization_changed = self.preview.poll_normalization(tx);
        let advanced = self.dialog.is_none()
            && self.scrub_position.is_none()
            && self
                .preview_sequence
                .as_ref()
                .is_some_and(|sequence| sequence.auto_advance)
            && self
                .preview
                .playing
                .as_ref()
                .is_none_or(|playing| playing.player.empty() && !self.preview.output_failed())
            && self.advance_preview(catalog, settings);
        let preview_before = self.preview_track.map(|track| track.id);
        let search_changed = self.poll_search(settings);
        let models_changed = self.local_models.poll(settings.language());
        let show_models = matches!(&self.dialog, Some(AudioDialog::Settings { references, .. })
            if matches!(references.section, SettingsSection::LocalModels));
        let video_ready = self.video_component.video_ready();
        let video_changed = self.video_component.poll(settings, show_models, self.waker.clone(), &mut self.operation_notices);
        if !video_ready && self.video_component.video_ready() {
            for slot in [&mut self.preview_video, &mut self.broadcast_video] {
                if slot.as_ref().is_some_and(Video::failed) {
                    *slot = None;
                }
            }
        }
        let backup_changed = self.backup.poll(settings.language());
        let current = self.broadcast.current();
        let broadcast_changed = self.broadcast.poll(settings, Instant::now(), tx);
        if let Some(path) = self.broadcast.backup_notice.take() {
            self.operation_notices.push_notice(
                crate::versions::backup_label(settings.language()).into(),
                Some(path),
                ui::NoticeKind::Warning,
            );
        }
        if (advanced || current != self.broadcast.current()
            || preview_before != self.preview_track.map(|track| track.id))
            && settings.animations != crate::motion::Mode::Off
        {
            tx.animated();
        }
        let waveform_changed = self
            .broadcast
            .poll_waveform(settings, tx, self.waker.as_ref());
        let history_changed = self.broadcast.history.poll(settings.language());
        let preview_waveform_changed = self.poll_preview_waveform(tx, settings.language());
        let status = self.preview_status(tx);
        let status_changed = status != self.status;
        if status.is_some_and(|status| status.failed)
            && !self.status.is_some_and(|status| status.failed)
        {
            diagnostics::error("audio.preview", "Output stream interrupted");
        }
        self.status = status;
        let preview = self.preview.playing.as_ref().filter(|_| self.active_preview().is_some());
        let preview_video_changed = Video::poll(&mut self.preview_video, preview, false, tx);
        advanced
            || preview_video_changed
            || durations_changed
            || normalization_changed
            || search_changed
            || models_changed
            || video_changed
            || backup_changed
            || status_changed
            || broadcast_changed
            || waveform_changed
            || preview_waveform_changed
            || history_changed
    }

    fn poll_preview_waveform(&mut self, tx: &mut Tx, lang: Language) -> bool {
        let active = self.preview_track.is_some() && !self.preview.output_failed();
        let Some(playing) = self
            .preview
            .playing
            .as_mut()
            .filter(|_| active)
        else {
            return self.preview_waveform.take().is_some();
        };
        let range = playing.range.as_ref();
        let started = self
            .preview_waveform
            .as_ref()
            .is_none_or(|waveform| !waveform.matches(&playing.path, range));
        if started {
            self.preview_waveform = Some(audio::Waveform::start(
                &playing.path,
                playing.initial_position.is_zero() && range.is_none(),
                range.cloned(),
                self.waker.clone(),
            ));
        }
        let completed = self
            .preview_waveform
            .as_mut()
            .is_some_and(|waveform| waveform.poll(tx));
        if let Some(analysis) = self.preview_waveform.as_ref().and_then(|w| w.result.as_ref()) {
            if completed && playing.range.is_none() {
                playing.duration = Some(analysis.duration);
            }
            if let Some(range) = analysis.range.as_ref().filter(|_| !playing.player.empty()) {
                let position = playing.position();
                if position >= range.end {
                    playing.player.stop();
                    tx.wake_after(Duration::from_millis(20));
                } else if completed && position < range.start {
                    self.seek_preview(range.start, lang);
                }
            }
        }
        started || completed
    }

    pub(crate) fn poll_broadcast_video(&mut self, large: bool, tx: &mut Tx) -> bool {
        let queue = &self.broadcast;
        let source = queue.playback.playing.as_ref().filter(|_| queue.current().is_some());
        Video::poll(&mut self.broadcast_video, source, large, tx)
    }

    fn preview_status(&self, tx: &mut Tx) -> Option<PlayerStatus> {
        let playing = self.preview.playing.as_ref()?;
        let failed = self.preview.output_failed();
        let ended = playing.player.empty();
        let paused = self.preview.is_paused();
        let elapsed = if ended {
            playing.duration.unwrap_or_else(|| playing.position())
        } else {
            playing.position()
        };
        // Playback can end between checking for the next track and reading the status.
        let ready_to_advance = self
            .preview_sequence
            .as_ref()
            .is_some_and(|sequence| sequence.auto_advance && sequence.next < sequence.tracks.len())
            && self.dialog.is_none()
            && self.scrub_position.is_none();
        if !failed && (!ended || ready_to_advance) {
            tx.wake_after(Duration::from_millis(if paused { 600 } else { 200 }));
        }
        let mut status = PlayerStatus {
            failed,
            ended,
            paused,
            elapsed,
            offset: Duration::ZERO,
            duration: playing.duration,
        };
        if let Some(analysis) = self.preview_waveform.as_ref()
            .filter(|_| playing.range.is_none())
            .and_then(|w| w.result.as_ref())
        {
            status.apply_analysis(analysis);
        }
        Some(status)
    }

    // Progress only redraws the settings; completion also invalidates the library views.
    pub(crate) fn poll_library_scan(&mut self, settings: &Settings, catalog: &mut Catalog) -> Option<bool> {
        if let Some(LibraryScan::Checking(receiver)) = &self.scan {
            self.scan = Some(match receiver.try_recv() {
                Err(TryRecvError::Empty) => return None,
                Err(error) => LibraryScan::FolderError(error.to_string()),
                Ok(Err(error)) => LibraryScan::FolderError(error),
                Ok(Ok(plan)) => LibraryScan::Review(plan),
            });
            return Some(true);
        }
        if matches!(self.scan, Some(LibraryScan::FolderChanged)) {
            self.scan = settings.refresh_local_tracks(catalog).err()
                .map(|error| LibraryScan::FolderError(error.to_string()));
            return Some(true);
        }
        let Some(LibraryScan::Running { receiver, folder, progress }) = &mut self.scan else {
            return None;
        };
        let lang = settings.language();
        let mut changed = false;
        let result = loop {
            match receiver.try_recv() {
                Ok(ScanUpdate::Counting(index)) => {
                    *folder = index;
                    *progress = None;
                    changed = true;
                }
                Ok(ScanUpdate::Progress(done, total)) => {
                    *progress = Some((done, total));
                    changed = true;
                }
                Ok(ScanUpdate::Finished(result)) => break result,
                Err(TryRecvError::Empty) => return changed.then_some(false),
                Err(TryRecvError::Disconnected) => {
                    diagnostics::error("library", "Scan worker disconnected");
                    break Err(lang
                        .tr(
                            "The scan was interrupted.",
                            "L’analyse a été interrompue.",
                            "El escaneo se interrumpió.",
                        )
                        .into());
                }
            }
        };
        // A scan of one folder may have committed even if the other was offline.
        let result = settings.refresh_local_tracks(catalog).map_err(|error| {
            diagnostics::failure("library", "Catalog refresh after scan failed", &error);
            error.to_string()
        }).and(result);
        if let Ok(report) = &result {
            if report.added_video {
                self.video_component.request();
            }
            diagnostics::info(
                "library",
                format_args!(
                    "Scan complete: added={}, existing={}, duplicates={}, marked_local={}, skipped={}",
                    report.added, report.existing, report.duplicates, report.marked_local, report.skipped,
                ),
            );
        }
        if let Err(message) = &result {
            self.operation_notices.push_notice(lang.tr("Scan incomplete","Analyse incomplète","Análisis incompleto").into(),Some(message.clone()),ui::NoticeKind::Warning);
        } else if let Ok(report) = &result {
            if report.versions+report.review>0 {
                self.operation_notices.push_notice(crate::versions::summary(lang,report.versions,report.review),None,ui::NoticeKind::Success);
            }
            if report.added > 0 || (report.existing > 0 && self.management_open()
                && catalog.music_tracks.iter().any(|t| t.bpm.is_none() && t.file_path.is_some())) {
                self.bpm_scan = bpm::Scan::Offered;
            }
            if report.missing > 0 {
                self.operation_notices.push_notice(lang.tr("Missing files","Fichiers introuvables","Archivos no encontrados").into(),Some(report.missing.to_string()),ui::NoticeKind::Warning);
            }
        }
        self.scan = Some(LibraryScan::Finished(result));
        Some(true)
    }

    pub(crate) fn poll_bpm_scan(
        &mut self,
        settings: &Settings,
        catalog: &mut Catalog,
        tx: &mut Tx,
    ) -> Option<bool> {
        self.bpm_scan.poll(settings, catalog, tx)
    }

    fn management_open(&self) -> bool {
        matches!(&self.dialog, Some(AudioDialog::Settings { references, .. })
            if matches!(references.section, SettingsSection::Management))
    }

    pub(crate) fn bpm_scan_toast(&self, lang: Language, app: &App) -> Option<El> {
        if !self.management_open() {
            let kit = &app.dialog_kit();
            let status = match &self.scan {
                Some(LibraryScan::Running { folder, progress, .. }) =>
                    Some(library_scan_progress(*folder, *progress, lang, kit)),
                _ if self.bpm_scan.running() => self.bpm_scan.progress_view(lang, kit),
                _ => None,
            };
            if let Some(status) = status {
                return Some(col().key("scan-progress").role("status").w_full().max_w(420.)
                    .radius(8.).fill(kit.c.layer_01).border(1., kit.c.text_base.alpha(0.65))
                    .padding(12.).child(status).into());
            }
        }
        self.bpm_scan.toast(lang, app)
    }

    fn poll_search(&mut self, settings: &Settings) -> bool {
        let lang = settings.language();
        let Some(AudioDialog::Searching(search)) = &self.dialog else {
            return false;
        };
        let result = match search.result.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => Err(lang
                .tr(
                    "The search was interrupted.",
                    "La recherche a été interrompue.",
                    "La búsqueda se interrumpió.",
                )
                .into()),
        };
        let title = search.title.clone();
        let action = search.action;
        self.dialog = None;
        match result {
            Ok(files) if files.is_empty() => self.notice(
                lang.tr(
                    "No files found",
                    "Aucun fichier trouvé",
                    "No se encontraron archivos",
                ),
                match lang {
                    Language::English => format!("No audio file in the library matches “{title}”."),
                    Language::French => format!(
                        "Aucun fichier audio ne correspond à « {title} » dans la bibliothèque."
                    ),
                    Language::Spanish => {
                        format!("Ningún archivo de audio de la biblioteca coincide con «{title}».")
                    }
                },
            ),
            Ok(files) => self.use_files(action, title, files, settings),
            Err(error) => self.notice(
                lang.tr(
                    "Could not scan the library",
                    "Impossible de parcourir la bibliothèque",
                    "No se pudo explorar la biblioteca",
                ),
                error,
            ),
        }
        true
    }

    fn notice(&mut self, heading: &'static str, message: String) {
        self.dialog = Some(AudioDialog::Notice { heading, message });
    }

    pub(crate) fn report_audio_setting_error(&mut self, lang: Language, error: rusqlite::Error) {
        self.notice(
            lang.tr(
                "Could not save the audio settings",
                "Impossible d’enregistrer les réglages audio",
                "No se pudieron guardar los ajustes de audio",
            ),
            error.to_string(),
        );
    }

    fn use_file(&mut self, action: FileAction, title: String, path: &Path, settings: &Settings) {
        match action {
            FileAction::Preview {
                track,
                source,
                sequence_index,
            } => {
                if self.start_preview(track, source, title, path.to_owned(), settings) {
                    if let (Some(sequence), Some(index)) =
                        (&mut self.preview_sequence, sequence_index)
                    {
                        sequence.current = Some(index);
                        sequence.next = index + 1;
                    }
                }
            }
            FileAction::Queue(track) => self.queue_broadcast(settings, track, path),
            FileAction::Reveal => self.reveal(path, settings.language()),
        }
    }

    fn use_files(
        &mut self,
        action: FileAction,
        title: String,
        files: Vec<PathBuf>,
        settings: &Settings,
    ) {
        if let [path] = files.as_slice() {
            self.use_file(action, title, path, settings);
        } else {
            self.dialog = Some(AudioDialog::Choose {
                action,
                title,
                files,
            });
        }
    }

    fn queue_broadcast(&mut self, settings: &Settings, track: i64, path: &Path) {
        match self.broadcast.add(settings, track, path) {
            Ok(duplicates) => self.notify_broadcast_added(settings, 1, &duplicates),
            Err(error) => self.notice(
                settings.language().tr(
                    "Could not add the track to Broadcast",
                    "Impossible d’ajouter le morceau à la diffusion",
                    "No se pudo añadir el tema a la difusión",
                ),
                error,
            ),
        }
    }

    pub(crate) fn notify_broadcast_added(
        &mut self,
        settings: &Settings,
        count: usize,
        duplicates: &[String],
    ) {
        let lang = settings.language();
        let label = if count == 1 {
            lang.tr(
                "track added to the Broadcast list",
                "morceau ajouté à la liste de diffusion",
                "tema añadido a la lista de difusión",
            )
        } else {
            lang.tr(
                "tracks added to the Broadcast list",
                "morceaux ajoutés à la liste de diffusion",
                "temas añadidos a la lista de difusión",
            )
        };
        if count > 0 {
            self.addition.start(count);
        }
        if count > 0 && duplicates.is_empty() {
            self.operation_notices.push(format!("{count} {label}"), None);
        }
        self.warn_broadcast_duplicates(settings, duplicates);
    }

    pub(crate) fn warn_broadcast_duplicates(&mut self, settings: &Settings, duplicates: &[String]) {
        let lang = settings.language();
        let warning = match duplicates {
            [] => return,
            [title] => {
                let label = lang.tr("Already scheduled", "Déjà programmé", "Ya programado");
                format!("{label} : {title}")
            }
            duplicates => {
                let label = lang.tr(
                    "duplicate tracks in Broadcast",
                    "doublons dans la diffusion",
                    "temas duplicados en la difusión",
                );
                format!("{} {label}", duplicates.len())
            }
        };
        self.operation_notices.warn_duplicate(warning);
        let broadcast = (!matches!(self.broadcast.transport, crate::broadcast::Transport::Idle))
            .then_some(&self.broadcast.playback);
        match self.preview.preview_alert(settings, broadcast) {
            Ok(player) => self.duplicate_audio = Some(player),
            Err(error) => diagnostics::failure(
                "audio.preview", "Could not play duplicate alert", error.as_ref(),
            ),
        }
    }

    pub(crate) fn track_duration(&self, track: &Track) -> Option<Duration> {
        self.durations.get(track.playback_path()?, false, 0, None, self.waker.as_ref())
    }

    pub(crate) fn invalidate_durations(&mut self) {
        self.durations = durations::Durations::default();
        self.durations_revision += 1;
    }

    pub(crate) fn tanda_duration<'a>(
        &self,
        tracks: impl Iterator<Item = Option<&'a Track>>,
    ) -> Option<Duration> {
        sum_durations(tracks.map(|track| {
            let track = track?;
            let duration = self.durations.get(
                track.playback_path()?,
                false,
                track.start_ms,
                track.end_ms,
                self.waker.as_ref(),
            )?;
            Some(duration.div_f32(audio::speed_factor(track.audio.speed)))
        }))
    }

    pub(crate) fn broadcast_duration(&self, entry: &crate::broadcast::Entry) -> Option<Duration> {
        let queue = &self.broadcast;
        let source = self.durations.get(
            entry.path.as_deref()?,
            queue.trim_silence,
            entry.start_ms,
            entry.end_ms,
            self.waker.as_ref(),
        );
        queue.scheduled_duration(entry, source)
    }

    pub(crate) fn broadcast_duration_pending(&self, entry: &crate::broadcast::Entry) -> bool {
        entry.path.as_deref().is_some_and(|path| self.durations.awaiting_duration(path))
    }

    pub(crate) fn broadcast_duration_estimated(&self, entry: &crate::broadcast::Entry) -> bool {
        self.broadcast.trim_silence
            && !(self.broadcast.current() == Some(entry.id)
                && self.broadcast.playback.playing.as_ref().is_some_and(|track| track.duration.is_some()))
            && entry.path.as_deref().is_some_and(|path| self.durations.awaiting_trim(path))
    }

    fn queue_preview_for_broadcast(&mut self, settings: &Settings) {
        let (Some(track), Some(playing)) = (self.preview_track, &self.preview.playing) else {
            return;
        };
        let path = playing.path.clone();
        self.queue_broadcast(settings, track.id, &path);
    }

    pub(crate) fn reveal(&mut self, path: &Path, lang: Language) {
        if let Err(error) = audio::reveal(path, lang) {
            self.notice(
                lang.tr(
                    "Could not reveal the file",
                    "Impossible d’afficher le fichier",
                    "No se pudo mostrar el archivo",
                ),
                error.to_string(),
            );
        }
    }

    pub(crate) fn play_preview(
        &mut self,
        source: PreviewSource,
        track: PreviewTrack,
        title: String,
        path: PathBuf,
        settings: &Settings,
    ) {
        if self.toggle_preview_source(source) {
            return;
        }
        self.preview_sequence = None;
        self.start_preview(track, source, title, path, settings);
    }

    pub(crate) fn candidate_position(&self, path: &Path) -> Option<Duration> {
        let playing = self.preview.playing.as_ref()?;
        (self.preview_track.is_none()
            && !self.preview.output_failed()
            && playing.path == path
            && !playing.player.empty())
            .then(|| playing.position())
    }

    pub(crate) fn candidate_preview(&mut self, path: &Path, settings: &Settings, target: Option<Duration>) {
        self.candidate_preview_error = None;
        if self.candidate_position(path).is_some() {
            if let Some(target) = target {
                self.seek_preview(target, settings.language());
            } else {
                self.preview.set_paused(!self.preview.is_paused());
            }
            return;
        }

        let title = path
            .file_name()
            .unwrap_or(path.as_os_str())
            .to_string_lossy();
        match self.preview.play(
            title.into_owned(),
            path.to_owned(),
            settings,
            PlaybackMode::Preview,
            None,
            crate::catalog::TrackPlayback {
                start_ms: target.unwrap_or_default().as_millis() as u32,
                ..Default::default()
            },
            audio::VolumeNormalization::for_playback(settings.normalize_playback()),
        ) {
            Ok(()) => {
                self.preview_track = None;
                self.preview_source = None;
                if !matches!(
                    self.dialog,
                    Some(AudioDialog::Choose {
                        action: FileAction::Preview {
                            sequence_index: Some(_),
                            ..
                        },
                        ..
                    })
                ) {
                    self.preview_sequence = None;
                }
                self.scrub_position = None;
            }
            Err(error) => {
                self.stop_candidate_preview();
                let heading = settings.language().tr(
                    "Could not preview the file",
                    "Préécoute impossible",
                    "No se pudo escuchar el archivo",
                );
                self.candidate_preview_error =
                    Some((path.to_owned(), format!("{heading}: {error}")));
            }
        }
    }

    pub(crate) fn stop_candidate_preview(&mut self) {
        self.candidate_preview_error = None;
        if self.preview_track.is_none() && self.preview.playing.is_some() {
            self.clear_preview_playback();
        }
    }

    pub(crate) fn preview_sequence(
        &mut self,
        source: PreviewSource,
        catalog: &Catalog,
        settings: &Settings,
        tracks: impl IntoIterator<Item = PreviewTrack>,
    ) {
        if self.toggle_preview_source(source) {
            return;
        }
        let tracks: Vec<_> = tracks.into_iter().collect();
        if tracks.is_empty() {
            self.preview_sequence = None;
            return;
        }
        self.preview_sequence = Some(PreviewSequence {
            source,
            tracks,
            auto_advance: true,
            current: None,
            next: 0,
        });
        self.preview.clear_playing();
        self.preview_track = None;
        self.preview_source = None;
        self.scrub_position = None;
        self.advance_preview(catalog, settings);
    }

    fn advance_preview(&mut self, catalog: &Catalog, settings: &Settings) -> bool {
        let Some(sequence) = &mut self.preview_sequence else {
            return false;
        };
        let index = sequence.next;
        if index >= sequence.tracks.len() {
            return false;
        }
        sequence.next += 1;
        self.play_sequence_track(index, catalog, settings);
        true
    }

    fn previous_preview_index(&self) -> Option<usize> {
        self.preview_sequence.as_ref()?.current?.checked_sub(1)
    }

    fn play_sequence_track(&mut self, index: usize, catalog: &Catalog, settings: &Settings) {
        let Some((track, source)) = self.preview_sequence.as_ref().and_then(|sequence| {
            sequence
                .tracks
                .get(index)
                .map(|&track| (track, sequence.source_for(track)))
        })
        else {
            return;
        };
        let lang = settings.language();
        match catalog.find_track(track.id) {
            Some(entry)
                if entry.can_find_file()
                    && (entry.file_path.is_some() || settings.music_directory().is_some()) =>
            {
                self.find_track(
                    settings,
                    catalog,
                    entry,
                    FileAction::Preview {
                        track,
                        source,
                        sequence_index: Some(index),
                    },
                );
            }
            entry => {
                let label =
                    entry.map_or_else(|| format!("#{}", track.id), |entry| entry.title.clone());
                self.notice(
                    lang.tr(
                        "Audio file unavailable",
                        "Fichier audio indisponible",
                        "Archivo de audio no disponible",
                    ),
                    label,
                );
            }
        }
    }

    fn start_preview(
        &mut self,
        track: PreviewTrack,
        source: PreviewSource,
        title: String,
        path: PathBuf,
        settings: &Settings,
    ) -> bool {
        self.karaoke_end=None;
        self.karaoke_trial = false;
        let lang = settings.language();
        // A queued path can outlive a preference change (or a missing restoration).
        // Resolve its owner, including a local file chosen for a discovery recording.
        use rusqlite::OptionalExtension;
        let version = settings.db.query_row(
            "SELECT file_path, restored_file_path, prefer_restored OR ?3, original_restored,
                    coalesce(title,''), coalesce(artist, '')
             FROM tracks WHERE (restored_file_path IS NOT NULL OR original_restored)
               AND (file_path=?1 OR restored_file_path=?1) ORDER BY id=?2 DESC, id LIMIT 1",
            rusqlite::params![path.to_str(),track.id,settings.always_restored],
            |r| Ok((r.get::<_,String>(0)?,crate::restoration::Version::from_row(r,1)?,
                r.get::<_,String>(4)?,r.get::<_,String>(5)?))
        ).optional();
        let (path,title) = match version {
            Ok(Some((original,version,mut name,artist))) => {
                if version.restored() {name=format!("{name} · {}",crate::restoration::badge(lang));}
                if !artist.is_empty() {name=format!("{name} — {artist}");}
                (version.chosen().map(Path::to_owned).unwrap_or_else(||original.into()),name)
            }
            Ok(None) => (path,title),
            Err(error) => {
                self.notice(lang.tr("Preview unavailable","Préécoute indisponible","Escucha previa no disponible"),error.to_string());
                return false;
            }
        };
        let mut result = settings
            .track_playback(track.id)
            .map_err(Into::into)
            .and_then(|mut playback| {
                let draft = self.preview_track_draft(track.id);
                let gains = match draft.gains {
                    Some(gains) => Some(gains),
                    None => self.preview_equalizer_override(settings, source)?,
                };
                if let Some(gains) = gains {
                    playback.audio.gains = gains;
                }
                if let Some(speed) = draft.speed {
                    playback.audio.speed = speed;
                }
                self.preview.play(
                    title.clone(),
                    path.clone(),
                    settings,
                    PlaybackMode::Preview,
                    None,
                    playback,
                    audio::VolumeNormalization::for_playback(settings.normalize_playback()),
                )
            });
        if result.is_err() {
            for (file, mut playback) in crate::versions::fallback(&settings.db, track.id, Some(&path)) {
                if let Ok(Some(gains)) = self.preview_equalizer_override(settings, source) {
                    playback.audio.gains = gains;
                }
                if self.preview.play(
                    title.clone(), file.clone(), settings, PlaybackMode::Preview,
                    None, playback,
                    audio::VolumeNormalization::for_playback(settings.normalize_playback()),
                ).is_ok() {
                    self.operation_notices.push_notice(
                        crate::versions::backup_label(lang).into(),
                        Some(file.display().to_string()),
                        ui::NoticeKind::Warning,
                    );
                    result = Ok(());
                    break;
                }
            }
        }
        if let Err(error) = result {
            self.notice(
                lang.tr(
                    "Could not preview the track",
                    "Écoute impossible",
                    "No se pudo escuchar el tema",
                ),
                format!("{title}\n{error}"),
            );
            false
        } else {
            if self.preview_track != Some(track) {
                self.lyrics.close();
            }
            self.preview_track = Some(track);
            self.preview_source = Some(source);
            self.preview_waveform = None;
            self.scrub_position = None;
            true
        }
    }

    fn preview_equalizer_override(
        &self,
        settings: &Settings,
        source: PreviewSource,
    ) -> rusqlite::Result<Option<[i8; 3]>> {
        match source {
            PreviewSource::Suggestion(_, eq) => Ok(eq),
            PreviewSource::Tanda(id) | PreviewSource::TandaTrack(Some(id), _) => {
                crate::tandas::read_equalizer(&settings.db, id)
            }
            PreviewSource::Broadcast(id) => Ok(self
                .broadcast
                .entries
                .iter()
                .find(|entry| entry.id == id)
                .and_then(|entry| entry.equalizer)),
            _ => Ok(None),
        }
    }

    pub(crate) fn preview_track(&self) -> Option<(PreviewTrack, &Path)> {
        Some((self.preview_track?, &self.preview.playing.as_ref()?.path))
    }

    pub(crate) fn active_preview(&self) -> Option<(PreviewTrack, &Path)> {
        let status = self.status?;
        if status.ended || status.failed {
            return None;
        }
        self.preview_track()
    }

    #[cfg(test)]
    pub(crate) fn preview_speed_for_test(&self) -> Option<u8> {
        self.preview.playing.as_ref().map(|playing| playing.speed)
    }

    #[cfg(test)]
    pub(crate) fn preview_sequence_source_for_test(&self) -> Option<PreviewSource> {
        self.preview_sequence.as_ref().map(|s| s.source)
    }

    #[cfg(test)]
    pub(crate) fn set_broadcast_preview_for_test(&mut self, id: i64) {
        self.preview_source = Some(PreviewSource::Broadcast(id));
    }

    #[cfg(test)]
    pub(crate) fn set_preview_for_test(&mut self, track: PreviewTrack, playing: audio::Playing) {
        self.preview_track = Some(track);
        self.preview_source = Some(
            self.preview_sequence
                .as_ref()
                .map_or(PreviewSource::Track(track), |sequence| sequence.source_for(track)),
        );
        self.preview.playing = Some(playing);
        if let Some(sequence) = &mut self.preview_sequence {
            sequence.current = sequence.tracks.iter().position(|&entry| entry == track);
            if let Some(index) = sequence.current {
                sequence.next = index + 1;
            }
        }
    }

    pub fn dialog(
        &self,
        app: &App,
        settings: &Settings,
        window_size: Option<[f32; 2]>,
        layers: &mut Vec<El>,
    ) {
        let kit = &app.dialog_kit();
        if self.organize.open() {
            self.organize.dialog(app, kit, window_size, layers);
            return;
        }
        let lang = settings.language();
        let can_reset = self.can_reset(app);
        let mut select_layers = Vec::new();
        let dialog = match &self.dialog {
            Some(AudioDialog::Settings {
                confirm_reset: true,
                error,
                ..
            }) => {
                reset_confirmation(app, error.as_deref(), layers);
                return;
            }
            Some(AudioDialog::Settings {
                references:
                    references @ reference_ui::Panel {
                        section: SettingsSection::Appearance(panel),
                        ..
                    },
                ..
            }) => {
                let body = panel.view(app, settings, kit);
                settings_window(app, kit, references, body, None, window_size)
            }
            Some(AudioDialog::Settings { references, .. })
                if matches!(references.section, SettingsSection::Shortcuts) =>
            {
                settings_window(app, kit, references, ui::commands::settings(app, kit), None, window_size)
            }
            Some(AudioDialog::Settings { references, .. })
                if matches!(references.section, SettingsSection::SecondaryDisplay) =>
            {
                let body = crate::secondary_display::settings_view(
                    app, settings, kit, window_size.map_or(640.0, |size| size[0]),
                );
                settings_window(app, kit, references, body, None, window_size)
            }
            Some(AudioDialog::Settings { references, .. })
                if matches!(references.section, SettingsSection::LocalModels) =>
            {
                let body = self.local_models.view(app, settings, kit);
                settings_window(app, kit, references, body, None, window_size)
            }
            Some(AudioDialog::Settings { references, .. })
                if matches!(references.section, SettingsSection::Reference(_)) =>
            {
                let body = references.view(app, settings, &mut select_layers);
                settings_window(app, kit, references, body, None, window_size)
            }
            Some(AudioDialog::Settings {
                error,
                references:
                    references @ reference_ui::Panel {
                        section: SettingsSection::Management,
                        ..
                    },
                ..
            }) => {
                let scanning = self.library_busy();
                let directory = settings.music_directory().map_or_else(
                    || {
                        lang.tr(
                            "Choose a folder to search for tracks.",
                            "Choisissez le dossier dans lequel rechercher les morceaux.",
                            "Elige la carpeta en la que buscar los temas.",
                        )
                        .into()
                    },
                    |path| path.display().to_string(),
                );
                let mut body = col()
                    .padding(16.0)
                    .gap(8.0)
                    .w_full()
                    .child(
                        text(lang.tr(
                            "Music library folder",
                            "Dossier de la bibliothèque musicale",
                            "Carpeta de la biblioteca musical",
                        ))
                        .font(kit.ty.body_medium)
                        .color(kit.c.text_base),
                    )
                    .child(copy(directory, kit).wrap_anywhere())
                    .child(
                        row()
                            .gap(8.0)
                            .flex_wrap()
                            .child(
                                action(if settings.music_directory().is_some() {
                                    lang.tr("Change folder", "Changer de dossier", "Cambiar carpeta")
                                } else { lang.tr(
                                    "Choose a folder",
                                    "Choisir un dossier",
                                    "Elegir una carpeta",
                                ) })
                                .disabled(!self.can_pick_folder(app))
                                .on_press_tx(pick_folder)
                                .build(kit),
                            )
                            .child(
                                action(lang.tr(
                                    "Scan libraries",
                                    "Analyser les bibliothèques",
                                    "Analizar bibliotecas",
                                ))
                                .disabled(
                                    scanning
                                        || self.repair.busy()
                                        || self.bpm_scan.running()
                                        || self.metadata_scan.running()
                                        || settings.music_directory().is_none(),
                                )
                                .on_press_tx(scan_library)
                                .build(kit),
                            ),
                    );
                body = body.child(folders::controls(app,settings,kit));
                match &self.scan {
                    Some(LibraryScan::Checking(_)) => {
                        body = body.child(row().gap(8.0).center_y()
                            .child(crate::loading::dancers(kit))
                            .child(copy(lang.tr("Checking files", "Vérification des fichiers", "Verificando archivos"), kit)));
                    }
                    Some(LibraryScan::Review(plan)) => {
                        let (found, missing, conflicts) = (plan.count(), plan.missing, plan.conflicts);
                        let summary = match lang {
                            Language::French => format!("Fichiers à relier : {found} · Introuvables : {missing} · Conflits : {conflicts}"),
                            Language::English => format!("Files to relink: {found} · Missing: {missing} · Conflicts: {conflicts}"),
                            Language::Spanish => format!("Archivos para vincular: {found} · No encontrados: {missing} · Conflictos: {conflicts}"),
                        };
                        body = body.child(copy(plan.directory.display().to_string(), kit).wrap_anywhere())
                            .child(copy(summary, kit));
                        if plan.by_path_only > 0 {
                            let label = lang.tr(
                                "Matched by folder and filename only",
                                "Correspondances par dossier et nom de fichier uniquement",
                                "Coincidencias solo por carpeta y nombre de archivo",
                            );
                            body = body.child(copy(format!("{label} : {}", plan.by_path_only), kit));
                        }
                        if let Some(path) = &plan.example {
                            let message = lang.tr(
                                "Check this file before changing folders",
                                "Vérifiez ce fichier avant de changer de dossier",
                                "Verifica este archivo antes de cambiar de carpeta",
                            );
                            body = body.child(copy(format!("{message} : {path}"), kit).wrap_anywhere().color(kit.c.danger.fg));
                        } else if missing > 0 {
                            body = body.child(copy(lang.tr(
                                "Missing files will keep their previous paths.",
                                "Les fichiers introuvables conserveront leur ancien chemin.",
                                "Los archivos no encontrados conservarán su ruta anterior.",
                            ), kit));
                        }
                        body = body.child(row().gap(8.0).flex_wrap()
                            .child(action(if plan.previous == plan.directory {
                                lang.tr("Relink files", "Rétablir les liens", "Volver a vincular archivos")
                            } else {
                                lang.tr("Use this folder", "Utiliser ce dossier", "Usar esta carpeta")
                            })
                                .disabled(conflicts > 0 || (plan.previous == plan.directory && found == 0))
                                .on_press(confirm_folder).build(kit))
                            .child(action(lang.cancel()).on_press(|app: &mut App| app.audio.scan = None).build(kit)));
                    }
                    Some(LibraryScan::FolderError(error)) => {
                        body = body.child(copy(error.clone(), kit).wrap_anywhere().color(kit.c.danger.fg));
                    }
                    Some(LibraryScan::FolderChanged) => {}
                    Some(LibraryScan::Running { .. }) => {}
                    Some(LibraryScan::Finished(Ok(report))) => {
                        let ScanReport {
                            added,
                            existing,
                            duplicates,
                            marked_local,
                            skipped,
                            missing,
                            ..
                        } = report;
                        let summary = match lang {
                            Language::English => format!(
                                "Scan complete. Tracks added: {added} · Already imported: {existing} · Duplicate files ignored: {duplicates} · Catalogue tracks marked local: {marked_local} · Entries skipped: {skipped}"
                            ),
                            Language::French => format!(
                                "Scan terminé. Pistes ajoutées : {added} · Déjà importées : {existing} · Doublons ignorés : {duplicates} · Pistes du catalogue marquées comme locales : {marked_local} · Entrées ignorées : {skipped}"
                            ),
                            Language::Spanish => format!(
                                "Escaneo completado. Temas añadidos: {added} · Ya importados: {existing} · Duplicados ignorados: {duplicates} · Temas del catálogo marcados como locales: {marked_local} · Entradas omitidas: {skipped}"
                            ),
                        };
                        body = body.child(row().gap(8.).items_start()
                            .child(crate::motion::feedback(
                                icon(kit.glyph.check, 18.).color(kit.c.text_accent).a11y_hidden(), false,
                            ))
                            .child(copy(summary, kit).min_w(0.).grow(1.)));
                        if report.versions+report.review>0{
                            body=body.child(copy(crate::versions::summary(lang,report.versions,report.review),kit));
                        }
                        if *missing > 0 {
                            body=body.child(copy(format!("{} : {missing}",lang.tr("Missing files","Fichiers introuvables","Archivos no encontrados")),kit));
                        }
                    }
                    Some(LibraryScan::Finished(Err(error))) => {
                        let message = lang.tr(
                            "Could not scan the library",
                            "Impossible de scanner la bibliothèque",
                            "No se pudo escanear la biblioteca",
                        );
                        body = body
                            .child(copy(format!("{message}: {error}"), kit).color(kit.c.danger.fg));
                    }
                    None => {}
                }
                body = body
                    .child(app.divider(kit, Divider::horizontal()))
                    .child(self.bpm_scan.view(lang, kit, can_reset))
                    .child(app.divider(kit, Divider::horizontal()))
                    .child(self.backup.view(app, kit, settings.music_directory().is_some()))
                    .child(app.divider(kit, Divider::horizontal()))
                    .child(self.metadata_scan.view(lang, kit, self.can_organize(app)))
                    .child(app.divider(kit, Divider::horizontal()))
                    .child(self.repair.view(app, settings, can_reset))
                    .child(app.divider(kit, Divider::horizontal()))
                    .child(crate::versions::panel::settings(app,kit,can_reset))
                    .child(app.divider(kit, Divider::horizontal()))
                    .child(self.organize.section(
                        lang,
                        kit,
                        settings.music_directory().is_some() && self.can_organize(app),
                    ))
                    .child(app.divider(kit, Divider::horizontal()))
                    .child(
                        text(lang.tr("Reset", "Réinitialisation", "Restablecimiento"))
                            .font(kit.ty.body_medium)
                            .color(kit.c.text_base),
                    )
                    .child(copy(
                        lang.tr(
                            "This button opens a confirmation dialog. Confirming permanently removes imported tracks, playlists, tandas and custom data from the app and clears the broadcast queue. Your audio files stay on disk.",
                            "Ce bouton ouvre une fenêtre de confirmation. Si vous confirmez, vos morceaux importés, vos playlists, vos tandas et vos données personnalisées seront supprimés de l’application de façon définitive. La file de diffusion sera vidée. Vos fichiers audio resteront sur le disque.",
                            "Este botón abre un cuadro de confirmación. Si confirmas, se eliminarán definitivamente de la aplicación los temas importados, las listas, las tandas y los datos personalizados, y se vaciará la cola de difusión. Tus archivos de audio se conservarán en el disco.",
                        ),
                        kit,
                    ))
                    .child(row().child(
                        action(lang.tr(
                            "Reset application",
                            "Réinitialiser l’application",
                            "Restablecer la aplicación",
                        ))
                        .variant(ButtonVariant::Danger)
                        .disabled(!can_reset)
                        .on_press(|app: &mut App| set_reset_confirmation(app, true))
                        .build(kit)
                        .no_press_on_return()
                        .key("reset-application"),
                    ));
                settings_window(app, kit, references, body.into(), error.as_deref(), window_size)
            }
            Some(AudioDialog::Settings {
                custom_url_draft,
                error,
                outputs,
                references,
                ..
            }) => {
                let mut body = col()
                    .padding(16.0)
                    .gap(8.0)
                    .w_full()
                    .child(language_picker(app, kit, lang, &mut select_layers))
                    .child(action(ui::tour::title(lang))
                        .variant(ButtonVariant::Outline)
                        .on_press(ui::tour::open)
                        .build(kit)
                        .key("settings-tour"))
                    .children(crate::ui::updates::settings(app, kit).map(|updates| {
                        col().gap(8.0).child(app.divider(kit, Divider::horizontal())).child(updates)
                    }))
                    .child(app.divider(kit, Divider::horizontal()));
                let devices = match outputs {
                    Ok(devices) => devices.as_slice(),
                    Err(error) => {
                        let message = lang.tr(
                            "Could not list audio outputs",
                            "Impossible de lister les sorties audio",
                            "No se pudieron enumerar las salidas de audio",
                        );
                        body = body
                            .child(copy(format!("{message}: {error}"), kit).color(kit.c.danger.fg));
                        &[]
                    }
                };
                for mode in PlaybackMode::ALL {
                    body = body.child(output_picker(
                        app,
                        kit,
                        settings,
                        mode,
                        devices,
                        &mut select_layers,
                    ));
                }
                body = body.child(copy(
                    lang.tr(
                        "Output changes apply the next time you play a track.",
                        "La nouvelle sortie sera utilisée à la prochaine lecture.",
                        "El cambio de salida se aplica al reproducir el próximo tema.",
                    ),
                    kit,
                ));
                body = body.child(
                    row().gap(8.0).child(
                        action(lang.tr(
                            "Refresh outputs",
                            "Actualiser les sorties",
                            "Actualizar las salidas",
                        ))
                        .variant(ButtonVariant::Outline)
                        .on_press(|s: &mut App| {
                            if let Some(AudioDialog::Settings { outputs, .. }) = &mut s.audio.dialog
                            {
                                *outputs = audio::output_devices();
                            }
                        })
                        .build(kit),
                    ),
                );
                body = body
                    .child(app.divider(kit, Divider::horizontal()))
                    .child(
                        Switch::new(settings.normalize_playback())
                            .label(lang.tr(
                                "Equalize track volume",
                                "Égaliser le volume des morceaux",
                                "Igualar el volumen de los temas",
                            ))
                            .standard()
                            .on_toggle(move |app: &mut App| {
                                let Ok((_, settings)) = &mut app.catalog else {
                                    return;
                                };
                                if let Err(error) =
                                    settings.set_normalize_playback(!settings.normalize_playback())
                                {
                                    app.error = Some((lang.settings(), error.to_string()));
                                }
                            })
                            .build(kit)
                            .key("normalize-playback"),
                    )
                    .child(copy(
                        lang.tr(
                            "Reduces volume differences between tracks in preview and broadcast. Takes effect with the next track.",
                            "Réduit les écarts de volume entre les morceaux en préécoute et en diffusion. S’applique dès le prochain morceau.",
                            "Reduce las diferencias de volumen entre temas en preescucha y emisión. Se aplica a partir del próximo tema.",
                        ),
                        kit,
                    ))
                    .child(app.divider(kit, Divider::horizontal()))
                    .child(Switch::new(settings.always_restored)
                        .label(lang.tr("Always use restored tracks","Toujours prendre les morceaux restaurés","Usar siempre los temas restaurados"))
                        .standard()
                        .on_toggle(move |app: &mut App| {
                            let Ok((catalog,settings)) = &mut app.catalog else {return};
                            let enabled = !settings.always_restored;
                            let result = (|| {
                                let tx = settings.db.transaction()?;
                                tx.execute("INSERT OR REPLACE INTO settings(key,value) VALUES ('always_restored',?1)", [enabled.to_string()])?;
                                let tracks = crate::catalog::read_tracks(&tx,true)?;
                                tx.commit()?;
                                catalog.music_tracks = tracks;
                                settings.always_restored = enabled;
                                Ok::<_,rusqlite::Error>(())
                            })();
                            if let Err(e) = result {app.error=Some((lang.settings(),e.to_string()));return;}
                            app.audio.broadcast.refresh(settings);
                            app.tracks_imported();
                        }).build(kit))
                    .child(listening_service_settings(app, settings, custom_url_draft.as_ref(), kit))
                    .child(app.divider(kit, Divider::horizontal()))
                    .child(text(broadcast_equalizer_label(lang))
                        .font(kit.ty.body_medium)
                        .color(kit.c.text_base))
                    .child(broadcast_equalizer(app, settings));
                settings_window(
                    app,
                    kit,
                    references,
                    body.into(),
                    error.as_deref(),
                    window_size,
                )
            }
            Some(AudioDialog::Searching(search)) => {
                let title = &search.title;
                let message = match lang {
                    Language::English => format!("Searching for “{title}”…"),
                    Language::French => format!("Recherche de « {title} »…"),
                    Language::Spanish => format!("Buscando «{title}»…"),
                };
                Dialog::new(
                    "audio-search",
                    lang.tr("Audio search", "Recherche audio", "Búsqueda de audio"),
                )
                .fit()
                .child(
                    col()
                        .padding(16.0)
                        .gap(12.0)
                        .child(
                            row()
                                .center_y()
                                .gap(8.0)
                                .child(crate::loading::dancers(kit))
                                .child(copy(message, kit).shrink()),
                        )
                        .child(
                            row()
                                .child(spacer())
                                .child(close_button(lang.cancel(), kit)),
                        ),
                )
            }
            Some(AudioDialog::Choose { title, files, .. }) => {
                let choices = files.iter().enumerate().map(|(index, path)| {
                    let relative = settings
                        .music_directory()
                        .and_then(|root| path.strip_prefix(root).ok())
                        .unwrap_or(path);
                    let choose = action(&relative.display().to_string())
                        .variant(ButtonVariant::Outline)
                        .help(path.display().to_string())
                        .on_press(move |s: &mut App| {
                            if let (
                                Ok((_, settings)),
                                Some(AudioDialog::Choose {
                                    action,
                                    title,
                                    files,
                                }),
                            ) = (&s.catalog, s.audio.dialog.take())
                            {
                                if let Some(path) = files.get(index) {
                                    s.audio.use_file(action, title, path, settings);
                                }
                                s.audio.stop_candidate_preview();
                            }
                        })
                        .build(kit)
                        .key(format!("file-{index}"))
                        .grow(1.0)
                        .min_w(0.0);
                    col()
                        .gap(4.0)
                        .child(
                            row()
                                .gap(8.0)
                                .center_y()
                                .child(candidate_preview_button(app, path, index))
                                .child(choose),
                        )
                        .children(candidate_preview_error(app, path))
                });
                let viewport = col()
                    .key("file-choices")
                    .grow(1.0)
                    .min_h(0.0)
                    .scroll(ScrollSpec::default())
                    .child(col().padding(16.0).gap(6.0).children(choices));
                Dialog::new(
                    "audio-files",
                    lang.tr("Choose a file", "Choisir un fichier", "Elegir un archivo"),
                )
                .description(title)
                .width(560.0)
                .child(kit.scroll_bar(viewport).grow(1.0).min_h(0.0))
                .child(
                    row()
                        .padding(12.0)
                        .child(spacer())
                        .child(close_button(lang.cancel(), kit)),
                )
            }
            Some(AudioDialog::Notice { heading, message }) => Dialog::new("audio-notice", *heading)
                .fit()
                .description(message)
                .child(
                    row()
                        .padding(12.0)
                        .child(spacer())
                        .child(close_button("OK", kit)),
                ),
            None => return,
        };
        dialog
            .open(true)
            .close_label(lang.close())
            .on_close(close_dialog)
            .build(kit, layers);
        layers.extend(select_layers);
        if let Some(AudioDialog::Settings {
            confirm_bpm: Some(operation),
            ..
        }) = self.dialog
        {
            bpm::confirmation(operation, app, kit, lang, layers);
        }
        if matches!(self.dialog, Some(AudioDialog::Settings { confirm_metadata: true, .. })) {
            metadata::confirmation(app, kit, lang, layers);
        }
        if matches!(self.dialog, Some(AudioDialog::Settings { .. })) {
            self.backup.confirm_restore(app, kit, layers);
        }
    }

    pub fn preview_player(&self, app: &App, cx: &Cx<App>, layers: &mut Vec<El>) -> Option<El> {
        let kit = &app.panel_kit(Role::Surface);
        let preview = self.preview_track?;
        let width = cx.layout_size(PLAYERS).map_or(640.0, |size| size[0]);
        let playing = self.preview.playing.as_ref()?;
        let available = (width - PREVIEW_MIN_BODY_WIDTH).max(0.);
        let artwork = if available >= PREVIEW_ARTWORK_SIZE {
            self.preview_video.as_ref().and_then(|v| v.thumbnail(playing))
                .or_else(|| {
                    let track = app.catalog.as_ref().ok()?.0.find_track(preview.id)?;
                    app.player_artwork(track.primary_orchestra_id, preview.as_cortina || track.is_cortina)
                })
                .or_else(|| app.player_artwork(0, true))
        } else {
            None
        };
        let artwork_width = if artwork.is_none() {
            0.
        } else if audio::is_video(&playing.path) {
            (PREVIEW_ARTWORK_SIZE * 16. / 9.).min((available - 72.).max(PREVIEW_ARTWORK_SIZE))
        } else {
            PREVIEW_ARTWORK_SIZE
        };
        let waveform_margin = if artwork.is_some() {
            8.0
        } else {
            PLAYER_INSET
        };
        let waveform_width = (width * 0.192)
            .min(PREVIEW_WAVEFORM_MAX_WIDTH)
            .min(width - artwork_width - waveform_margin - PREVIEW_MIN_BODY_WIDTH);
        let waveform = if waveform_width >= 64.0 {
            self.preview_waveform(kit, app.language())
                .map(|waveform| waveform.w(waveform_width).ml(waveform_margin))
        } else {
            None
        };
        let waveform_space = waveform
            .as_ref()
            .map_or(0.0, |_| waveform_width + waveform_margin);
        let body_width = width - artwork_width - waveform_space;
        let seek_width = (body_width - 2.0 * PLAYER_INSET).max(1.0);
        let player = self.preview_controls(app, PreviewSurface::Main(seek_width, layers))?;
        Some(
            player_background(col(), kit)
                .w_full()
                .child(app.divider(kit, Divider::horizontal()))
                .child(
                    row()
                        .key(PLAYERS)
                        .w_full()
                        .center_y()
                        .children(artwork.map(|art| {
                            crate::motion::fade(rune::el().key(format!("preview-art-{}", preview.id)), 0.21)
                                .size(artwork_width, PREVIEW_ARTWORK_SIZE)
                                .child(art.key("preview-player-artwork").w_full().h_full())
                        }))
                        .children(waveform)
                        .child(player),
                ),
        )
    }

    pub(crate) fn palette_preview(&self, kit: &Kit, lang: Language) -> Option<PalettePreview> {
        self.preview.playing.as_ref()?;
        let status = self.status.filter(|s| !s.failed)?;
        Some(PalettePreview {
            waveform: self.preview_waveform(kit, lang).map(|el| el.key("command-waveform").w_full()),
            time: format!("{} / {}", timestamp(status.elapsed), duration_label(status.duration)),
            paused: status.paused || status.ended,
            fallback: self.preview.using_preview_output_fallback,
        })
    }

    fn preview_waveform(&self, kit: &Kit, lang: Language) -> Option<El> {
        let playing = self.preview.playing.as_ref()?;
        let status = self.status.filter(|status| !status.failed)?;
        let duration = status.duration.filter(|duration| !duration.is_zero())?;
        let position = self.scrub_position.unwrap_or(status.elapsed);
        let progress = (position.as_secs_f64() / duration.as_secs_f64()) as f32;
        let analysis = self
            .preview_waveform
            .as_ref()
            .filter(|waveform| waveform.matches(&playing.path, playing.range.as_ref()));
        let waveform = if let Some(result) = analysis.and_then(|waveform| waveform.result.as_ref()) {
            waveform::view(
                kit,
                lang,
                Arc::clone(&result.envelope),
                progress,
                waveform::PLAYER_HEIGHT,
                0.0,
                waveform::peak_scale(&result.envelope),
            )
            .cursor(Cursor::Pointer)
            .on_background_press(move |app: &mut App, tx: &mut Tx| {
                if let Some(point) = tx.press_point().filter(|point| point.w > 0.0) {
                    let fraction = f64::from((point.x / point.w).clamp(0.0, 1.0));
                    let lang = app.language();
                    app.audio.seek_preview(status.source_position(duration.mul_f64(fraction)), lang);
                }
            })
        } else {
            waveform::pending(kit, lang, analysis.is_none_or(audio::Waveform::loading))
        };
        Some(waveform.key("preview-waveform"))
    }

    fn preview_transport(&self, app: &App, surface: &PreviewSurface<'_>) -> Option<El> {
        self.preview.playing.as_ref()?;
        let status = self.status?;
        let size = match surface {
            PreviewSurface::Main(..) => ControlSize::Large,
            _ => ControlSize::Regular,
        };
        let lang = app.language();
        let (transport_icon, command) = if status.ended || status.failed {
            (
                &REPLAY_ICON,
                lang.tr("Replay", "Relire", "Volver a reproducir"),
            )
        } else if status.paused {
            (&PLAY_ICON, lang.tr("Resume", "Reprendre", "Reanudar"))
        } else {
            (&PAUSE_ICON, lang.tr("Pause", "Pause", "Pausar"))
        };
        let transport = IconButton::new(transport_icon)
            .label(command)
            .shortcut(app.commands.label(ui::commands::Action::Preview))
            .help(command)
            .control_size(size)
            .variant(IconButtonVariant::Neutral)
            .on_press(|s: &mut App| {
                if let Ok((_, settings)) = &s.catalog {
                    s.audio.toggle_preview(settings);
                }
            })
            .build(&app.kit);
        if matches!(surface, PreviewSurface::Track) {
            return Some(transport.key("track-preview-transport"));
        }
        Some(
            row()
                .center_y()
                .gap(4.0)
                .children(self.preview_skip_button(app, size, true))
                .child(transport.key("transport"))
                .children(self.preview_skip_button(app, size, false)),
        )
    }

    fn preview_skip_button(&self, app: &App, size: ControlSize, previous: bool) -> Option<El> {
        let sequence = self.preview_sequence.as_ref()?;
        sequence.current?;
        let lang = app.language();
        let (icon, label, key, enabled) = if previous {
            (
                &PREVIOUS_ICON,
                lang.tr("Previous track", "Piste précédente", "Tema anterior"),
                "preview-previous",
                self.previous_preview_index().is_some(),
            )
        } else {
            (
                &NEXT_ICON,
                lang.tr("Next track", "Piste suivante", "Tema siguiente"),
                "preview-next",
                sequence.next < sequence.tracks.len(),
            )
        };
        Some(
            IconButton::new(icon)
                .label(label)
                .help(label)
                .control_size(size)
                .variant(IconButtonVariant::Neutral)
                .disabled(!enabled)
                .on_press(move |app: &mut App| {
                    let audio = &mut app.audio;
                    let Ok((catalog, settings)) = &app.catalog else {
                        return;
                    };
                    if audio.dialog.is_some() {
                        return;
                    }
                    if previous {
                        if let Some(index) = audio.previous_preview_index() {
                            audio.play_sequence_track(index, catalog, settings);
                        }
                    } else {
                        audio.advance_preview(catalog, settings);
                    }
                })
                .build(&app.kit)
                .key(key),
        )
    }

    pub(crate) fn suggestion_preview(&self) -> bool {
        matches!(self.preview_source, Some(PreviewSource::Suggestion(..)))
    }

    pub(crate) fn tanda_preview(&self, app: &App) -> Option<El> {
        self.preview_controls(app, PreviewSurface::Tanda)
    }

    pub(crate) fn track_preview(&self, app: &App) -> Option<El> {
        self.preview_controls(app, PreviewSurface::Track)
    }

    fn preview_controls(&self, app: &App, surface: PreviewSurface<'_>) -> Option<El> {
        let playing = self.preview.playing.as_ref()?;
        let status = self.status?;
        let in_dialog = !matches!(surface, PreviewSurface::Main(..));
        let kit = &if in_dialog { app.dialog_kit() } else { app.panel_kit(Role::Surface) };
        let lang = app.language();
        let label = lang.tr("Preview", "Écoute", "Escucha");
        let broadcast_label = lang.tr(
            "Add to Broadcast",
            "Ajouter à la diffusion",
            "Añadir a la difusión",
        );
        let duration = status.duration.filter(|d| !d.is_zero());
        let position = self.scrub_position.unwrap_or(status.elapsed);
        let elapsed = timestamp(position);
        let clock = if self.preview.is_normalizing() {
            lang.tr("Analyzing volume", "Analyse du volume", "Analizando volumen")
                .to_owned()
        } else {
            duration.map_or_else(
                || elapsed.clone(),
                |duration| format!("{elapsed} / {}", timestamp(duration)),
            )
        };
        let mut body = if in_dialog {
            col().w_full()
        } else {
            col().w(0.0).grow(1.0).min_w(0.0).px(PLAYER_INSET).py(4.0)
        }
        .gap(3.0);
        let header = row()
            .center_y()
            .gap(8.0)
            .child(
                icon(&HEADPHONES_ICON, 18.0)
                    .color(kit.c.text_muted)
                    .role("image")
                    .label(label)
                    .help(label),
            )
            .child(
                crate::motion::fade(text(&playing.title).key(format!("preview-title-{}", self.preview_track?.id)), 0.2)
                    .font(kit.ty.body_medium)
                    .color(kit.c.text_base)
                    .grow(1.0)
                    .min_w(0.0)
                    .shrink()
                    .truncate(),
            )
            .child(text(&clock).font(kit.ty.ui).color(kit.c.text_muted));
        let transport = self.preview_transport(app, &surface);
        let (player_key, seek_key, seek_width) = match &surface {
            PreviewSurface::Main(width, _) => ("player-0", "seek-0", Some(*width)),
            PreviewSurface::Tanda => ("tanda-preview-player", "tanda-preview-seek", None),
            PreviewSurface::Track => ("track-preview-player", "track-preview-seek", None),
        };
        body = body.child(if let PreviewSurface::Main(_, layers) = surface {
            let header = header
                .child(preview_volume_button(app, layers))
                .children(self.preview_track.and_then(|track| {
                    crate::track_audio_ui::track_button(
                        app, track.id, "preview-track-equalizer", ControlSize::Large,
                    )
                }))
                .children(transport)
                .children(crate::track_edit::lyrics::button(app, kit))
                .child(
                    crate::motion::add_button(
                        IconButton::new(&BROADCAST_TAB_ICON)
                            .control_size(ControlSize::Large)
                            .variant(IconButtonVariant::Submit)
                            .label(broadcast_label)
                            .help(broadcast_label),
                        kit,
                        |app: &mut App| {
                            if let Ok((_, settings)) = &app.catalog {
                                app.audio.queue_preview_for_broadcast(settings);
                            }
                        },
                    ).key("preview-add-to-broadcast"),
                )
                .child(
                    IconButton::new(kit.glyph.close)
                        .label(lang.close())
                        .control_size(ControlSize::Large)
                        .variant(IconButtonVariant::Ghost)
                        .on_press(|s: &mut App| {
                            s.music.close_preview_menu();
                            s.audio.clear_preview();
                        })
                        .build(kit)
                        .key("close-player"),
                );
            music_ui::preview_context(header.into())
        } else if matches!(surface, PreviewSurface::Tanda) {
            header.children(transport.map(|control| control.key("tanda-preview-transport")))
        } else {
            header.children(transport)
        });
        if status.failed {
            body = body.child(
                text(lang.tr(
                    "Audio output was interrupted.",
                    "La sortie audio a été interrompue.",
                    "La salida de audio se interrumpió.",
                ))
                .font(kit.ty.ui)
                .color(kit.c.danger.fg)
                .w_full()
                .truncate(),
            );
        } else if let Some(duration) = duration {
            let progress = (position.as_secs_f64() / duration.as_secs_f64()) as f32;
            let slider = Slider::new(seek_key, progress);
            let slider = match seek_width {
                Some(width) => slider.width(width),
                None => slider.fill(),
            };
            body = body.child(
                slider
                .control_size(ControlSize::Mini)
                .label(lang.tr(
                    "Playback position",
                    "Position de lecture",
                    "Posición de reproducción",
                ))
                .hide_label()
                .value_text(clock)
                .on_change(move |s: &mut App, fraction, done| {
                    let target = duration.mul_f64(fraction.into());
                    if done {
                        let lang = s.language();
                        s.audio.seek_preview(status.source_position(target), lang);
                    } else {
                        s.audio.scrub_position = Some(target);
                    }
                })
                .build(kit),
            );
        }
        if !status.failed && self.preview.using_preview_output_fallback {
            body = body.child(
                text(lang.tr(
                    "Preview output disconnected. Using the system output.",
                    "Sortie de préécoute déconnectée. La sortie système est utilisée.",
                    "Salida de escucha desconectada. Se está usando la salida del sistema.",
                ))
                .font(kit.ty.ui)
                .color(kit.c.text_muted)
                .wrap(),
            );
        }
        Some(body.key(player_key))
    }

    pub(crate) fn set_voice_level(&self, path: &Path, level: u8) {
        self.preview.set_voice_level(path, level);
        self.broadcast.playback.set_voice_level(path, level);
    }

    pub(crate) fn trial_player(&self) -> Option<(i64, &audio::Playing)> {
        if !self.karaoke_trial {
            return None;
        }
        let player = self.preview.playing.as_ref()?;
        (crate::karaoke::is_backing(&player.path) && !player.player.empty())
            .then_some((self.preview_track?.id, player))
    }

    pub(crate) fn karaoke_position(&self,id:i64)->Option<Duration>{
        let p=self.preview.playing.as_ref()?;
        (self.preview_track?.id==id && !p.player.empty()).then(||p.position())
    }

    pub(crate) fn karaoke_seek(&mut self,id:i64,path:PathBuf,s:&Settings,target:Duration){
        if self.karaoke_position(id).is_none() {
            self.karaoke_preview(id,path,s,None);
        }
        if self.karaoke_position(id).is_some(){
            self.karaoke_end=None;
            self.seek_preview(target,s.language());
            self.preview.set_paused(false);
        }
    }

    pub(crate) fn karaoke_preview(&mut self, id:i64, path:PathBuf, settings:&Settings, range:Option<(f64,f64)>) -> bool {
        let track=PreviewTrack{id,playlist_entry:None,as_cortina:false};
        let title=path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        self.preview_sequence=None;
        if self.start_preview(track,PreviewSource::Track(track),title,path,settings) {
            if let Some((start,end))=range {
                self.seek_preview(Duration::from_secs_f64(start), settings.language());
                self.karaoke_end=Some(Duration::from_secs_f64(end));
            }
            true
        } else {
            false
        }
    }

    fn seek_preview(&mut self, target: Duration, lang: Language) {
        self.scrub_position = None;
        if let Err(error) = self.preview.seek(target) {
            self.notice(
                lang.tr(
                    "Could not change the playback position",
                    "Impossible de changer la position de lecture",
                    "No se pudo cambiar la posición de reproducción",
                ),
                error.to_string(),
            );
        }
    }

    pub(crate) fn command(app: &mut App, action: ui::commands::Action) {
        use ui::commands::Action::*;
        let Ok((catalog, settings)) = &mut app.catalog else { return };
        let audio = &mut app.audio;
        let lang = settings.language();
        match action {
            Previous => if let Some(i) = audio.previous_preview_index() {
                audio.play_sequence_track(i, catalog, settings);
            },
            Next => if audio.preview_sequence.as_ref().is_some_and(|s| s.next < s.tracks.len()) {
                audio.advance_preview(catalog, settings);
            },
            Louder | Quieter => {
                let mode = PlaybackMode::Preview;
                let volume = settings.audio_volume(mode);
                let value = if action == Louder { (volume + 5).min(100) } else { volume.saturating_sub(5) };
                match settings.set_audio_volume(mode, value, true) {
                    Ok(()) => audio.preview.set_volume(f32::from(value) / 100.0),
                    Err(e) => audio.report_audio_setting_error(lang, e),
                }
            }
            _ => {
                let Some(status) = audio.status else { return };
                let duration = status.duration;
                let step = Duration::from_secs(10);
                let target = match action {
                    Back => status.elapsed.saturating_sub(step),
                    Forward => (status.elapsed + step).min(duration.unwrap_or(Duration::MAX)),
                    Start => Duration::ZERO,
                    Ending => if let Some(end) = duration { end.saturating_sub(step * 3) } else { return },
                    _ => return,
                };
                audio.seek_preview(status.source_position(target), lang);
            }
        }
    }

    fn preview_source_matches(&self, source: PreviewSource) -> bool {
        let Some(current) = self.preview_source else {
            return false;
        };
        let matches = match source {
            PreviewSource::Track(track) => {
                matches!(current, PreviewSource::Track(_) | PreviewSource::Playlist(_))
                    && self.preview_track == Some(track)
            }
            PreviewSource::TandaTrack(id, track) => {
                (current == source || id.is_some_and(|id| current == PreviewSource::Tanda(id)))
                    && self.preview_track == Some(track)
            }
            _ => current == source,
        };
        matches
            && !self.preview.output_failed()
            && self
                .preview
                .playing
                .as_ref()
                .is_some_and(|playing| !playing.player.empty())
    }

    pub(crate) fn preview_action(
        &self,
        source: PreviewSource,
        lang: Language,
        label: &'static str,
        help: &'static str,
    ) -> (&'static Icon, &'static str, &'static str) {
        if self.preview_source_matches(source) {
            if self.preview.is_paused() {
                let resume = lang.tr(
                    "Resume preview",
                    "Reprendre la préécoute",
                    "Reanudar la preescucha",
                );
                (&PLAY_ICON, resume, resume)
            } else {
                let pause = lang.tr(
                    "Pause preview",
                    "Mettre la préécoute en pause",
                    "Pausar la preescucha",
                );
                (&PAUSE_ICON, pause, pause)
            }
        } else {
            (&PLAY_ICON, label, help)
        }
    }

    fn toggle_preview_source(&mut self, source: PreviewSource) -> bool {
        if !self.preview_source_matches(source) {
            return false;
        }
        self.preview.set_paused(!self.preview.is_paused());
        true
    }

    pub(crate) fn toggle_preview(&mut self, settings: &Settings) -> bool {
        let (Some(track), Some(source)) = (self.preview_track, self.preview_source) else {
            return false;
        };
        if self.toggle_preview_source(source) {
            return true;
        }
        let Some(playing) = &self.preview.playing else {
            return false;
        };
        self.start_preview(
            track,
            source,
            playing.title.clone(),
            playing.path.clone(),
            settings,
        );
        true
    }

    fn set_preview_speed(&mut self, lang: Language, speed: u8) {
        match self.preview.prepare_speed(speed) {
            Ok(Some(change)) => self.preview.apply_speed(Some(change)),
            Ok(None) => {
                // An ended or interrupted preview uses this speed when restarted.
                if let Some(playing) = &mut self.preview.playing {
                    playing.speed = speed;
                }
            }
            Err(error) => self.notice(
                lang.tr(
                    "Could not change playback speed",
                    "Impossible de changer la vitesse de lecture",
                    "No se pudo cambiar la velocidad de reproducción",
                ),
                error.to_string(),
            ),
        }
    }

    fn preview_track_draft(&self, id: i64) -> PreviewTrackDraft {
        self.preview_track_draft
            .filter(|(track, _)| *track == id)
            .map_or_else(PreviewTrackDraft::default, |(_, draft)| draft)
    }

    pub(crate) fn set_preview_track_draft(
        &mut self,
        settings: &Settings,
        id: i64,
        gains: Option<[i8; 3]>,
        speed: Option<u8>,
    ) {
        let previous = self.preview_track_draft(id);
        self.preview_track_draft =
            (gains.is_some() || speed.is_some()).then_some((id, PreviewTrackDraft { gains, speed }));
        let Some(source) = self
            .preview_source
            .filter(|_| self.preview_track.is_some_and(|track| track.id == id))
        else {
            return;
        };
        let reverting_eq = gains.is_none() && previous.gains.is_some();
        let reverting_speed = speed.is_none() && previous.speed.is_some();
        let saved = if reverting_eq || reverting_speed {
            settings.track_playback(id).ok().map(|playback| playback.audio)
        } else {
            None
        };
        if gains != previous.gains {
            let gains = gains.or_else(|| {
                self.preview_equalizer_override(settings, source)
                    .ok()?
                    .or(saved.map(|audio| audio.gains))
            });
            if let Some(gains) = gains {
                self.preview.set_track_equalizer(gains);
            }
        }
        if speed != previous.speed {
            if let Some(speed) = speed.or(saved.map(|audio| audio.speed)) {
                self.set_preview_speed(settings.language(), speed);
            }
        }
    }

    pub(crate) fn apply_preview_track_audio(
        &mut self,
        settings: &Settings,
        id: i64,
        gains: Option<[i8; 3]>,
        gain_db: Option<i8>,
        speed: Option<u8>,
    ) {
        if self.preview_track.is_some_and(|track| track.id == id) {
            if let Some(gains) = gains.filter(|_| {
                self.preview_source.is_some_and(|source| {
                    matches!(self.preview_equalizer_override(settings, source), Ok(None))
                })
            }) {
                self.preview.set_track_equalizer(gains);
            }
            if let Some(gain_db) = gain_db {
                self.preview.set_track_gain(gain_db);
            }
            if let Some(speed) = speed {
                self.set_preview_speed(settings.language(), speed);
            }
        }
    }

    pub(crate) fn sync_tanda_preview_equalizer(
        &mut self,
        settings: &Settings,
        id: i64,
        equalizer: Option<[i8; 3]>,
    ) {
        if matches!(
            self.preview_source,
            Some(PreviewSource::Tanda(tanda) | PreviewSource::TandaTrack(Some(tanda), _)) if tanda == id
        ) {
            let gains = equalizer.or_else(|| {
                settings
                    .track_playback(self.preview_track?.id)
                    .ok()
                    .map(|playback| playback.audio.gains)
            });
            if let Some(gains) = gains {
                self.preview.set_track_equalizer(gains);
            }
        }
    }

    fn library_busy(&self) -> bool {
        self.folders.busy() || matches!(self.scan, Some(LibraryScan::Running { .. } | LibraryScan::Checking(_) | LibraryScan::Review(_) | LibraryScan::FolderChanged))
    }

    pub(crate) fn can_reset(&self, app: &App) -> bool {
        !self.library_busy()
            && !self.bpm_scan.running()
            && !self.metadata_scan.running()
            && !self.repair.busy()
            && !self.organize.open()
            && app.track_import.is_none()
    }

    pub(crate) fn database_restored(&mut self, settings: &Settings) {
        if self.folders.enabled { self.folders = folders::State::startup(); }
        self.clear_preview();
        self.preview_track_draft = None;
        self.preview_volume_open = false;
        self.candidate_preview_error = None;
        self.scan = None;
        self.bpm_scan = bpm::Scan::default();
        self.metadata_scan = metadata::Scan::default();
        self.repair = Repair::default();
        self.broadcast = Broadcast::default();
        self.broadcast.load(settings);
        if let Some(AudioDialog::Settings {
            error,
            custom_url_draft,
            references,
            ..
        }) = &mut self.dialog
        {
            *error = None;
            *custom_url_draft = None;
            *references = reference_ui::Panel::default();
            references.section = SettingsSection::Management;
        }
    }

    fn can_organize(&self, app: &App) -> bool {
        self.can_reset(app) && !self.backup.busy()
    }

    fn can_pick_folder(&self, app: &App) -> bool {
        // A pending import opens Settings to configure the first folder.
        if app.catalog.as_ref().is_ok_and(|(_, settings)| settings.music_directory().is_none()) {
            !self.library_busy() && !self.repair.busy() && !self.backup.busy()
        } else {
            self.can_organize(app)
        }
    }

    pub(crate) fn organization_open(&self) -> bool {
        self.organize.open()
    }

    pub(crate) fn poll_organization(&mut self, settings: &Settings, catalog: &mut Catalog) -> Option<bool> {
        let result = self.organize.poll(settings, catalog);
        if result == Some(true) {
            self.repair = Repair::default();
        }
        result
    }

    pub(crate) fn poll_metadata_scan(&mut self, settings: &Settings, catalog: &mut Catalog) -> Option<bool> {
        let refreshed = self.metadata_scan.poll(settings, catalog)?;
        if let Some((title, detail)) = self.metadata_scan.completion(settings.language()) {
            let kind = match self.metadata_scan {
                metadata::Scan::Finished(Err(_)) => crate::ui::NoticeKind::Error,
                _ => crate::ui::NoticeKind::Success,
            };
            self.operation_notices.push_notice(title.into(), Some(detail), kind);
        }
        Some(refreshed)
    }

    pub(crate) fn secondary_display_settings_open(&self) -> bool {
        matches!(&self.dialog, Some(AudioDialog::Settings { references, .. })
            if matches!(references.section, SettingsSection::SecondaryDisplay))
    }

    pub(crate) fn clear_broadcast_preview(&mut self) {
        if matches!(self.preview_source, Some(PreviewSource::Broadcast(_))) {
            self.clear_preview();
        }
    }

    pub(crate) fn clear_preview(&mut self) {
        self.preview_sequence = None;
        self.clear_preview_playback();
    }

    fn clear_preview_playback(&mut self) {
        self.karaoke_end=None;
        self.lyrics.close();
        self.preview = Playback::default();
        self.preview_video = None;
        self.preview_waveform = None;
        self.preview_track = None;
        self.preview_source = None;
        self.status = None;
        self.scrub_position = None;
        self.preview_volume_open = false;
    }
}

pub(crate) fn candidate_preview_button(app: &App, path: &Path, index: usize) -> El {
    let lang = app.language();
    let audio = &app.audio;
    let playing = !audio.preview.is_paused() && audio.candidate_position(path).is_some();
    let (icon, label) = if playing {
        (&PAUSE_ICON, lang.tr("Pause", "Pause", "Pausar"))
    } else {
        (&PLAY_ICON, lang.tr("Preview", "Préécouter", "Preescuchar"))
    };
    let path = path.to_owned();
    IconButton::new(icon)
        .label(label)
        .help(label)
        .control_size(ControlSize::Small)
        .variant(IconButtonVariant::Neutral)
        .on_press(move |app: &mut App| {
            if let Ok((_, settings)) = &app.catalog {
                app.audio.candidate_preview(&path, settings, None);
            }
        })
        .build(&app.kit)
        .key(format!("candidate-preview-{index}"))
}

pub(crate) fn candidate_preview_error(app: &App, path: &Path) -> Option<El> {
    let (failed_path, error) = app.audio.candidate_preview_error.as_ref()?;
    let kit = &app.dialog_kit();
    (failed_path == path).then(|| copy(error, kit).color(kit.c.danger.fg).wrap_anywhere())
}

fn broadcast_equalizer_label(lang: Language) -> &'static str {
    lang.tr(
        "Broadcast output equalizer",
        "Égaliseur de la sortie diffusion",
        "Ecualizador de la salida de difusión",
    )
}

pub(crate) fn broadcast_equalizer_button(app: &App, layers: &mut Vec<El>) -> El {
    const KEY: &str = "broadcast-eq";
    let label = broadcast_equalizer_label(app.language());
    let open = app.open_select == Some(KEY);
    let trigger = IconButton::new(&EQUALIZER_ICON)
        .label(label)
        .help(label)
        .variant(IconButtonVariant::Ghost)
        .disabled(app.catalog.is_err())
        .on_press(|app: &mut App| {
            app.open_select = (app.open_select != Some(KEY)).then_some(KEY);
        })
        .build(&app.panel_kit(Role::Surface))
        .key("broadcast-eq-button")
        .has_popup(HasPopup::Dialog);
    let kit = app.dialog_kit();
    let mut popover = Popover::new(KEY)
        .surface_fill(kit.c.layer_01)
        .title(label)
        .trigger(trigger)
        .placement(Placement::BottomEnd)
        .open(open)
        .on_close(|app: &mut App| app.open_select = None);
    if let (true, Ok((_, settings))) = (open, &app.catalog) {
        popover = popover.child(broadcast_equalizer(app, settings));
    }
    popover.build(&kit, layers)
}

fn broadcast_equalizer(app: &App, settings: &Settings) -> El {
    let kit = &app.dialog_kit();
    let lang = app.language();
    let gains = settings.broadcast_eq();
    col()
        .gap(4.0)
        .child(equalizer_sliders(
            app,
            ["broadcast-bass", "broadcast-mid", "broadcast-treble"],
            gains,
            118.0,
            |app, band, gain, done| {
                if let Ok((_, settings)) = &app.catalog {
                    let mut gains = settings.broadcast_eq();
                    gains[band] = gain;
                    update_broadcast_equalizer(app, gains, done);
                }
            },
        ))
        .child(
            action(lang.tr("Reset", "Réinitialiser", "Restablecer"))
                .variant(ButtonVariant::Outline)
                .control_size(ControlSize::Small)
                .disabled(gains == [0; 3])
                .on_press(|app: &mut App| update_broadcast_equalizer(app, [0; 3], true))
                .build(kit)
                .key("broadcast-eq-reset"),
        )
}

fn update_broadcast_equalizer(app: &mut App, gains: [i8; 3], done: bool) {
    if let Ok((_, settings)) = &mut app.catalog {
        let result = settings.set_broadcast_eq(gains, done);
        app.audio.broadcast.playback.set_output_equalizer(gains);
        if let Err(error) = result {
            app.audio.report_audio_setting_error(settings.language(), error);
        }
    }
}

pub(crate) fn player_background(panel: El, kit: &Kit) -> El {
    let surface = kit.c.layer_01;
    // Rune mixes in linear light, so a small highlight goes a long way on dark panels.
    let (light, shade) = if surface.luminance() < 0.18 {
        (0.016, 0.24)
    } else {
        (0.16, 0.09)
    };
    panel.gradient(surface.mix(Color::WHITE, light), surface.mix(Color::BLACK, shade))
}

pub(crate) fn broadcast_slider_kit(mut kit: Kit) -> Kit {
    let c = &mut kit.c;
    let surface = c.layer_01;
    c.layer_03 = contrasting_tint(surface.mix(c.text_base, 0.30), surface, 3.0);
    c.bg_accent = c.text_accent;
    c.knob = c.text_base;
    c.border_base = surface;
    kit
}

pub(crate) fn volume_control(app: &App, mode: PlaybackMode) -> El {
    let lang = app.language();
    let kit = app.panel_kit(Role::Surface);
    let (key, size, kit) = match mode {
        PlaybackMode::Preview => ("preview-volume", ControlSize::Mini, kit),
        PlaybackMode::Broadcast => (
            "broadcast-volume",
            ControlSize::Small,
            broadcast_slider_kit(kit),
        ),
    };
    let percent = app.catalog.as_ref().map_or_else(
        |_| mode.default_volume(),
        |(_, settings)| settings.audio_volume(mode),
    );
    let value = format!("{percent} %");
    row()
        .center_y()
        .gap(8.0)
        .children((mode == PlaybackMode::Broadcast).then(|| {
            icon(&VOLUME_ICON, 16.0)
                .color(kit.c.text_muted)
                .a11y_hidden()
        }))
        .child(
            crate::motion::slider(Slider::new(key, f32::from(percent))
                .range(0.0..=100.0)
                .step(1.0)
                .width(118.0)
                .control_size(size)
                .label(volume_label(mode, lang))
                .hide_label()
                .value_text(&value)
                .disabled(app.catalog.is_err())
                .on_change(move |app: &mut App, percent, done| {
                    let Ok((_, settings)) = &mut app.catalog else {
                        return;
                    };
                    let percent = percent as u8;
                    let result = settings.set_audio_volume(mode, percent, done);
                    match mode {
                        PlaybackMode::Preview => {
                            app.audio.preview.set_volume(f32::from(percent) / 100.0);
                        }
                        PlaybackMode::Broadcast => {
                            app.audio.broadcast.set_volume(percent, Instant::now());
                        }
                    }
                    if let Err(error) = result {
                        app.audio.report_audio_setting_error(lang, error);
                    }
                })
                .build(&kit), &kit),
        )
        .child(
            text(value)
                .font(kit.ty.ui)
                .color(kit.c.text_base)
                .group_color(kit.c.text_accent)
                .w(40.0)
                .a11y_hidden(),
        )
        .hover_group()
}

fn set_reset_confirmation(app: &mut App, open: bool) {
    if let Some(AudioDialog::Settings {
        confirm_reset,
        error,
        ..
    }) = &mut app.audio.dialog
    {
        *confirm_reset = open;
        *error = None;
        app.open_select = None;
    }
}

fn reset_confirmation(app: &App, error: Option<&str>, layers: &mut Vec<El>) {
    let lang = app.language();
    let kit = &app.dialog_kit();
    let mut body = col()
        .padding(16.0)
        .gap(12.0)
        .child(copy(
            lang.tr(
                "This will permanently delete your imported tracks, playlists, playlist folders, tandas, custom musical types and tags, and any orchestras and singers you added. It will also clear your liked tracks list and the broadcast queue.",
                "Cette action supprimera définitivement vos morceaux importés, vos playlists, vos dossiers de playlists, vos tandas, vos types musicaux et tags personnalisés, ainsi que les orchestres et les chanteurs que vous avez ajoutés. Elle videra aussi la liste des morceaux likés et la file de diffusion.",
                "Se eliminarán definitivamente tus temas importados, listas de reproducción, carpetas de listas, tandas, tipos musicales y etiquetas personalizados, y las orquestas y cantantes que hayas añadido. También se vaciarán la lista de temas que te gustan y la cola de difusión.",
            ),
            kit,
        ))
        .child(copy(
            lang.tr(
                "Your audio files will stay on disk. This action cannot be undone.",
                "Vos fichiers audio resteront sur votre disque. Cette action est irréversible.",
                "Tus archivos de audio se conservarán en el disco. Esta acción no se puede deshacer.",
            ),
            kit,
        ));
    if let Some(error) = error {
        body = body.child(copy(error, kit).color(kit.c.danger.fg));
    }
    let cancel = |app: &mut App| set_reset_confirmation(app, false);
    let buttons = row()
        .gap(8.0)
        .justify_end()
        .child(
            action(lang.cancel())
                .variant(ButtonVariant::Outline)
                .on_press(cancel)
                .build(kit)
                .key("cancel-reset"),
        )
        .child(
            action(lang.tr(
                "Reset permanently",
                "Réinitialiser définitivement",
                "Restablecer definitivamente",
            ))
            .variant(ButtonVariant::Danger)
            .disabled(!app.audio.can_reset(app))
            .on_press(reset_application)
            .build(kit)
            .no_press_on_return()
            .key("confirm-reset"),
        );
    Dialog::new(
        "reset-application-confirm",
        lang.tr(
            "Reset application?",
            "Réinitialiser l’application ?",
            "¿Restablecer la aplicación?",
        ),
    )
    .width(540.0)
    .fit()
    .open(true)
    .close_label(lang.close())
    .on_close(cancel)
    .child(body.child(buttons))
    .build(kit, layers);
}

fn reset_application(app: &mut App) {
    if !app.audio.can_reset(app) {
        return;
    }
    let (
        Some(AudioDialog::Settings {
            confirm_reset: true,
            error,
            ..
        }),
        Ok((_, settings)),
    ) = (&mut app.audio.dialog, &mut app.catalog)
    else {
        return;
    };
    let lang = settings.language();
    match settings.reset_personal_data() {
        Ok(updated) => {
            app.audio.scan = None;
            app.audio.bpm_scan = bpm::Scan::default();
            app.audio.metadata_scan = metadata::Scan::default();
            app.audio.repair = Repair::default();
            app.audio.clear_preview();
            app.audio.broadcast.reset_queue();
            app.music.reset_library();
            app.reference_data_changed(updated);
            app.audio.notice(
                lang.tr(
                    "Reset complete",
                    "Réinitialisation terminée",
                    "Restablecimiento completado",
                ),
                lang.tr(
                    "Your personal data has been cleared from the application.",
                    "Vos données personnelles ont été supprimées de l’application.",
                    "Se han eliminado tus datos personales de la aplicación.",
                )
                .into(),
            );
        }
        Err(failure) => {
            let message = lang.tr(
                "Could not reset the application",
                "Impossible de réinitialiser l’application",
                "No se pudo restablecer la aplicación",
            );
            *error = Some(format!("{message}: {failure}"));
        }
    }
}

fn listening_service_settings(
    app: &App,
    settings: &Settings,
    custom_url_draft: Option<&TextEdit>,
    kit: &Kit,
) -> El {
    let lang = settings.language();
    col()
        .gap(4.0)
        .child(
            text(lang.tr(
                "Online listening links",
                "Liens d’écoute en ligne",
                "Enlaces de escucha en línea",
            ))
            .font(kit.ty.body_medium)
            .color(kit.c.text_base),
        )
        .children(ListeningService::ALL.map(|service| {
            Switch::new(settings.listening_service_enabled(service))
                .label(service.name(lang))
                .standard()
                .on_toggle_tx(move |app: &mut App, tx| {
                    let (Ok((_, settings)), Some(AudioDialog::Settings { error, .. })) =
                        (&mut app.catalog, &mut app.audio.dialog)
                    else {
                        return;
                    };
                    let enabled = !settings.listening_service_enabled(service);
                    *error =
                        settings
                            .set_listening_service(service, enabled)
                            .err()
                            .map(|failure| {
                                let message = lang.tr(
                                    "Could not save listening preferences",
                                    "Impossible d’enregistrer les préférences d’écoute",
                                    "No se pudieron guardar las preferencias de escucha",
                                );
                                format!("{message}: {failure}")
                            });
                    if error.is_none() {
                        app.listening_services_changed();
                        if service == ListeningService::Custom && enabled {
                            tx.scroll_into_view("custom-listening-url-editor");
                        }
                    }
                })
                .build(kit)
                .w_full()
                .max_w(260.0)
                .justify_between()
                .key(format!("listening-service-{}", service.id()))
        }))
        .children(
            settings
                .listening_service_enabled(ListeningService::Custom)
                .then(|| custom_listening_url_editor(app, settings, custom_url_draft, kit)),
        )
        .into()
}

fn custom_listening_url_editor(app: &App, settings: &Settings, draft: Option<&TextEdit>, kit: &Kit) -> El {
    let lang = settings.language();
    let saved = TextEdit::new(settings.custom_listening_url().map_or("", url::Url::as_str));
    col()
        .key("custom-listening-url-editor")
        .gap(4.0)
        .child(
            row()
                .gap(8.0)
                .center_y()
                .child(
                    TextInput::new(draft.unwrap_or(&saved))
                        .label(ListeningService::Custom.name(lang))
                        .placeholder("https://example.com/search?q=")
                        .on_edit(|app: &mut App| {
                            let (
                                Ok((_, settings)),
                                Some(AudioDialog::Settings {
                                    custom_url_draft, ..
                                }),
                            ) = (&app.catalog, &mut app.audio.dialog)
                            else {
                                unreachable!("custom URL field is only shown in Settings");
                            };
                            custom_url_draft.get_or_insert_with(|| {
                                TextEdit::new(
                                    settings.custom_listening_url().map_or("", url::Url::as_str),
                                )
                            })
                        })
                        .on_submit(save_custom_listening_url)
                        .build(&app.field_kit(kit, Role::Form))
                        .grow(1.0)
                        .min_w(0.0)
                        .key("custom-listening-url"),
                )
                .child(
                    action(lang.tr("Save", "Enregistrer", "Guardar"))
                        .variant(ButtonVariant::Outline)
                        .disabled(draft.is_none_or(|draft| draft.text.trim() == saved.text))
                        .on_press_tx(save_custom_listening_url)
                        .build(kit)
                        .key("save-custom-listening-url"),
                ),
        )
        .child(copy(
            lang.tr(
                "The orchestra and track title are appended to this URL.",
                "Le nom de l’orchestre et le titre du morceau sont ajoutés à la fin de cette URL.",
                "El nombre de la orquesta y el título del tema se añaden al final de esta URL.",
            ),
            kit,
        ))
        .into()
}

fn save_custom_listening_url(app: &mut App, _: &mut Tx) {
    let (
        Ok((_, settings)),
        Some(AudioDialog::Settings {
            custom_url_draft,
            error,
            ..
        }),
    ) = (&mut app.catalog, &mut app.audio.dialog)
    else {
        return;
    };
    let Some(draft) = custom_url_draft.as_ref() else {
        return;
    };
    let lang = settings.language();
    let url = crate::catalog::parse_custom_listening_url(&draft.text);
    if url.is_none() && !draft.text.trim().is_empty() {
        *error = Some(
            lang.tr(
                "Enter a valid URL starting with https:// or http://.",
                "Saisissez une URL valide commençant par https:// ou http://.",
                "Introduce una URL válida que empiece por https:// o http://.",
            )
            .into(),
        );
        return;
    }
    match settings.set_custom_listening_url(url) {
        Ok(()) => {
            *error = None;
            *custom_url_draft = None;
            app.listening_services_changed();
        }
        Err(failure) => {
            let message = lang.tr(
                "Could not save the custom URL",
                "Impossible d’enregistrer l’URL personnalisée",
                "No se pudo guardar la URL personalizada",
            );
            *error = Some(format!("{message}: {failure}"));
        }
    }
}

fn settings_window(
    app: &App,
    kit: &Kit,
    references: &reference_ui::Panel,
    body: El,
    error: Option<&str>,
    window_size: Option<[f32; 2]>,
) -> Dialog {
    let [window_width, window_height] = window_size.unwrap_or([640.0, 480.0]);
    let width = (window_width - 32.0).min(840.0);
    let viewport_height = (window_height - 160.0).clamp(320.0, 550.0);
    let lang = app.language();
    let viewport = col()
        .key(references.scroll_key())
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec::default())
        .child(body);
    let mut dialog = Dialog::new("audio-settings", lang.settings())
        .width(width)
        .fit()
        .child(ui::section_layout(
            app, kit, viewport_height, ui::SECTION_WIDTH, "settings-navigation-scroll",
            references.navigation(lang, kit),
            kit.scroll_bar(viewport).grow(1.0).min_h(0.0).shrink(),
        ));
    if let Some(error) = error {
        dialog = dialog.child(
            col()
                .padding(12.0)
                .child(copy(error, kit).color(kit.c.danger.fg)),
        );
    }
    let mut footer = row().px(16.0).py(10.0).gap(8.0);
    match references.section {
        SettingsSection::Shortcuts if !app.commands.message.is_empty() => {
            footer = footer.child(copy(&app.commands.message, kit).color(kit.c.danger.fg));
        }
        SettingsSection::Management => {
            footer = footer.child(export_log_button(lang, kit));
        }
        SettingsSection::Appearance(_) => {
            footer = footer.child(appearance_ui::reset_button(app, kit));
        }
        _ => {}
    }
    dialog
        .child(app.divider(kit, Divider::horizontal()))
        .child(footer.child(spacer()).child(close_button(lang.close(), kit)))
}

pub(crate) fn close_dialog(app: &mut App) {
    app.commands.cancel_capture();
    if matches!(app.audio.scan, Some(LibraryScan::Review(_) | LibraryScan::Checking(_))) {
        app.audio.scan = None;
    }
    app.audio.stop_candidate_preview();
    app.audio.backup.cancel_restore();
    app.audio.local_models.clear_confirmation();
    app.audio.dialog = None;
    app.open_select = None;
    crate::track_import::settings_closed(app);
}

fn close_button(label: &str, kit: &Kit) -> El {
    action(label)
        .variant(ButtonVariant::Outline)
        .on_press(close_dialog)
        .build(kit)
}

pub(crate) fn export_log_button(lang: Language, kit: &Kit) -> El {
    action(lang.tr(
        "Export log",
        "Exporter le journal",
        "Exportar el registro",
    ))
    .variant(ButtonVariant::Outline)
    .on_press_tx(export_log)
    .build(kit)
}

fn export_log(app: &mut App, tx: &mut Tx) {
    let lang = app.language();
    tx.save_file(
        FileDialogOptions {
            title: lang
                .tr("Export log", "Exporter le journal", "Exportar el registro")
                .into(),
            file_name: Some(diagnostics::FILE_NAME.into()),
            ..Default::default()
        }
        .filter("LOG", &["log"]),
        move |app: &mut App, result, _| {
            let detail = match result {
                Ok(Some(path)) => match diagnostics::export(&path) {
                    Ok(()) => return,
                    Err(error) if error.kind() == std::io::ErrorKind::InvalidInput => lang.tr(
                        "Choose a destination other than the live journal files.",
                        "Choisissez un autre emplacement que les fichiers du journal actif.",
                        "Elige un destino distinto de los archivos del registro activo.",
                    ).into(),
                    Err(error) => error.to_string(),
                },
                Ok(None) => return,
                Err(error) => error.to_string(),
            };
            app.error = Some((
                lang.tr(
                    "Could not export the log",
                    "Impossible d’exporter le journal",
                    "No se pudo exportar el registro",
                ),
                detail,
            ));
        },
    );
}

fn language_picker(app: &App, kit: &Kit, lang: Language, layers: &mut Vec<El>) -> El {
    let label = lang.tr("Language", "Langue", "Idioma");
    let field = ui::select(
        app,
        "language",
        label,
        Language::ALL.map(|language| language.name().into()).into(),
        Language::ALL.iter().position(|language| *language == lang),
        label,
        |s, index| {
            let (Ok((_, settings)), Some(AudioDialog::Settings { error, .. })) =
                (&mut s.catalog, &mut s.audio.dialog)
            else {
                return;
            };
            match settings.set_language(Language::ALL[index]) {
                Ok(()) => {
                    *error = None;
                    s.language_changed();
                }
                Err(detail) => {
                    let message = settings.language().tr(
                        "Could not save the language",
                        "Impossible d’enregistrer la langue",
                        "No se pudo guardar el idioma",
                    );
                    *error = Some(format!("{message}: {detail}"));
                }
            }
        },
    )
    .appearance(SelectAppearance::Field)
    .fill()
    .build(kit, layers);
    col()
        .w_full()
        .gap(4.0)
        .child(text(label).font(kit.ty.body_medium).color(kit.c.text_base))
        .child(field)
}

fn library_scan_progress(folder: usize, progress: Option<(usize, usize)>, lang: Language, kit: &Kit) -> El {
    let name = ["Tangos", "Cortinas"][folder];
    let (label, value) = match progress {
        None => (lang.tr(
            "Counting audio files",
            "Comptage des fichiers audio",
            "Contando archivos de audio",
        ).to_owned(), None),
        Some((done, total)) if done < total => {
            let percent = done * 100 / total;
            let label = match lang {
                Language::French => format!("Fichiers analysés : {done} sur {total} · {percent} %"),
                Language::English => format!("Files scanned: {done} of {total} · {percent}%"),
                Language::Spanish => format!("Archivos analizados: {done} de {total} · {percent} %"),
            };
            (label, Some(done as f32 / total as f32))
        }
        Some(_) => (lang.tr(
            "Scan complete (100%). Saving the library",
            "Analyse terminée (100 %). Enregistrement de la bibliothèque",
            "Análisis completado (100 %). Guardando la biblioteca",
        ).to_owned(), Some(1.0)),
    };
    col().key("library-scan-status").w_full().gap(6.0)
        .child(row().center_y().gap(8.0)
            .child(crate::loading::dancers(kit))
            .child(copy(format!("{name} · {label}"), kit).wrap()))
        .child(rune_kit::Progress::new(value).build(kit))
        .child(copy(lang.tr(
            "Your tracks will appear in the library once the scan is complete.",
            "Vos morceaux apparaîtront dans la bibliothèque une fois l’analyse terminée.",
            "Tus canciones aparecerán en la biblioteca cuando termine el análisis.",
        ), kit).wrap())
}

fn scan_library(app: &mut App, tx: &mut Tx) {
    scan_selected(app,tx,[true,true]);
}

fn scan_selected(app: &mut App, tx: &mut Tx, selected:[bool;2]) {
    if app.audio.library_busy()
        || app.audio.repair.busy()
        || app.audio.bpm_scan.running()
        || app.audio.metadata_scan.running()
    {
        return;
    }
    let Ok((_, settings)) = &app.catalog else {
        return;
    };
    let Some(directory) = settings.music_directory().map(PathBuf::from) else {
        return;
    };
    let database = settings.database_path().to_owned();
    let roots = [Some(directory),settings.cortina_directory.clone()];
    let Some(folder) = (0..roots.len()).find(|&i| selected[i] && roots[i].is_some()) else {
        return;
    };
    let lang = settings.language();
    let wake = app.audio.waker.clone();
    let (sender, receiver) = mpsc::channel();
    diagnostics::info("library", "Scan started");
    let worker = thread::Builder::new()
        .name("library-scan".into())
        .spawn(move || {
            let mut last_update = Instant::now();
            let mut progress = |done, total| {
                if done == 0 || done == total || last_update.elapsed() >= Duration::from_millis(100) {
                    last_update = Instant::now();
                    let _ = sender.send(ScanUpdate::Progress(done, total));
                    if let Some(wake) = &wake {
                        wake();
                    }
                }
            };
            let mut report = ScanReport::default();
            let mut errors = Vec::new();
            for (index, (root, enabled)) in roots.into_iter().zip(selected).enumerate() {
                let Some(root) = root.filter(|_| enabled) else { continue };
                let _ = sender.send(ScanUpdate::Counting(index));
                if let Some(wake) = &wake {
                    wake();
                }
                match library::scan_with_progress(&database, &root, lang, &mut progress) {
                    Ok(r) => {
                        report.added += r.added;
                        report.added_video |= r.added_video;
                        report.existing += r.existing;
                        report.duplicates += r.duplicates;
                        report.versions += r.versions;
                        report.review += r.review;
                        report.skipped += r.skipped;
                        report.marked_local += r.marked_local;
                        report.missing += r.missing;
                    }
                    Err(e) => errors.push(format!("{}: {e}",root.display())),
                }
            }
            let result = if errors.is_empty() { Ok(report) } else { Err(errors.join("\n")) };
            let _ = sender.send(ScanUpdate::Finished(result));
            if let Some(wake) = wake {
                wake();
            }
        });
    if matches!(app.audio.bpm_scan, bpm::Scan::Offered) {
        app.audio.bpm_scan = bpm::Scan::Idle;
    }
    app.audio.scan = Some(match worker {
        Ok(_) => LibraryScan::Running { receiver, folder, progress: None },
        Err(error) => {
            diagnostics::failure("library", "Could not start scan worker", &error);
            LibraryScan::Finished(Err(error.to_string()))
        }
    });
    tx.scroll_into_view("library-scan-status");
}

#[test]
fn library_scan_displays_progress_in_management() {
    let temp = tempfile::tempdir().unwrap();
    let database = temp.path().join("catalog.sqlite");
    std::fs::write(&database, crate::catalog::SHIPPED_DATABASE).unwrap();
    let mut rt = rune::App::new(ui::spec())
        .init(move || App::new(crate::catalog::open(&database)))
        .headless_runtime((640.0, 480.0), rune::Env::default());
    rt.frame(0.0);
    for key in ["settings", "t-management"] {
        let (x, y) = rt.find(key).unwrap();
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.3);
    }
    let (sender, receiver) = mpsc::channel();
    rt.update(move |app, tx| {
        app.audio.scan = Some(LibraryScan::Running { receiver, folder: 0, progress: None });
        tx.scroll_into_view("library-scan-status");
    });
    for (update, label) in [
        (ScanUpdate::Counting(0), "Tangos · Counting audio files"),
        (ScanUpdate::Progress(1, 4), "Tangos · Files scanned: 1 of 4 · 25%"),
        (ScanUpdate::Progress(4, 4), "Tangos · Scan complete (100%). Saving the library"),
        (ScanUpdate::Counting(1), "Cortinas · Counting audio files"),
        (ScanUpdate::Progress(1, 2), "Cortinas · Files scanned: 1 of 2 · 50%"),
    ] {
        sender.send(update).unwrap();
        rt.frame(0.3);
        assert!(rt.elements().iter().any(|item| {
            !item.exiting && item.visible[3] > 0.0 && item.text.as_deref() == Some(label)
        }), "{label}");
    }
}

fn confirm_folder(app: &mut App) {
    let Ok((_, settings)) = &mut app.catalog else { return };
    let Some(LibraryScan::Review(plan)) = app.audio.scan.take() else { return };
    app.audio.scan = Some(match settings.relocate_music(plan) {
        Ok(()) => {
            app.discovery_files_changed();
            app.audio.repair = Repair::default();
            LibraryScan::FolderChanged
        }
        Err(error) => LibraryScan::FolderError(error.to_string()),
    });
}

fn pick_folder(app: &mut App, tx: &mut Tx) {
    let Ok((_, settings)) = &app.catalog else {
        return;
    };
    tx.open_folder(
        FileDialogOptions {
            title: settings
                .language()
                .tr(
                    "Choose the music library",
                    "Choisir la bibliothèque musicale",
                    "Elegir la biblioteca musical",
                )
                .into(),
            directory: settings.music_directory().filter(|path| path.is_dir()).map(PathBuf::from),
            ..Default::default()
        },
        |s: &mut App, result, _| {
            if !s.audio.can_pick_folder(s) {
                return;
            }
            let Ok((_, settings)) = &mut s.catalog else {
                return;
            };
            let lang = settings.language();
            let failure = match result {
                Ok(None) => return,
                Ok(Some(path)) if settings.music_directory().is_some() => {
                    let old = settings.music_directory().unwrap().to_owned();
                    let database = settings.database_path().to_owned();
                    let wake = s.audio.waker.clone();
                    let (sender, receiver) = mpsc::channel();
                    s.audio.scan = Some(match thread::Builder::new().name("library-folder".into()).spawn(move || {
                        let result = FolderPlan::prepare(&database, &old, &path)
                            .map_err(|error| format!("{}: {error}", path.display()));
                        let _ = sender.send(result);
                        if let Some(wake) = wake { wake(); }
                    }) {
                        Ok(_) => LibraryScan::Checking(receiver),
                        Err(error) => LibraryScan::FolderError(error.to_string()),
                    });
                    None
                }
                Ok(Some(path)) => match path.canonicalize().map_err(Into::into).and_then(|path| settings.set_music_directory(path)) {
                    Ok(()) => {
                        s.discovery_files_changed();
                        s.audio.repair = Repair::default();
                        s.audio.scan = None;
                        None
                    }
                    Err(err) => {
                        let message = lang.tr(
                            "Could not save the folder",
                            "Impossible d’enregistrer le dossier",
                            "No se pudo guardar la carpeta",
                        );
                        Some(format!("{message}: {err}"))
                    }
                },
                Err(err) => {
                    let message = lang.tr(
                        "Could not choose a folder",
                        "Impossible de choisir un dossier",
                        "No se pudo elegir una carpeta",
                    );
                    Some(format!("{message}: {err}"))
                }
            };
            if let Some(AudioDialog::Settings { error, .. }) = &mut s.audio.dialog {
                *error = failure;
            } else if let Some(message) = failure {
                s.error = Some((lang.settings(), message));
            }
        },
    );
}

fn output_picker(
    app: &App,
    kit: &Kit,
    settings: &Settings,
    mode: PlaybackMode,
    devices: &[OutputDevice],
    layers: &mut Vec<El>,
) -> El {
    let lang = settings.language();
    let labels = std::iter::once(
        lang.tr(
            "System default output",
            "Sortie système par défaut",
            "Salida predeterminada del sistema",
        )
        .into(),
    )
    .chain(devices.iter().map(|device| device.name.clone()))
    .collect();
    let selected = match settings.audio_output(mode) {
        None => Some(0),
        Some(id) => devices
            .iter()
            .position(|device| device.id == id)
            .map(|index| index + 1),
    };
    let label = match mode {
        PlaybackMode::Preview => lang.tr(
            "Preview audio output",
            "Sortie audio pour l’écoute des morceaux",
            "Salida de audio para la escucha",
        ),
        PlaybackMode::Broadcast => lang.tr(
            "Broadcast audio output",
            "Sortie audio pour la diffusion au bal",
            "Salida de audio para la difusión en el baile",
        ),
    };
    let field = ui::select(
        app,
        mode.output_key(),
        label,
        labels,
        selected,
        lang.tr(
            "Saved output (unavailable)",
            "Sortie enregistrée (indisponible)",
            "Salida guardada (no disponible)",
        ),
        move |s, index| {
            let (Ok((_, settings)), Some(AudioDialog::Settings { error, outputs, .. })) =
                (&mut s.catalog, &mut s.audio.dialog)
            else {
                return;
            };
            let output = match index.checked_sub(1) {
                None => None,
                Some(index) => {
                    let Some(device) = outputs.as_ref().ok().and_then(|devices| devices.get(index))
                    else {
                        return;
                    };
                    Some(device.id.clone())
                }
            };
            *error = settings.set_audio_output(mode, output).err().map(|err| {
                let message = lang.tr(
                    "Could not save the output",
                    "Impossible d’enregistrer la sortie",
                    "No se pudo guardar la salida",
                );
                format!("{message}: {err}")
            });
        },
    )
    .appearance(SelectAppearance::Field)
    .fill()
    .menu_width(320.0)
    .build(kit, layers);
    col()
        .w_full()
        .gap(4.0)
        .child(text(label).font(kit.ty.body_medium).color(kit.c.text_base))
        .child(field)
}

pub(crate) fn timestamp(time: Duration) -> String {
    let seconds = time.as_secs();
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

pub(crate) fn duration_label(time: Option<Duration>) -> String {
    let Some(time) = time else { return "—".into() };
    let seconds = time.as_secs();
    if seconds < 3600 {
        timestamp(time)
    } else {
        format!("{}:{:02}:{:02}", seconds / 3600, seconds / 60 % 60, seconds % 60)
    }
}

pub(crate) fn queue_duration_label(time: Option<Duration>, estimated: bool) -> String {
    if estimated && time.is_some() {
        format!("≈{}", duration_label(time))
    } else {
        duration_label(time)
    }
}

pub(crate) fn sum_durations(durations: impl Iterator<Item = Option<Duration>>) -> Option<Duration> {
    // Visit every track so pending durations can all be requested in one pass.
    durations.fold(Some(Duration::ZERO), |total, duration| {
        total.zip(duration).map(|(total, duration)| total + duration)
    })
}
