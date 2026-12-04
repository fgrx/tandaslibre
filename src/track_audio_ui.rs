use crate::{
    appearance::{IconButton, Role},
    audio::{MAX_SPEED, MIN_SPEED},
    catalog::{Settings, TrackAudio},
    equalizer::MAX_GAIN,
    i18n::Language,
    ui::{self, App},
};
use rune::{col, row, text, El, HasPopup, Icon, ScrollSpec, TextEdit};
use rune_kit::{ButtonVariant, ControlSize, Dialog, Slider, TextInput};

pub(crate) const EQUALIZER_ICON: Icon = Icon::svg(
    "tangodb-equalizer",
    r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round">
        <path d="M5 3v4m0 4v10M12 3v10m0 4v4M19 3v6m0 4v8"/>
        <circle cx="5" cy="9" r="2"/><circle cx="12" cy="15" r="2"/><circle cx="19" cy="11" r="2"/>
    </svg>"#,
);

#[derive(Clone, Copy)]
enum Target {
    Track(i64),
    Tanda(i64),
}

pub(crate) struct Editor {
    target: Target,
    original: TrackAudio,
    draft: TrackAudio,
    times: Option<PlaybackTimes>,
    mixed: bool,
    replaces_speed_override: bool,
}

struct PlaybackTimes {
    original: [String; 2],
    draft: [TextEdit; 2],
}

impl PlaybackTimes {
    fn new(start_ms: u32, end_ms: Option<u32>) -> Self {
        let original =
            [start_ms, end_ms.unwrap_or_default()].map(|ms| (f64::from(ms) / 1000.0).to_string());
        let draft = original.each_ref().map(|value| TextEdit::new(value));
        Self { original, draft }
    }

    fn changed(&self) -> bool {
        self.draft
            .iter()
            .zip(&self.original)
            .any(|(draft, original)| draft.text != *original)
    }

    fn parse(&self, lang: Language) -> Result<(u32, Option<u32>), &'static str> {
        let start = parse_playback_time(
            &self.draft[0],
            lang.tr(
                "Enter a valid start time in seconds (0 or more).",
                "Saisissez un début de lecture valide en secondes (0 ou plus).",
                "Introduce un inicio de reproducción válido en segundos (0 o más).",
            ),
        )?;
        let end = parse_playback_time(&self.draft[1], lang.tr(
            "Enter a valid end time in seconds (0 for no limit).",
            "Saisissez une fin de lecture valide en secondes (0 pour ne pas limiter la lecture).",
            "Introduce un final de reproducción válido en segundos (0 para no limitar la reproducción).",
        ))?;
        Ok((start, (end != 0).then_some(end)))
    }
}

fn parse_playback_time(edit: &TextEdit, error: &'static str) -> Result<u32, &'static str> {
    let value = edit.text.trim();
    if value.is_empty() {
        return Ok(0);
    }
    value
        .replace(',', ".")
        .parse::<f64>()
        .ok()
        .filter(|seconds| *seconds >= 0.0)
        .map(|seconds| (seconds * 1000.0).round())
        .filter(|ms| *ms <= f64::from(u32::MAX))
        .map(|ms| ms as u32)
        .ok_or(error)
}

impl Target {
    fn label(self, lang: Language) -> &'static str {
        match self {
            Self::Track(_) => lang.tr(
                "Track equalizer and speed",
                "Égaliseur et vitesse de la piste",
                "Ecualizador y velocidad de la pista",
            ),
            Self::Tanda(_) => lang.tr(
                "Tanda equalizer",
                "Égaliseur de la tanda",
                "Ecualizador de la tanda",
            ),
        }
    }

    fn read(self, settings: &Settings) -> rusqlite::Result<Editor> {
        let (original, times, mixed) = match self {
            Self::Track(id) => {
                let playback = settings.track_playback(id)?;
                let times = PlaybackTimes::new(playback.start_ms, playback.end_ms);
                (playback.audio, Some(times), false)
            }
            Self::Tanda(id) => {
                let values = settings.tanda_eq_values(id)?;
                let Some(&first) = values.first() else {
                    return Err(rusqlite::Error::QueryReturnedNoRows);
                };
                let gains = std::array::from_fn(|band| {
                    if values.iter().all(|gains| gains[band] == first[band]) {
                        first[band]
                    } else {
                        0
                    }
                });
                (
                    TrackAudio {
                        gains,
                        ..TrackAudio::default()
                    },
                    None,
                    values.len() > 1,
                )
            }
        };
        Ok(Editor {
            target: self,
            original,
            draft: original,
            times,
            mixed,
            replaces_speed_override: match self {
                Self::Track(id) => settings.has_track_speed_override(id)?,
                Self::Tanda(_) => false,
            },
        })
    }

    fn button(self, app: &App, key: &'static str, size: ControlSize, disabled: bool) -> El {
        let label = self.label(app.language());
        IconButton::new(&EQUALIZER_ICON)
            .label(label)
            .help(label)
            .control_size(size)
            .disabled(disabled)
            .on_press(move |app: &mut App| {
                if let Ok((_, settings)) = &app.catalog {
                    match self.read(settings) {
                        Ok(editor) => app.audio.track_settings = Some(editor),
                        Err(error) => app
                            .audio
                            .report_audio_setting_error(settings.language(), error),
                    }
                }
            })
            .build(&app.kit)
            .has_popup(HasPopup::Dialog)
            .key(key)
    }
}

