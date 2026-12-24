use crate::{
    appearance::{IconButton, Role},
    audio::{MAX_SPEED, MAX_TRACK_GAIN_DB, MIN_SPEED},
    catalog::{Settings, TrackAudio},
    equalizer::MAX_GAIN,
    i18n::Language,
    track_edit,
    ui::{self, App},
};
use rune::{col, row, text, El, HasPopup, Icon, TextEdit};
use rune_kit::{ButtonVariant, ControlSize, Slider, TextInput};

pub(crate) const EQUALIZER_ICON: Icon = Icon::svg(
    "tangodb-equalizer",
    r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round">
        <path d="M5 3v4m0 4v10M12 3v10m0 4v4M19 3v6m0 4v8"/>
        <circle cx="5" cy="9" r="2"/><circle cx="12" cy="15" r="2"/><circle cx="19" cy="11" r="2"/>
    </svg>"#,
);

const TRACK_SETTINGS_ICON: Icon = Icon::svg(
    "tangodb-track-settings",
    r#"<svg viewBox="0 0 24 24" fill="currentColor">
        <circle cx="5" cy="12" r="1.75"/><circle cx="12" cy="12" r="1.75"/><circle cx="19" cy="12" r="1.75"/>
    </svg>"#,
);

pub(crate) struct PlaybackForm {
    original: TrackAudio,
    draft: TrackAudio,
    times: PlaybackTimes,
    replaces_speed_override: bool,
    reset: bool,
}

impl PlaybackForm {
    pub(crate) fn read(settings: &Settings, id: i64) -> rusqlite::Result<Self> {
        let playback = settings.track_playback(id)?;
        Ok(Self {
            original: playback.audio,
            draft: playback.audio,
            times: PlaybackTimes::new(playback.start_ms, playback.end_ms),
            replaces_speed_override: settings.has_track_speed_override(id)?,
            reset: false,
        })
    }

    pub(crate) fn edited_times(
        &self,
        lang: Language,
    ) -> Result<Option<(u32, Option<u32>)>, &'static str> {
        self.times
            .changed()
            .then(|| self.times.parse(lang))
            .transpose()
    }

    pub(crate) fn audio(&self) -> TrackAudio {
        self.draft
    }

    pub(crate) fn set_eq_gains(&mut self, gains: [i8; 3]) {
        self.draft.gains = gains;
    }

    pub(crate) fn changed_eq_gains(&self) -> Option<[i8; 3]> {
        (self.draft.gains != self.original.gains).then_some(self.draft.gains)
    }

    pub(crate) fn changed_speed(&self) -> Option<u8> {
        (self.draft.speed != self.original.speed).then_some(self.draft.speed)
    }

    pub(crate) fn changed_gain(&self) -> Option<i8> {
        (self.draft.gain_db != self.original.gain_db).then_some(self.draft.gain_db)
    }

    pub(crate) fn has_changes(&self) -> bool {
        self.draft != self.original || self.times.changed() || self.reset
    }

    pub(crate) fn has_speed_override(&self) -> bool {
        self.replaces_speed_override
    }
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

pub(crate) fn track_button(app: &App, id: i64, key: &'static str, size: ControlSize) -> Option<El> {
    track_button_in_list(app, id, key, size, None)
}

