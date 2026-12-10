use super::*;
use crate::{
    audio::Playback,
    audio_ui::waveform,
    catalog::{PlaybackMode, TrackPlayback},
};
use rune_kit::{SegmentedControl, Slider};

#[derive(Default)]
pub(super) struct Comparison {
    playback: Playback,
    cursor: Duration,
}
impl Comparison {
    pub(super) fn stop(&mut self) {
        *self = Self::default();
    }
    fn position(&self) -> Duration {
        self.playback
            .playing
            .as_ref()
            .map_or(self.cursor, |p| p.position())
    }
    fn active(&self) -> bool {
        self.playback
            .playing
            .as_ref()
            .is_some_and(|p| !p.player.is_paused() && !p.player.empty())
    }
    pub(super) fn tick(&mut self, tx: &mut Tx) -> bool {
        if self
            .playback
            .playing
            .as_ref()
            .is_some_and(|p| p.player.empty())
        {
            self.stop();
            return true;
        }
        if self.active() {
            tx.wake_after(Duration::from_millis(150));
            return true;
        }
        false
    }
}

#[derive(Default)]
pub(super) struct SavedPreview {
    selected: usize,
    durations: Option<[Option<Duration>; 2]>,
}

fn saved_paths(form: &TrackForm) -> Option<[&Path; 2]> {
    let original = form.file_path.as_deref()?;
    let restored = form.restoration.copy.as_deref()?;
    let paths = [original, restored];
    (original != restored && paths.into_iter().all(crate::audio::local_file_available))
        .then_some(paths)
}

pub(super) fn prepare_saved(form: &mut TrackForm) {
    let Some(paths) = saved_paths(form) else {
        if form.restoration.saved_preview.durations.is_some() {
            form.restoration.saved_preview = SavedPreview::default();
            form.restoration.player.stop();
        }
        return;
    };
    if form.restoration.saved_preview.durations.is_none() {
        form.restoration.saved_preview = SavedPreview {
            selected: usize::from(form.restoration.prefer),
            durations: Some(paths.map(crate::audio::track_duration)),
        };
    }
}

pub(super) fn saved_labels(l: Language) -> [&'static str; 2] {
    [
        l.tr("Original", "Originale", "Original"),
        l.tr("Restored", "Restaurée", "Restaurada"),
    ]
}

fn selection(state: &mut State) -> &mut usize {
    if state.render.is_some() {
        &mut state.selected
    } else {
        &mut state.saved_preview.selected
    }
}

fn name(kind: media::VersionKind, l: Language) -> &'static str {
    use media::VersionKind::*;
    match kind {
        Original => l.tr("Original", "Original", "Original"),
        Faithful => l.tr("Faithful", "Fidèle", "Fiel"),
        Modern => l.tr("Modern", "Moderne", "Moderna"),
        RemovedNoise => l.tr("Removed noise", "Bruit retiré", "Ruido eliminado"),
    }
}
fn play(app: &mut App, index: usize, at: Duration) {
    let (Some(f), Ok((_, settings))) = (&mut app.music.track_form, &app.catalog) else {
        return;
    };
    let lang = settings.language();
    let (label, path, duration) = if let Some(render) = &f.restoration.render {
        let version = &render.versions[index];
        (
            name(version.kind, lang),
            version.preview.as_path(),
            Some(version.duration),
        )
    } else {
        let Some(paths) = saved_paths(f) else { return };
        let duration = f
            .restoration
            .saved_preview
            .durations
            .and_then(|lengths| lengths[index]);
        (
            saved_labels(lang)[index],
            paths[index],
            duration.map(|d| d.as_secs_f64()),
        )
    };
    let path = path.to_owned();
    let state = &mut f.restoration;
    let start_ms = if duration.is_some_and(|duration| at.as_secs_f64() >= duration) {
        0
    } else {
        at.as_millis().min(u32::MAX as u128) as u32
    };
    match state.player.playback.play(
        label.into(),
        path,
        settings,
        PlaybackMode::Preview,
        None,
        TrackPlayback {
            start_ms,
            ..Default::default()
        },
        crate::audio::VolumeNormalization::Off,
    ) {
        Ok(()) => {
            *selection(state) = index;
            state.confirm = false;
            f.error = None;
            app.audio.clear_preview();
            app.music.close_preview_menu();
        }
        Err(e) => f.error = Some(e.to_string()),
    }
}
fn select(app: &mut App, index: usize) {
    let Some(f) = &mut app.music.track_form else {
        return;
    };
    let s = &mut f.restoration;
    if *selection(s) == index {
        return;
    }
    let pos = s.player.position();
    if s.player.active() {
        play(app, index, pos);
    } else {
        s.player.stop();
        s.player.cursor = pos;
        *selection(s) = index;
        s.confirm = false;
    }
}
fn toggle(app: &mut App) {
    let Some(f) = &mut app.music.track_form else {
        return;
    };
    let s = &mut f.restoration;
    if let Some(p) = s
        .player
        .playback
        .playing
        .as_ref()
        .filter(|p| !p.player.empty() && !s.player.playback.output_failed())
    {
        if p.player.is_paused() {
            app.audio.clear_preview();
            p.player.play();
            app.music.close_preview_menu();
        } else {
            p.player.pause();
        }
        return;
    }
    let (index, at) = (*selection(s), s.player.position());
    play(app, index, at);
}
fn clock(seconds: f64) -> String {
    let s = seconds as u64;
    format!("{:02}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60)
}

fn transport_label(player: &Comparison, lang: Language) -> &'static str {
    if player.active() {
        lang.tr("Pause", "Pause", "Pausa")
    } else {
        lang.tr("Play", "Lire", "Reproducir")
    }
}