pub(crate) fn track_button(app: &App, id: i64, key: &'static str, size: ControlSize) -> El {
    Target::Track(id).button(app, key, size, false)
}

pub(crate) fn tanda_button(app: &App, id: i64, empty: bool) -> El {
    Target::Tanda(id).button(app, "tanda-equalizer", ControlSize::Regular, empty)
}

pub(crate) fn modified_label(app: &App, kit: &rune_kit::Kit, modified: bool) -> Option<El> {
    modified.then(|| {
        text(
            app.language()
                .tr("Track modified", "Piste modifiée", "Pista modificada"),
        )
        .font(kit.ty.ui)
        .color(kit.c.text_muted)
        .key("track-modified")
    })
}

pub(crate) fn view(app: &App, window_size: Option<[f32; 2]>, layers: &mut Vec<El>) {
    let Some(editor) = &app.audio.track_settings else {
        return;
    };
    let lang = app.language();
    let kit = &app.panel_kit(Role::Surface);
    let description = match editor.target {
        Target::Track(_) => lang.tr(
            "These settings are saved for Preview and Broadcast.",
            "Ces réglages sont sauvegardés pour la préécoute et la diffusion.",
            "Estos ajustes se guardan para la preescucha y la difusión.",
        ),
        Target::Tanda(_) if editor.mixed => lang.tr(
            "The tracks have different equalizer settings. Saving replaces them on every track, wherever it is played.",
            "Les pistes ont des réglages différents. L’enregistrement les remplace pour toutes les pistes, partout où elles sont jouées.",
            "Las pistas tienen ajustes distintos. Al guardar se sustituyen en todas las pistas, dondequiera que se reproduzcan.",
        ),
        Target::Tanda(_) => lang.tr(
            "Applies to every track in this tanda, wherever it is played.",
            "S’applique à toutes les pistes de la tanda, partout où elles sont jouées.",
            "Se aplica a todas las pistas de la tanda, dondequiera que se reproduzcan.",
        ),
    };
    let close = |app: &mut App| app.audio.track_settings = None;
    let track = match editor.target {
        Target::Track(id) => app
            .catalog
            .as_ref()
            .ok()
            .and_then(|(catalog, _)| catalog.find_track(id)),
        Target::Tanda(_) => None,
    };
    let speed = matches!(editor.target, Target::Track(_)).then(|| {
        let slider_width = if window_size.is_some_and(|[width, _]| width < 400.0) {
            68.0
        } else {
            118.0
        };
        speed_slider(
            app,
            editor.draft.speed,
            track.and_then(|track| track.bpm),
            slider_width,
        )
    });
    let override_note = editor.replaces_speed_override.then(|| {
        ui::copy(lang.tr(
            "Saving replaces any previous speed set for this track in the Broadcast queue.",
            "L’enregistrement remplace toute vitesse définie auparavant pour cette piste dans la file de diffusion.",
            "Al guardar se sustituye cualquier velocidad anterior de esta pista en la cola de difusión.",
        ), kit).w_full().wrap()
    });
    let times_changed = editor.times.as_ref().is_some_and(PlaybackTimes::changed);
    let has_saved_times = editor
        .times
        .as_ref()
        .is_some_and(|times| times.original.iter().any(|value| value != "0"));
    let playback_fields = editor.times.as_ref().map(|times| playback_fields(app, times));
    Dialog::new("track-audio-settings", editor.target.label(lang))
        .open(true)
        .fit()
        .width(420.0)
        .description(description)
        .close_label(lang.close())
        .on_close(close)
        .child(
            col()
                .key("track-audio-scroll")
                .w_full()
                .shrink()
                .min_h(0.0)
                .scroll(ScrollSpec::default())
                .child(
                    col()
                        .w_full()
                        .padding(12.0)
                        .gap(10.0)
                        .children(track.map(|track| {
                            text(&track.title)
                                .font(kit.ty.body_medium)
                                .color(kit.c.text_base)
                                .max_lines(1)
                        }))
                        .child(equalizer_sliders(
                            app,
                            ["track-eq-bass", "track-eq-mid", "track-eq-treble"],
                            editor.draft.gains,
                            |app, band, gain, _| {
                                if let Some(editor) = &mut app.audio.track_settings {
                                    editor.draft.gains[band] = gain;
                                }
                            },
                        ))
                        .children(speed)
                        .children(playback_fields)
                        .children(override_note)
                        .child(
                            row()
                                .w_full()
                                .flex_wrap()
                                .justify_end()
                                .center_y()
                                .gap(8.0)
                                .child(
                                    ui::action(lang.tr("Reset", "Réinitialiser", "Restablecer"))
                                        .variant(ButtonVariant::Ghost)
                                        .disabled(
                                            !editor.mixed
                                                && !editor.replaces_speed_override
                                                && !has_saved_times
                                                && !times_changed
                                                && editor.original == TrackAudio::default()
                                                && editor.draft == editor.original,
                                        )
                                        .on_press(|app| save(app, true))
                                        .build(kit)
                                        .key("track-audio-reset"),
                                )
                                .child(ui::action(lang.cancel()).on_press(close).build(kit))
                                .child(
                                    ui::action(lang.tr("Save", "Enregistrer", "Guardar"))
                                        .variant(ButtonVariant::Submit)
                                        .disabled(
                                            !editor.mixed
                                                && !editor.replaces_speed_override
                                                && !times_changed
                                                && editor.original == editor.draft,
                                        )
                                        .on_press(|app| save(app, false))
                                        .build(kit)
                                        .key("track-audio-save"),
                                ),
                        ),
                ),
        )
        .build(kit, layers);
}