pub(crate) fn track_button_in_list(
    app: &App,
    id: i64,
    key: &'static str,
    size: ControlSize,
    list: Option<track_edit::TrackList>,
) -> Option<El> {
    let (catalog, _) = app.catalog.as_ref().ok()?;
    if !catalog.music_tracks.iter().any(|track| track.id == id && track.is_local) {
        return None;
    }
    let label = track_edit::settings_label(app.language());
    Some(
        IconButton::new(&TRACK_SETTINGS_ICON)
            .label(label)
            .shortcut(app.commands.label(crate::ui::commands::Action::Info))
            .help(label)
            .control_size(size)
            .on_press(move |app| match list {
                Some(list) => track_edit::open_from_list(app, id, list),
                None => track_edit::open(app, id),
            })
            .build(&app.kit)
            .has_popup(HasPopup::Dialog)
            .key(key),
    )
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

pub(crate) fn track_fields(
    app: &App,
    form: &PlaybackForm,
    title: Option<&str>,
    bpm: Option<f64>,
    version: Option<El>,
    eq_diagnostic: El,
    compact: bool,
) -> El {
    let lang = app.language();
    let kit = &app.dialog_kit();
    let sliders = equalizer_sliders(
        app,
        ["track-eq-bass", "track-eq-mid", "track-eq-treble"],
        form.draft.gains,
        118.0,
        track_edit::eq_diagnostic::edit_band,
    );
    let (equalizer, diagnostic_footer) = if compact {
        (sliders, Some(eq_diagnostic))
    } else {
        (
            row()
                .w_full()
                .gap(16.0)
                .child(sliders.w(258.0))
                .child(col().w(0.0).grow(1.0).min_w(0.0).child(eq_diagnostic))
                .into(),
            None,
        )
    };
    col()
        .w_full()
        .padding(12.0)
        .gap(12.0)
        .children(title.map(|title| {
            text(title).font(kit.ty.body_medium).color(kit.c.text_base).truncate()
        }))
        .children(version)
        .child(ui::copy(lang.tr(
            "These settings are saved for Preview and Broadcast.",
            "Ces réglages sont sauvegardés pour la préécoute et la diffusion.",
            "Estos ajustes se guardan para la preescucha y la difusión.",
        ), kit).wrap())
        .child(track_gain_slider(app, form.draft.gain_db))
        .child(equalizer)
        .child(speed_slider(app, form.draft.speed, bpm, |app, speed| {
            if let Some(form) = &mut app.music.track_form {
                form.playback.draft.speed = speed;
                track_edit::update_preview_audio(app);
            }
        }))
        .child(playback_fields(app, &form.times))
        .children(form.replaces_speed_override.then(|| {
            ui::copy(lang.tr(
                "Saving playback settings replaces any previous speed set for this track in the Broadcast queue.",
                "L’enregistrement des réglages de lecture remplace la vitesse définie pour cette piste dans la file de diffusion.",
                "Al guardar los ajustes de reproducción se sustituye la velocidad anterior de este tema en la cola de difusión.",
            ), kit).w_full().wrap()
        }))
        .child(
            row().child(
                ui::action(lang.tr("Reset", "Réinitialiser", "Restablecer"))
                    .variant(ButtonVariant::Ghost)
                    .disabled(form.draft == TrackAudio::default()
                        && form.times.draft.iter().all(|edit| edit.text == "0")
                        && (!form.replaces_speed_override || form.reset))
                    .on_press(|app: &mut App| {
                        if let Some(form) = &mut app.music.track_form {
                            track_edit::eq_diagnostic::clear(form);
                            form.playback.draft = TrackAudio::default();
                            form.playback.times.draft = std::array::from_fn(|_| TextEdit::new("0"));
                            form.playback.reset = true;
                            track_edit::update_preview_audio(app);
                        }
                    })
                    .build(kit)
                    .key("track-audio-reset"),
            ),
        )
        .children(diagnostic_footer)
}

fn playback_fields(app: &App, times: &PlaybackTimes) -> El {
    let lang = app.language();
    let kit = &app.dialog_kit();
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
                "New duration in seconds",
                "Nouvelle durée en secondes",
                "Nueva duración en segundos",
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
                            &mut app.music.track_form.as_mut().unwrap().playback.times.draft[index]
                        })
                        .build(&field_kit)
                        .key(key),
                )
        }))
}

fn track_gain_slider(app: &App, gain_db: i8) -> El {
    let kit = &app.dialog_kit();
    let label = app.language().tr("Track gain", "Gain du morceau", "Ganancia del tema");
    let value = if gain_db == 0 { "0 dB".to_owned() } else { format!("{gain_db:+} dB") };
    let max = f32::from(MAX_TRACK_GAIN_DB);
    row()
        .w_full()
        .flex_wrap()
        .center_y()
        .gap(8.0)
        .child(text(label).font(kit.ty.ui).color(kit.c.text_muted).w(72.0).wrap())
        .child(
            crate::motion::slider(Slider::new("track-audio-gain", f32::from(gain_db))
                .range(-max..=max)
                .step(1.0)
                .width(118.0)
                .control_size(ControlSize::Mini)
                .label(label)
                .hide_label()
                .value_text(&value)
                .on_change(|app: &mut App, gain, _| {
                    if let Some(form) = &mut app.music.track_form {
                        form.playback.draft.gain_db = gain as i8;
                    }
                })
                .build(kit), kit),
        )
        .hover_group()
        .child(text(value).font(kit.ty.ui).color(kit.c.text_base).group_color(kit.c.text_accent).key("track-audio-gain-value"))
}

