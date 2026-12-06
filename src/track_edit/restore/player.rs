use super::*;
use crate::{
    audio::Playback,
    catalog::{PlaybackMode, TrackPlayback},
};
use rune::{canvas_with, Shape};
use rune_kit::Slider;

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
    let state = &mut f.restoration;
    let Some(v) = state.render.as_ref().and_then(|r| r.versions.get(index)) else {
        return;
    };
    let start_ms = if at.as_secs_f64() >= v.duration {
        0
    } else {
        at.as_millis().min(u32::MAX as u128) as u32
    };
    match state.player.playback.play(
        name(v.kind, settings.language()).into(),
        v.preview.clone(),
        settings,
        PlaybackMode::Preview,
        None,
        TrackPlayback {
            start_ms,
            ..Default::default()
        },
    ) {
        Ok(()) => {
            state.selected = index;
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
    if s.selected == index {
        return;
    }
    let pos = s.player.position();
    if s.player.active() {
        play(app, index, pos);
    } else {
        s.player.stop();
        s.player.cursor = pos;
        s.selected = index;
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
    let (index, at) = (s.selected, s.player.position());
    play(app, index, at);
}
fn clock(seconds: f64) -> String {
    let s = seconds as u64;
    format!("{:02}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60)
}
pub(super) fn view(app: &App, state: &State) -> El {
    let l = app.language();
    let kit = &app.dialog_kit();
    let r = state.render.as_ref().unwrap();
    let v = &r.versions[state.selected];
    let time = state.player.position().as_secs_f64().min(v.duration);
    let samples = v.wave.clone();
    let duration = v.duration;
    let done = kit.c.text_accent;
    let remaining = kit.c.text_muted;
    let wave = canvas_with(move |[w, h], scale| {
        let step = w / samples.len().max(1) as f32;
        samples
            .iter()
            .enumerate()
            .fold(Shape::new(), |shape, (i, sample)| {
                let bar = (sample.sqrt() * h).clamp(1., h.max(1.));
                shape.rect(
                    [
                        i as f32 * step,
                        (h - bar) * 0.5,
                        (step * 0.7).max(1. / scale),
                        bar,
                    ],
                    if (i as f64 / samples.len() as f64) * duration <= time {
                        done
                    } else {
                        remaining
                    },
                )
            })
    })
    .w_full()
    .h(44.);
    let transport = if state.player.active() {
        l.tr("Pause", "Pause", "Pausa")
    } else {
        l.tr("Play", "Lire", "Reproducir")
    };
    col()
        .gap(8.)
        .child(
            text(l.tr(
                "Compare versions",
                "Comparer les versions",
                "Comparar versiones",
            ))
            .font(kit.ty.body_medium)
            .color(kit.c.text_base),
        )
        .child(wave)
        .child(
            Slider::new("restoration-position", time as f32)
                .range(0.0..=duration.max(0.001) as f32)
                .width(460.)
                .label(l.tr(
                    "Playback position",
                    "Position de lecture",
                    "Posición de reproducción",
                ))
                .hide_label()
                .value_text(clock(time))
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
                .build(kit),
        )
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
        Ok(())
    }
}