fn playback_fields(app: &App, times: &PlaybackTimes) -> El {
    let lang = app.language();
    let kit = &app.panel_kit(Role::Surface);
    let field_kit = app.field_kit(kit, Role::Form);
    let fields = [
        (
            "track-audio-playback-start",
            lang.tr(
                "Start playback at (s)",
                "Début de lecture (s)",
                "Inicio de reproducción (s)",
            ),
        ),
        (
            "track-audio-playback-end",
            lang.tr(
                "End playback at (s)",
                "Fin de lecture (s)",
                "Fin de reproducción (s)",
            ),
        ),
    ];
    row()
        .w_full()
        .gap(12.0)
        .children(fields.into_iter().enumerate().map(|(index, (key, label))| {
            col()
                .w(0.0)
                .grow(1.0)
                .min_w(0.0)
                .justify_end()
                .gap(4.0)
                .child(text(label).font(kit.ty.ui).color(kit.c.text_muted).wrap())
                .child(
                    TextInput::new(&times.draft[index])
                        .label(label)
                        .placeholder("0")
                        .width(None)
                        .on_edit(move |app: &mut App| {
                            let editor = app.audio.track_settings.as_mut().unwrap();
                            &mut editor.times.as_mut().unwrap().draft[index]
                        })
                        .build(&field_kit)
                        .key(key),
                )
        }))
}