pub(crate) fn speed_slider(
    app: &App,
    speed: u8,
    base_bpm: Option<f64>,
    on_change: impl Fn(&mut App, u8) + 'static,
) -> El {
    let kit = &app.dialog_kit();
    let label = app.language().tr("Speed", "Vitesse", "Velocidad");
    let value = ui::track_bpm(base_bpm)
        .zip(ui::playback_bpm(base_bpm, speed))
        .map(|(original, playback)| format!("{original} → {} BPM", ui::format_bpm(playback)))
        .unwrap_or_else(|| format!("{speed} %"));
    row()
        .w_full()
        .flex_wrap()
        .center_y()
        .gap(8.0)
        .child(text(label).font(kit.ty.ui).color(kit.c.text_muted).w(72.0))
        .child(
            crate::motion::slider(Slider::new("track-audio-speed", f32::from(speed))
                .range(f32::from(MIN_SPEED)..=f32::from(MAX_SPEED))
                .step(1.0)
                .width(118.0)
                .control_size(ControlSize::Mini)
                .label(label)
                .hide_label()
                .value_text(&value)
                .on_change(move |app: &mut App, speed, _| on_change(app, speed as u8))
                .build(kit), kit),
        )
        .hover_group()
        .child(
            text(value)
                .font(kit.ty.ui)
                .color(kit.c.text_base)
                .group_color(kit.c.text_accent)
                .key("track-audio-speed-value"),
        )
}

pub(crate) fn equalizer_labels(lang: Language) -> [&'static str; 3] {
    [
        lang.tr("Bass", "Graves", "Graves"),
        lang.tr("Midrange", "Médiums", "Medios"),
        lang.tr("Treble", "Aigus", "Agudos"),
    ]
}