fn position_slider(
    key: &'static str,
    time: f64,
    duration: f64,
    width: f32,
    lang: Language,
) -> Slider {
    Slider::new(key, time.min(duration) as f32)
        .range(0.0..=duration.max(0.001) as f32)
        .width(width)
        .label(lang.tr(
            "Playback position",
            "Position de lecture",
            "Posición de reproducción",
        ))
        .hide_label()
        .value_text(clock(time.min(duration)))
        .on_change(|app: &mut App, value, done| {
            if !done {
                return;
            }
            if let Some(f) = &mut app.music.track_form {
                let pos = Duration::from_secs_f32(value.max(0.));
                if let Err(e) = f.restoration.player.playback.seek(pos) {
                    f.error = Some(e.to_string());
                } else {
                    f.restoration.player.cursor = pos;
                }
            }
        })
}

pub(super) fn saved_view(app: &App, form: &TrackForm, cx: &rune::Cx<App>) -> Option<El> {
    const PLAYER: &str = "saved-restoration-player";
    let saved = &form.restoration.saved_preview;
    let durations = saved.durations?;
    let player = &form.restoration.player;
    let duration = durations[saved.selected].map(|d| d.as_secs_f64());
    let time = player.position().as_secs_f64();
    let kit = &app.dialog_kit();
    let lang = app.language();
    let label = lang.tr(
        "Compare versions",
        "Comparer les versions",
        "Comparar versiones",
    );
    let seek_width = cx.layout_with(PLAYER, |rect| rect[2]).unwrap_or(180.0);
    let timer = duration.map_or_else(
        || clock(time),
        |end| format!("{} / {}", clock(time.min(end)), clock(end)),
    );
    Some(
        col()
            .key(PLAYER)
            .w_full()
            .gap(6.)
            .child(
                text(label)
                    .font(kit.ty.body_medium)
                    .color(kit.c.text_base)
                    .wrap(),
            )
            .child(
                row()
                    .flex_wrap()
                    .gap(8.)
                    .center_y()
                    .child(
                        ui::action(transport_label(player, lang))
                            .on_press(toggle)
                            .build(kit)
                            .key("saved-restoration-play"),
                    )
                    .child(
                        SegmentedControl::new(&saved_labels(lang), Some(saved.selected))
                            .label(label)
                            .fit()
                            .on_pick(|app, index, _| select(app, index))
                            .build(kit)
                            .key("saved-restoration-version"),
                    )
                    .child(ui::copy(timer, kit)),
            )
            .children(duration.map(|end| {
                position_slider("saved-restoration-position", time, end, seek_width, lang)
                    .build(kit)
            }))
            .into(),
    )
}