fn save(app: &mut App, reset: bool) {
    let (Some(editor), Ok((catalog, settings))) = (&app.audio.track_settings, &mut app.catalog)
    else {
        return;
    };
    let audio = if reset {
        TrackAudio::default()
    } else {
        editor.draft
    };
    let lang = settings.language();
    let result: Result<_, Box<dyn std::error::Error>> = (|| match editor.target {
        Target::Track(id) => {
            let times = if reset {
                Some((0, None))
            } else if let Some(times) = editor.times.as_ref().filter(|times| times.changed()) {
                let (start, end) = times.parse(lang)?;
                let duration = if start != 0 || end.is_some() {
                    catalog
                        .find_track(id)
                        .and_then(|track| track.file_path.as_deref())
                        .and_then(crate::audio::track_duration)
                } else {
                    None
                };
                crate::audio::validate_playback_times(start, end, duration, lang)?;
                Some((start, end))
            } else {
                None
            };
            settings.set_track_audio(id, audio, times)?;
            Ok((vec![id], Some(audio.speed)))
        }
        Target::Tanda(id) => Ok((settings.set_tanda_eq(id, audio.gains)?, None)),
    })();
    let (changed, speed) = match result {
        Ok(saved) => saved,
        Err(error) => {
            app.error = Some((
                lang.tr(
                    "Could not save audio settings",
                    "Impossible d’enregistrer les réglages audio",
                    "No se pudieron guardar los ajustes de audio",
                ),
                error.to_string(),
            ));
            return;
        }
    };
    for track in catalog.tracks.iter_mut().chain(&mut catalog.music_tracks) {
        if changed.contains(&track.id) {
            track.audio.gains = audio.gains;
            if let Some(speed) = speed {
                track.audio.speed = speed;
            }
        }
    }
    app.music.revision += 1;
    let changed_speed = speed.filter(|&speed| speed != editor.original.speed);
    for &id in &changed {
        app.audio
            .apply_preview_track_audio(id, audio.gains, changed_speed, lang);
    }
    app.audio
        .broadcast
        .sync_track_audio(settings, &changed, audio.gains, speed.is_some());
    app.audio.track_settings = None;
}

fn speed_slider(app: &App, speed: u8, base_bpm: Option<f64>, slider_width: f32) -> El {
    let kit = &app.panel_kit(Role::Surface);
    let label = app.language().tr("Speed", "Vitesse", "Velocidad");
    let value = base_bpm
        .filter(|bpm| bpm.is_finite() && *bpm > 0.0)
        .map(|bpm| {
            let playback_bpm = bpm * (f64::from(speed) / 100.0);
            format!(
                "{} BPM → {} BPM",
                ui::format_bpm(bpm),
                ui::format_bpm(playback_bpm)
            )
        })
        .unwrap_or_else(|| format!("{speed} %"));
    row()
        .w_full()
        .flex_wrap()
        .center_y()
        .gap(8.0)
        .child(text(label).font(kit.ty.ui).color(kit.c.text_muted).w(72.0))
        .child(
            Slider::new("track-audio-speed", f32::from(speed))
                .range(f32::from(MIN_SPEED)..=f32::from(MAX_SPEED))
                .step(1.0)
                .width(slider_width)
                .control_size(ControlSize::Mini)
                .label(label)
                .hide_label()
                .value_text(&value)
                .on_change(|app: &mut App, speed, _| {
                    if let Some(editor) = &mut app.audio.track_settings {
                        editor.draft.speed = speed as u8;
                    }
                })
                .build(kit),
        )
        .child(
            text(value)
                .font(kit.ty.ui)
                .color(kit.c.text_base)
                .key("track-audio-speed-value"),
        )
}