pub(crate) fn equalizer_sliders(
    app: &App,
    keys: [&'static str; 3],
    gains: [i8; 3],
    width: f32,
    on_change: impl Fn(&mut App, usize, i8, bool) + Copy + 'static,
) -> El {
    let kit = &app.dialog_kit();
    let labels = equalizer_labels(app.language());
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
                .flex_wrap()
                .center_y()
                .gap(8.0)
                .child(text(label).font(kit.ty.ui).color(kit.c.text_muted).w(72.0))
                .child(
                    crate::motion::slider(Slider::new(keys[band], f32::from(gain))
                        .range(-max..=max)
                        .step(1.0)
                        .width(width)
                        .control_size(ControlSize::Mini)
                        .label(label)
                        .hide_label()
                        .value_text(&value)
                        .disabled(app.catalog.is_err())
                        .on_change(move |app: &mut App, gain, done| {
                            on_change(app, band, gain as i8, done)
                        })
                        .build(kit), kit),
                )
                .hover_group()
                .child(text(value).font(kit.ty.ui).color(kit.c.text_base).group_color(kit.c.text_accent).w(52.0))
        }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog;
    use rune::{
        a11y::{Action, ActionData},
        Env, Key, KeyEvent, Mods, Runtime,
    };

    #[test]
    fn edits_track_and_tanda_audio_across_tabs_and_restores_it_after_reopening() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("audio.sqlite");
        crate::catalog::seed_user_tracks(&path, &[1, 2]).unwrap();
        let (_, mut settings) = catalog::open(&path).unwrap();
        settings.set_language(Language::French).unwrap();
        settings
            .set_palette(crate::appearance::Palette::read(
                "tabs=#161b30,surface=#faf5ea,text=#161b30,form=#ffffff",
            ))
            .unwrap();
        assert_eq!(settings.track_audio(1).unwrap(), TrackAudio::default());
        settings
            .db
            .execute_batch(
                "BEGIN;
             UPDATE tracks SET is_local = 1 WHERE id IN (1, 2);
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
        let reset = "track-audio-reset";
        let assert_speed_label = |runtime: &Runtime<App>, expected: &str| {
            assert!(runtime.elements().iter().any(|element| {
                element.path.ends_with("/track-audio-speed-value")
                    && element.text.as_deref() == Some(expected)
            }));
        };

        click(&mut runtime, "t-music");
        click(&mut runtime, edit);
        let background = runtime
            .elements()
            .into_iter()
            .find(|element| element.key.as_deref() == Some("music-track-edit-dialog"))
            .unwrap()
            .fill;
        assert_eq!(background, rune::color::hex("#161b30").unwrap());
        let assert_label_visible = |runtime: &Runtime<App>, label: &str| {
            let element = runtime
                .elements()
                .into_iter()
                .find(|element| {
                    element.path.contains("/music-track-edit-dialog/")
                        && element.text.as_deref() == Some(label)
                })
                .unwrap();
            assert!(element.visible[3] >= element.rect[3] - 0.5, "{label}");
            assert!(crate::appearance::contrast(element.text_color.unwrap(), background) >= 4.5);
        };
        assert_label_visible(&runtime, "Titre");
        let (x, y) = runtime.find("music-track-form-scroll").unwrap();
        runtime.wheel(x, y, -1000.0);
        runtime.frame(0.3);
        assert_label_visible(&runtime, "Chanteurs traditionnels");
        assert_label_visible(&runtime, "Tags");
        assert_label_visible(&runtime, "Commentaires");
        let comments = runtime
            .elements()
            .into_iter()
            .find(|element| element.key.as_deref() == Some("music-track-comments"))
            .unwrap();
        assert!(comments.visible[3] >= comments.rect[3] - 0.5);
        runtime.wheel(x, y, 1000.0);
        runtime.frame(0.3);
        click(&mut runtime, "music-track-title");
        runtime.key(KeyEvent {
            key: Key::Command('a'),
            mods: Mods { cmd: true, ..Mods::default() },
        });
        runtime.paste("Réglages de lecture");
        runtime.frame(0.3);
        click(&mut runtime, "track-tab-playback");
        assert_label_visible(&runtime, "Gain du morceau");
        runtime.set_viewport((340.0, 270.0), 1.0);
        runtime.frame(0.3);
        assert!(runtime.find("track-tab-information").is_some());
        assert!(runtime.find("music-track-save").is_some());
        let (x, y) = runtime.find("music-track-playback-scroll").unwrap();
        let ([_, speed_y, _, speed_h], _) = runtime.presented("track-audio-speed-value").unwrap();
        runtime.wheel(x, y, y - (speed_y + speed_h / 2.0));
        runtime.frame(0.3);
        let elements = runtime.elements();
        let rect = |key: &str| {
            elements
                .iter()
                .find(|element| element.path.ends_with(key))
                .unwrap()
                .rect
        };
        let [left, top, width, height] = rect("/music-track-edit-dialog");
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
        assert_label_visible(&runtime, "Nouvelle durée en secondes");
        let start = "track-audio-playback-start";
        let end = "track-audio-playback-end";
        let (start_x, start_y) = runtime.find(start).unwrap();
        let (end_x, end_y) = runtime.find(end).unwrap();
        assert!(start_x < end_x && (start_y - end_y).abs() < 1.0);
        let enter = |runtime: &mut Runtime<App>, key, value: &str| {
            click(runtime, key);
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
        };
        enter(&mut runtime, start, "1,5");
        enter(&mut runtime, end, "1");
        band(&mut runtime, "track-eq-bass", 4.0);
        band(&mut runtime, "track-audio-gain", 6.0);
        assert!(runtime.elements().iter().any(|element| {
            element.path.ends_with("/track-audio-gain-value")
                && element.text.as_deref() == Some("+6 dB")
        }));
        band(&mut runtime, "track-audio-speed", 130.0);
        assert_speed_label(&runtime, "125 BPM → 162 BPM");
        click(&mut runtime, "track-tab-information");
        click(&mut runtime, "music-track-save");
        assert!(runtime.find(end).is_some());
        assert_eq!(settings.track_audio(1).unwrap(), TrackAudio::default());
        let saved_title = || settings.db.query_row(
            "SELECT title FROM tracks WHERE id = 1", [], |row| row.get::<_, String>(0),
        ).unwrap();
        assert_ne!(saved_title(), "Réglages de lecture");
        enter(&mut runtime, end, "42,5");
        click(&mut runtime, "music-track-save");
        assert_eq!(saved_title(), "Réglages de lecture");
        assert!(runtime.find("track-modified").is_some());
        let playback = settings.track_playback(1).unwrap();
        assert_eq!((playback.start_ms, playback.end_ms), (1500, Some(42500)));
        assert_eq!(
            settings.track_audio(1).unwrap(),
            TrackAudio {
                gains: [4, 0, 0],
                speed: 130,
                gain_db: 6,
            }
        );

        click(&mut runtime, "t-tandas");
        assert!(runtime.find("tanda-41/tanda-equalizer").is_none());
        click(&mut runtime, "tanda-41/edit");
        click(&mut runtime, "tanda-tab-information");
        let assert_tanda_field_inset = |runtime: &Runtime<App>, scroll, field| {
            let elements = runtime.elements();
            let rect = |key| {
                elements
                    .iter()
                    .find(|element| element.key.as_deref() == Some(key))
                    .unwrap()
                    .rect
            };
            let [left, top, width, _] = rect(scroll);
            let [x, y, w, _] = rect(field);
            assert!(x > left && x + w < left + width && y > top, "{field}");
        };
        assert_tanda_field_inset(&runtime, "tanda-information-scroll", "tanda-name");
        runtime.set_viewport((340.0, 400.0), 1.0);
        runtime.frame(0.3);
        assert_tanda_field_inset(&runtime, "tanda-information-scroll", "tanda-name");
        let (x, y) = runtime.find("tanda-information-scroll").unwrap();
        runtime.wheel(x, y, -1000.0);
        runtime.frame(0.3);
        let notes = runtime
            .elements()
            .into_iter()
            .find(|element| element.key.as_deref() == Some("tanda-comment"))
            .unwrap();
        assert!(notes.visible[3] >= notes.rect[3] - 0.5);
        runtime.set_viewport((1080.0, 740.0), 1.0);
        runtime.frame(0.3);
        click(&mut runtime, "tanda-tab-equalizer");
        assert!(runtime.find("track-eq-bass").is_none());
        click(&mut runtime, "tanda-equalizer-enabled");
        assert_tanda_field_inset(&runtime, "tanda-equalizer-scroll", "track-eq-bass");
        assert!(runtime.find(start).is_none());
        band(&mut runtime, "track-eq-mid", -3.0);
        assert_eq!(settings.track_audio(1).unwrap().gains, [4, 0, 0]);
        assert_eq!(crate::tandas::read_equalizer(&settings.db, 41).unwrap(), None);
        click(&mut runtime, "tanda-tab-tracks");
        click(&mut runtime, "tanda-save");
        assert_eq!(crate::tandas::read_equalizer(&settings.db, 41).unwrap(), Some([0, -3, 0]));
        click(&mut runtime, "t-cortinas");
        assert!(runtime.find("track-modified").is_none());
        click(&mut runtime, edit);
        click(&mut runtime, "track-tab-playback");
        assert_eq!(
            runtime.state.music.track_form.as_ref().unwrap().playback.audio().gains,
            [0; 3]
        );
        band(&mut runtime, "track-audio-speed", 120.0);
        assert_speed_label(&runtime, "120 %");
        click(&mut runtime, "music-track-edit-dialog/header/close");

        let (catalog, settings) = catalog::open(&path).unwrap();
        assert_eq!(catalog.find_track(1).unwrap().bpm, Some(124.5));
        assert_eq!(
            catalog.find_track(1).unwrap().audio,
            TrackAudio {
                gains: [4, 0, 0],
                speed: 130,
                gain_db: 6,
            }
        );
        assert_eq!(settings.track_audio(2).unwrap(), TrackAudio::default());
        click(&mut runtime, "t-tandas");
        click(&mut runtime, "tanda-41/edit");
        click(&mut runtime, "tanda-tab-equalizer");
        click(&mut runtime, "tanda-equalizer-reset");
        click(&mut runtime, "tanda-cancel");
        assert_eq!(crate::tandas::read_equalizer(&settings.db, 41).unwrap(), Some([0, -3, 0]));
        click(&mut runtime, "tanda-41/edit");
        click(&mut runtime, "tanda-tab-equalizer");
        click(&mut runtime, "tanda-equalizer-reset");
        click(&mut runtime, "tanda-save");
        assert_eq!(crate::tandas::read_equalizer(&settings.db, 41).unwrap(), Some([0; 3]));
        click(&mut runtime, "tanda-41/edit");
        click(&mut runtime, "tanda-tab-equalizer");
        click(&mut runtime, "tanda-equalizer-enabled");
        click(&mut runtime, "tanda-save");
        assert_eq!(crate::tandas::read_equalizer(&settings.db, 41).unwrap(), None);
        assert_eq!(
            settings.track_audio(1).unwrap(),
            TrackAudio {
                gains: [4, 0, 0],
                speed: 130,
                gain_db: 6,
            }
        );
        assert_eq!(settings.track_audio(2).unwrap(), TrackAudio::default());
        let playback = settings.track_playback(1).unwrap();
        assert_eq!((playback.start_ms, playback.end_ms), (1500, Some(42500)));

        click(&mut runtime, "t-music");
        click(&mut runtime, edit);
        click(&mut runtime, "track-tab-playback");
        click(&mut runtime, reset);
        assert_eq!(settings.track_audio(1).unwrap().speed, 130);
        click(&mut runtime, "music-track-save");
        assert_eq!(settings.track_audio(1).unwrap(), TrackAudio::default());
        let playback = settings.track_playback(1).unwrap();
        assert_eq!((playback.start_ms, playback.end_ms), (0, None));
        assert!(runtime.find("track-modified").is_none());
    }
}
