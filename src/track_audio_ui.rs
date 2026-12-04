use crate::{
    audio::{MAX_SPEED, MIN_SPEED},
    catalog::{Settings, TrackAudio},
    equalizer::MAX_GAIN,
    i18n::Language,
    ui::{self, App},
};
use rune::{col, row, text, El, HasPopup, Icon, ScrollSpec};
use crate::appearance::{IconButton, Role};
use rune_kit::{ButtonVariant, ControlSize, Dialog, Slider};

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

#[derive(Clone, Copy)]
pub(crate) struct Editor {
    target: Target,
    original: TrackAudio,
    draft: TrackAudio,
    mixed: bool,
    replaces_speed_override: bool,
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
        let (original, mixed) = match self {
            Self::Track(id) => (settings.track_audio(id)?, false),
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
                    values.len() > 1,
                )
            }
        };
        Ok(Editor {
            target: self,
            original,
            draft: original,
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

pub(crate) fn view(app: &App, layers: &mut Vec<El>) {
    let Some(editor) = app.audio.track_settings else {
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
    let speed =
        matches!(editor.target, Target::Track(_)).then(|| speed_slider(app, editor.draft.speed));
    let override_note = editor.replaces_speed_override.then(|| {
        ui::copy(lang.tr(
            "Saving replaces any previous speed set for this track in the Broadcast queue.",
            "L’enregistrement remplace toute vitesse définie auparavant pour cette piste dans la file de diffusion.",
            "Al guardar se sustituye cualquier velocidad anterior de esta pista en la cola de difusión.",
        ), kit).w_full().wrap()
    });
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

fn save(app: &mut App, reset: bool) {
    let (Some(editor), Ok((catalog, settings))) = (app.audio.track_settings, &mut app.catalog)
    else {
        return;
    };
    let audio = if reset {
        TrackAudio::default()
    } else {
        editor.draft
    };
    let lang = settings.language();
    let (changed, speed) = match editor.target {
        Target::Track(id) => (
            settings.set_track_audio(id, audio).map(|()| vec![id]),
            Some(audio.speed),
        ),
        Target::Tanda(id) => (settings.set_tanda_eq(id, audio.gains), None),
    };
    let changed = match changed {
        Ok(changed) => changed,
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

fn speed_slider(app: &App, speed: u8) -> El {
    let kit = &app.panel_kit(Role::Surface);
    let label = app.language().tr("Speed", "Vitesse", "Velocidad");
    let value = format!("{speed} %");
    row()
        .center_y()
        .gap(8.0)
        .child(text(label).font(kit.ty.ui).color(kit.c.text_muted).w(72.0))
        .child(
            Slider::new("track-audio-speed", f32::from(speed))
                .range(f32::from(MIN_SPEED)..=f32::from(MAX_SPEED))
                .step(1.0)
                .width(118.0)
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
                .w(52.0)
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
        Env, Runtime,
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
             UPDATE tracks SET is_cortina = 1 WHERE id = 2;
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
        assert!(x >= left && x + w <= left + width && y >= top && y + h <= top + height);
        assert!(elements.iter().any(|element| element.text.as_deref()
            == Some("Ces réglages sont sauvegardés pour la préécoute et la diffusion.")));
        runtime.set_viewport((1080.0, 740.0), 1.0);
        runtime.frame(0.3);
        band(&mut runtime, "track-eq-bass", 4.0);
        band(&mut runtime, "track-audio-speed", 130.0);
        click(&mut runtime, save);
        assert!(runtime.find("track-modified").is_some());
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
        band(&mut runtime, "track-eq-mid", -3.0);
        click(&mut runtime, save);
        click(&mut runtime, "t-cortinas");
        assert!(runtime.find("track-modified").is_some());
        click(&mut runtime, edit);
        assert_eq!(
            runtime.state.audio.track_settings.unwrap().draft.gains,
            [0, -3, 0]
        );
        click(&mut runtime, "track-audio-settings-dialog/header/close");

        let (catalog, settings) = catalog::open(&path).unwrap();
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

        click(&mut runtime, "t-music");
        click(&mut runtime, edit);
        click(&mut runtime, reset);
        assert_eq!(settings.track_audio(1).unwrap(), TrackAudio::default());
        assert!(runtime.find("track-modified").is_none());
    }
}