pub(crate) fn equalizer_sliders(
    app: &App,
    keys: [&'static str; 3],
    gains: [i8; 3],
    on_change: impl Fn(&mut App, usize, i8, bool) + Copy + 'static,
) -> El {
    let kit = &app.panel_kit(Role::Surface);
    let lang = app.language();
    let labels = [
        lang.tr("Bass", "Graves", "Graves"),
        lang.tr("Midrange", "Médiums", "Medios"),
        lang.tr("Treble", "Aigus", "Agudos"),
    ];
    let max = f32::from(MAX_GAIN);
    col()
        .gap(3.0)
        .children(labels.into_iter().enumerate().map(|(band, label)| {
            let gain = gains[band];
            let value = if gain == 0 {
                "0 dB".to_owned()
            } else {
                format!("{gain:+} dB")
            };
            row()
                .center_y()
                .gap(8.0)
                .child(text(label).font(kit.ty.ui).color(kit.c.text_muted).w(72.0))
                .child(
                    Slider::new(keys[band], f32::from(gain))
                        .range(-max..=max)
                        .step(1.0)
                        .width(118.0)
                        .control_size(ControlSize::Mini)
                        .label(label)
                        .hide_label()
                        .value_text(&value)
                        .disabled(app.catalog.is_err())
                        .on_change(move |app: &mut App, gain, done| {
                            on_change(app, band, gain as i8, done)
                        })
                        .build(kit),
                )
                .child(text(value).font(kit.ty.ui).color(kit.c.text_base).w(52.0))
        }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog;
    use rune::{
        accesskit::{Action, ActionData},
        Env, Key, KeyEvent, Mods, Runtime,
    };

    #[test]
    fn edits_track_and_tanda_audio_across_tabs_and_restores_it_after_reopening() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("audio.sqlite");
        std::fs::write(&path, catalog::SHIPPED_DATABASE).unwrap();
        let (_, mut settings) = catalog::open(&path).unwrap();
        settings.set_language(Language::French).unwrap();
        assert_eq!(settings.track_audio(1).unwrap(), TrackAudio::default());
        settings
            .db
            .execute_batch(
                "BEGIN;
             UPDATE tracks SET is_user_track = 1, is_local = 1 WHERE id IN (1, 2);
             UPDATE tracks SET bpm = 124.5 WHERE id = 1;
             UPDATE tracks SET is_cortina = 1, bpm = NULL WHERE id = 2;
             INSERT INTO tandas (id, title, musical_type_id)
             SELECT 41, 'Audio test', min(id) FROM musical_types;
             INSERT INTO tanda_tracks (tanda_id, position, track_id)
              VALUES (41, 1, 1), (41, 2, 2);
              COMMIT;",
            )
            .unwrap();
        let app_path = path.clone();
        let mut runtime = rune::App::new(ui::spec())
            .init(move || App::new(catalog::open(&app_path)))
            .headless_runtime((1080.0, 740.0), Env::default());
        runtime.frame(0.0);
        let click = |runtime: &mut Runtime<App>, key: &str| {
            let (x, y) = runtime.find(key).unwrap_or_else(|| panic!("missing {key}"));
            runtime.pointer_move(x, y);
            runtime.pointer_down(x, y);
            runtime.pointer_up(x, y);
            runtime.frame(0.3);
        };
        let band = |runtime: &mut Runtime<App>, key, value| {
            assert!(runtime.accessibility_action(
                key,
                Action::SetValue,
                Some(ActionData::NumericValue(value))
            ));
            runtime.frame(0.3);
        };
        let edit = "track-audio-settings-button";
        let save = "track-audio-save";
        let reset = "track-audio-reset";
        let assert_speed_label = |runtime: &Runtime<App>, expected: &str| {
            assert!(runtime.elements().iter().any(|element| {
                element.path.ends_with("/track-audio-speed-value")
                    && element.text.as_deref() == Some(expected)
            }));
        };

        click(&mut runtime, "t-music");
        click(&mut runtime, edit);
        runtime.set_viewport((340.0, 270.0), 1.0);
        runtime.frame(0.3);
        let elements = runtime.elements();
        let rect = |key: &str| {
            elements
                .iter()
                .find(|element| element.path.ends_with(key))
                .unwrap()
                .rect
        };
        let [left, top, width, height] = rect("/track-audio-settings-dialog");
        let [x, y, w, h] = rect("/track-audio-speed-value");
        assert!(
            x >= left && x + w <= left + width && y >= top && y + h <= top + height,
            "speed value {x}, {y}, {w}, {h} is outside dialog {left}, {top}, {width}, {height}"
        );
        assert_speed_label(&runtime, "125 BPM → 125 BPM");
        assert!(elements.iter().any(|element| element.text.as_deref()
            == Some("Ces réglages sont sauvegardés pour la préécoute et la diffusion.")));
        runtime.set_viewport((1080.0, 740.0), 1.0);
        runtime.frame(0.3);
        let start = "track-audio-playback-start";
        let end = "track-audio-playback-end";
        let (start_x, start_y) = runtime.find(start).unwrap();
        let (end_x, end_y) = runtime.find(end).unwrap();
        assert!(start_x < end_x && (start_y - end_y).abs() < 1.0);
        for (key, value) in [(start, "1,5"), (end, "42,5")] {
            click(&mut runtime, key);
            runtime.key(KeyEvent {
                key: Key::Command('a'),
                mods: Mods {
                    cmd: true,
                    ..Mods::default()
                },
            });
            for character in value.chars() {
                runtime.key(KeyEvent {
                    key: Key::Text(character.to_string()),
                    mods: Mods::default(),
                });
            }
            runtime.frame(0.3);
        }
        band(&mut runtime, "track-eq-bass", 4.0);
        band(&mut runtime, "track-audio-speed", 130.0);
        assert_speed_label(&runtime, "125 BPM → 162 BPM");
        click(&mut runtime, save);
        assert!(runtime.find("track-modified").is_some());
        let playback = settings.track_playback(1).unwrap();
        assert_eq!((playback.start_ms, playback.end_ms), (1500, Some(42500)));
        assert_eq!(
            settings.track_audio(1).unwrap(),
            TrackAudio {
                gains: [4, 0, 0],
                speed: 130
            }
        );

        click(&mut runtime, "t-tandas");
        let (pencil_x, _) = runtime.find("tanda-41/edit").unwrap();
        let (eq_x, _) = runtime.find("tanda-41/tanda-equalizer").unwrap();
        assert!(pencil_x < eq_x);
        click(&mut runtime, "tanda-41/tanda-equalizer");
        assert!(runtime.find(start).is_none());
        band(&mut runtime, "track-eq-mid", -3.0);
        click(&mut runtime, save);
        click(&mut runtime, "t-cortinas");
        assert!(runtime.find("track-modified").is_some());
        click(&mut runtime, edit);
        assert_eq!(
            runtime.state.audio.track_settings.as_ref().unwrap().draft.gains,
            [0, -3, 0]
        );
        band(&mut runtime, "track-audio-speed", 120.0);
        assert_speed_label(&runtime, "120 %");
        click(&mut runtime, "track-audio-settings-dialog/header/close");

        let (catalog, settings) = catalog::open(&path).unwrap();
        assert_eq!(catalog.find_track(1).unwrap().bpm, Some(124.5));
        assert_eq!(
            catalog.find_track(1).unwrap().audio,
            TrackAudio {
                gains: [0, -3, 0],
                speed: 130
            }
        );
        assert_eq!(
            settings.track_audio(2).unwrap(),
            TrackAudio {
                gains: [0, -3, 0],
                speed: 100
            }
        );
        click(&mut runtime, "t-tandas");
        click(&mut runtime, "tanda-41/tanda-equalizer");
        click(&mut runtime, reset);
        assert_eq!(
            settings.track_audio(1).unwrap(),
            TrackAudio {
                gains: [0; 3],
                speed: 130
            }
        );
        assert_eq!(settings.track_audio(2).unwrap(), TrackAudio::default());
        let playback = settings.track_playback(1).unwrap();
        assert_eq!((playback.start_ms, playback.end_ms), (1500, Some(42500)));

        click(&mut runtime, "t-music");
        click(&mut runtime, edit);
        click(&mut runtime, reset);
        assert_eq!(settings.track_audio(1).unwrap(), TrackAudio::default());
        let playback = settings.track_playback(1).unwrap();
        assert_eq!((playback.start_ms, playback.end_ms), (0, None));
        assert!(runtime.find("track-modified").is_none());
    }
}