pub(super) fn view(app: &App, state: &State, cx: &rune::Cx<App>) -> El {
    const PLAYER: &str = "restoration-player";
    let l = app.language();
    let kit = &app.dialog_kit();
    let r = state.render.as_ref().unwrap();
    let v = &r.versions[state.selected];
    let time = state.player.position().as_secs_f64().min(v.duration);
    let duration = v.duration;
    let seek_width = cx.layout_with(PLAYER, |rect| rect[2]).unwrap_or(180.0);
    // Keep the same amplitude scale across versions so their levels can be compared.
    let wave = waveform::view(
        kit,
        l,
        v.wave.clone(),
        (time / duration.max(0.001)) as f32,
        88.0,
        9.0,
        1.0,
    )
    .key("restoration-waveform");
    let transport = transport_label(&state.player, l);
    col()
        .key(PLAYER)
        .w_full()
        .gap(8.)
        .child(wave)
        .child(position_slider("restoration-position", time, duration, seek_width, l).build(kit))
        .child(
            row()
                .gap(12.)
                .center_y()
                .child(ui::action(transport).on_press(toggle).build(kit))
                .child(ui::copy(
                    format!("{} / {}", clock(time), clock(duration)),
                    kit,
                )),
        )
        .child(
            row()
                .flex_wrap()
                .gap(6.)
                .children(r.versions.iter().enumerate().map(|(i, v)| {
                    ui::action(name(v.kind, l))
                        .variant(if i == state.selected {
                            ButtonVariant::Neutral
                        } else {
                            ButtonVariant::Outline
                        })
                        .on_press(move |a| select(a, i))
                        .build(kit)
                })),
        )
        .children(v.loudness.map(|db| {
            ui::copy(
                format!(
                    "{} : {:.1} LUFS",
                    l.tr("Master level", "Niveau du master", "Nivel del máster"),
                    db
                ),
                kit,
            )
        }))
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio_ui::{PreviewSource, PreviewTrack};

    #[test]
    #[ignore = "requires FFmpeg and an available preview audio output"]
    fn switch_versions_at_the_same_position_playing_and_paused() -> anyhow::Result<()> {
        let work = tempfile::tempdir()?;
        let source = work.path().join("comparison.wav");
        let db = work.path().join("library.sqlite");
        let mut cmd =
            std::process::Command::new(if Path::new("/opt/homebrew/bin/ffmpeg").is_file() {
                "/opt/homebrew/bin/ffmpeg"
            } else {
                "ffmpeg"
            });
        assert!(cmd
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "anullsrc=r=44100:cl=mono",
                "-t",
                "6"
            ])
            .arg(&source)
            .status()?
            .success());
        fs::write(&db, catalog::SHIPPED_DATABASE)?;
        let mut app = App::new(catalog::open(&db));
        let (catalog, settings) = app.catalog.as_mut().unwrap();
        settings.db.execute(
            "UPDATE tracks SET is_local=1,is_user_track=1,file_path=?1 WHERE id=1",
            [source.to_str()],
        )?;
        settings.refresh_local_tracks(catalog)?;
        settings.set_audio_volume(PlaybackMode::Preview, 0, false)?;
        open_restoration(&mut app, 1);
        let render = restoration::render(&source, music::Settings::default())?;
        app.music.track_form.as_mut().unwrap().restoration.render = Some(render);
        // Use the muted preview output to exercise the separate broadcast player.
        let (_, settings) = app.catalog.as_ref().unwrap();
        app.audio
            .broadcast
            .playback
            .play(
                "Broadcast track".into(),
                source.clone(),
                settings,
                PlaybackMode::Preview,
                None,
                TrackPlayback::default(),
                crate::audio::VolumeNormalization::Off,
            )
            .map_err(|error| anyhow::anyhow!("{error}"))?;
        let start_preview = |app: &mut App| {
            let (_, settings) = app.catalog.as_ref().unwrap();
            let track = PreviewTrack {
                id: 1,
                playlist_entry: None,
                as_cortina: false,
            };
            app.audio.play_preview(
                PreviewSource::Track(track),
                track,
                "Preview track".into(),
                source.clone(),
                settings,
            );
            assert!(app.audio.preview_track().is_some());
        };
        let assert_playback_handoff = |app: &App| {
            assert!(app.audio.preview_track().is_none());
            let playback = &app.audio.broadcast.playback;
            let broadcast = &playback.playing.as_ref().unwrap().player;
            assert!(!broadcast.is_paused() && !broadcast.empty());
        };
        start_preview(&mut app);
        play(&mut app, 0, Duration::from_secs(2));
        assert_playback_handoff(&app);
        let state = |app: &App| {
            let f = app.music.track_form.as_ref().unwrap();
            assert!(f.error.is_none(), "{:?}", f.error);
            (
                f.restoration.selected,
                f.restoration.player.active(),
                f.restoration.player.position(),
            )
        };
        assert!(state(&app).1);
        select(&mut app, 1);
        let (index, playing, pos) = state(&app);
        assert_eq!((index, playing), (1, true));
        assert!((Duration::from_secs(2)..Duration::from_secs(4)).contains(&pos));
        toggle(&mut app);
        let (_, _, paused) = state(&app);
        select(&mut app, 2);
        assert_eq!(state(&app), (2, false, paused));
        toggle(&mut app);
        assert!(state(&app).1);
        toggle(&mut app);
        start_preview(&mut app);
        toggle(&mut app);
        assert!(state(&app).1);
        assert_playback_handoff(&app);

        let restored = work.path().join("restored.wav");
        let form = app.music.track_form.as_mut().unwrap();
        let restoration = &mut form.restoration;
        let render = restoration.render.take().unwrap();
        fs::copy(render.versions[1].master.as_ref().unwrap(), &restored)?;
        restoration.player.stop();
        restoration.copy = Some(restored.clone());
        restoration.prefer = true;

        let mut runtime = rune::App::new(ui::spec())
            .init(move || app)
            .headless_runtime((640., 480.), rune::Env::default());
        runtime.frame(0.);
        runtime.frame(0.3);
        let click = |runtime: &mut rune::Runtime<App>, key| {
            let (x, y) = runtime.find(key).unwrap_or_else(|| panic!("{key}"));
            runtime.pointer_down(x, y);
            runtime.pointer_up(x, y);
            runtime.frame(0.3);
        };
        let preview = |app: &App| {
            let state = &app.music.track_form.as_ref().unwrap().restoration;
            (
                state.prefer,
                state.player.playback.playing.as_ref().map(|p| p.path.clone()),
                state.player.active(),
                state.player.position(),
            )
        };
        click(&mut runtime, "saved-restoration-position");
        let (_, _, _, passage) = preview(&runtime.state);
        assert!(passage.abs_diff(Duration::from_secs(3)) < Duration::from_millis(100));
        click(&mut runtime, "saved-restoration-version/segment0");
        assert_eq!(preview(&runtime.state), (true, None, false, passage));
        click(&mut runtime, "saved-restoration-play");
        let (_, path, active, original_at) = preview(&runtime.state);
        assert!(active);
        assert_eq!(path.as_deref(), Some(source.as_path()));
        assert!(original_at.abs_diff(passage) < Duration::from_secs(1));
        click(&mut runtime, "saved-restoration-version/segment1");
        let (preferred, path, active, restored_at) = preview(&runtime.state);
        assert!(preferred && active);
        assert_eq!(path.as_deref(), Some(restored.as_path()));
        assert!(restored_at.abs_diff(original_at) < Duration::from_secs(1));
        click(&mut runtime, "saved-restoration-play");
        let (_, _, active, paused_at) = preview(&runtime.state);
        assert!(!active);
        click(&mut runtime, "saved-restoration-version/segment0");
        let (preferred, path, active, next_at) = preview(&runtime.state);
        assert!(preferred && path.is_none() && !active);
        assert!(next_at.abs_diff(paused_at) < Duration::from_millis(100));
        click(&mut runtime, "saved-restoration-play");
        assert!(preview(&runtime.state).2);
        click(&mut runtime, "track-tab-playback");
        assert_eq!(preview(&runtime.state), (true, None, false, Duration::ZERO));
        fs::remove_file(restored)?;
        click(&mut runtime, "track-tab-restoration");
        assert!(runtime.find("saved-restoration-player").is_none());
        Ok(())
    }
}
