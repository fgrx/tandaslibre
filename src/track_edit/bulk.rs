use super::{
    names_field, optional, parse_bpm, read_names, same_name, settings_panel, update_orchestra_link,
    validate_date, voice_field, Names, SettingsTab, DIALOG_WIDTH, FIELDS_HEIGHT, FIELDS_PADDING,
    WIDE_MENU_WIDTH,
};
use crate::{
    catalog::{self, Settings, Tab, Track, TrackAudio},
    i18n::Language,
    library::{named_id, UNKNOWN_ORCHESTRA},
    music_ui::rating_stars,
    track_audio_ui,
    ui::{self, App},
};
use rune::{col, row, El, ScrollSpec, TextEdit};
use crate::appearance::Role;
use rune_kit::{ButtonVariant, Checkbox, Dialog, SelectAppearance, TextArea, TextInput};
use rusqlite::{params_from_iter, types::Value, Connection, TransactionBehavior};
use std::{collections::HashSet, error::Error};

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Field {
    Orchestra,
    Voice,
    Singers,
    Date,
    Type,
    Genre,
    Bpm,
    Rating,
    Tags,
    Comments,
}

#[derive(Default)]
struct NameChoice {
    choices: Vec<String>,
    selected: Option<usize>,
    draft: Option<TextEdit>,
}

impl NameChoice {
    fn value(&self) -> Option<&str> {
        match &self.draft {
            Some(draft) => optional(draft),
            None => self.selected.map(|index| self.choices[index].trim()),
        }
    }
}

pub(crate) struct BulkForm {
    ids: Vec<i64>,
    cortinas: bool,
    enabled: HashSet<Field>,
    orchestra: NameChoice,
    instrumental: bool,
    singers: Names,
    replace_singers: bool,
    date: TextEdit,
    track_type: NameChoice,
    genre: TextEdit,
    bpm: TextEdit,
    rating: Option<u8>,
    tags: Names,
    replace_tags: bool,
    comments: TextEdit,
    tab: SettingsTab,
    apply_equalizer: bool,
    apply_speed: bool,
    audio: TrackAudio,
    error: Option<String>,
}

impl BulkForm {
    fn read(db: &Connection, ids: Vec<i64>, cortinas: bool) -> rusqlite::Result<Self> {
        let mut orchestras = if cortinas {
            Vec::new()
        } else {
            read_names(db, "orchestras")?
        };
        orchestras.retain(|name| !same_name(name, UNKNOWN_ORCHESTRA));
        let mut singers = Names::new(db, "singers", Vec::new())?;
        singers.retain_singer_names();
        Ok(Self {
            ids,
            cortinas,
            enabled: HashSet::new(),
            orchestra: NameChoice {
                choices: orchestras,
                ..NameChoice::default()
            },
            instrumental: false,
            singers,
            replace_singers: false,
            date: TextEdit::default(),
            track_type: NameChoice {
                choices: read_names(db, "musical_types")?,
                ..NameChoice::default()
            },
            genre: TextEdit::default(),
            bpm: TextEdit::default(),
            rating: None,
            tags: Names::new(db, "tags", Vec::new())?,
            replace_tags: false,
            comments: TextEdit::default(),
            tab: SettingsTab::default(),
            apply_equalizer: false,
            apply_speed: false,
            audio: TrackAudio::default(),
            error: None,
        })
    }

    fn voice_change(&self) -> Option<bool> {
        self.enabled.contains(&Field::Voice).then_some(self.instrumental)
    }

    fn has_changes(&self) -> bool {
        self.apply_equalizer
            || self.apply_speed
            || self.enabled.iter().any(|field| match field {
                Field::Singers => self.replace_singers || self.singers.has_singer_names(),
                Field::Tags => self.replace_tags || has_names(&self.tags),
                _ => true,
            })
    }

    fn save(&self, db: &mut Connection, lang: Language) -> Result<Vec<Track>, Box<dyn Error>> {
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let primary = if self.enabled.contains(&Field::Orchestra) {
            let name = match self.orchestra.value() {
                Some(name) => name,
                None if self.orchestra.draft.is_none() => UNKNOWN_ORCHESTRA,
                None => {
                    return Err(lang
                        .tr(
                            "Enter an orchestra name.",
                            "Saisissez un nom d’orchestre.",
                            "Introduce un nombre de orquesta.",
                        )
                        .into());
                }
            };
            Some(named_id(&tx, "orchestras", name)?)
        } else {
            None
        };
        let mut columns = Vec::new();
        let mut values = Vec::new();
        let voice = self.voice_change();
        let edit_singers = self.enabled.contains(&Field::Singers) && voice != Some(true);
        let add_singers = edit_singers && self.singers.has_singer_names();
        let mut set = |column, value| {
            columns.push(column);
            values.push(value);
        };
        if let Some(primary) = primary {
            set("primary_orchestra_id = ?", Value::from(primary));
        }
        if let Some(instrumental) = voice {
            set("instrumental_override = ?", Value::from(i64::from(instrumental)));
        }
        if self.enabled.contains(&Field::Type) {
            let name = self.track_type.value().ok_or_else(|| {
                lang.tr(
                    "Choose or enter a musical type.",
                    "Choisissez ou saisissez un type musical.",
                    "Elige o introduce un tipo musical.",
                )
            })?;
            set(
                "musical_type_id = ?",
                Value::from(named_id(&tx, "musical_types", name)?),
            );
        }
        if self.enabled.contains(&Field::Date) {
            let date = optional(&self.date);
            validate_date(&tx, date, lang)?;
            set("date = ?", text_value(date));
        }
        if self.enabled.contains(&Field::Bpm) {
            set("bpm = ?", Value::from(parse_bpm(&self.bpm, lang)?));
        }
        if self.enabled.contains(&Field::Rating) {
            set("rating = ?", Value::from(self.rating.map(i64::from)));
        }
        for (field, column, edit) in [
            (Field::Genre, "genre = ?", &self.genre),
            (Field::Comments, "comments = ?", &self.comments),
        ] {
            if self.enabled.contains(&field) {
                set(column, text_value(optional(edit)));
            }
        }
        {
            let mut track = tx.prepare(
                "SELECT primary_orchestra_id, is_cortina FROM tracks
                 WHERE id = ?1 AND is_local = 1",
            )?;
            let mut update = if columns.is_empty() {
                None
            } else {
                Some(tx.prepare(&format!(
                    "UPDATE tracks SET {} WHERE id = ?",
                    columns.join(", ")
                ))?)
            };
            for &id in &self.ids {
                let (previous_primary, is_cortina): (i64, bool) =
                    track.query_row([id], |row| Ok((row.get(0)?, row.get(1)?)))?;
                if primary.is_some() && is_cortina {
                    return Err(lang
                        .tr(
                            "A cortina cannot be assigned a tango orchestra.",
                            "Une cortina ne peut pas être associée à un orchestre de tango.",
                            "No se puede asignar una orquesta de tango a una cortina.",
                        )
                        .into());
                }
                if let Some(update) = &mut update {
                    let id_value = Value::from(id);
                    if update.execute(params_from_iter(values.iter().chain([&id_value])))? == 0 {
                        return Err(rusqlite::Error::QueryReturnedNoRows.into());
                    }
                }
                if let Some(primary) = primary {
                    update_orchestra_link(&tx, id, previous_primary, primary)?;
                }
                if voice == Some(true) || (edit_singers && self.replace_singers) {
                    tx.prepare_cached("DELETE FROM track_singers WHERE track_id = ?1")?
                        .execute([id])?;
                }
                if add_singers {
                    tx.prepare_cached(
                        "UPDATE tracks SET instrumental_override = NULL
                         WHERE id = ?1 AND instrumental_override = 1",
                    )?
                    .execute([id])?;
                    self.singers.add_links(&tx, id, "singers", "track_singers", "track_id", "singer_id")?;
                }
                if self.enabled.contains(&Field::Tags) {
                    if self.replace_tags {
                        self.tags.write(&tx, id, "tags", "track_tags", "track_id", "tag_id")?;
                    } else if has_names(&self.tags) {
                        self.tags.add_links(&tx, id, "tags", "track_tags", "track_id", "tag_id")?;
                    }
                }
                if self.apply_equalizer || self.apply_speed {
                    Settings::write_track_audio(
                        &tx,
                        id,
                        self.apply_equalizer.then_some(self.audio.gains),
                        self.apply_speed.then_some(self.audio.speed),
                        None,
                        None,
                        self.apply_speed,
                    )?;
                }
            }
        }
        let tracks = catalog::read_tracks(&tx, true)?;
        tx.commit()?;
        Ok(tracks)
    }
}

fn text_value(value: Option<&str>) -> Value {
    Value::from(value.map(str::to_owned))
}

fn has_names(names: &Names) -> bool {
    !names.selected.is_empty() || names.draft.as_ref().and_then(optional).is_some()
}

pub(crate) fn label(lang: Language) -> &'static str {
    lang.tr(
        "Edit selected tracks",
        "Modifier les morceaux",
        "Editar los temas seleccionados",
    )
}

pub(crate) fn open(app: &mut App, ids: Vec<i64>) {
    let Ok((_, settings)) = &app.catalog else {
        return;
    };
    if ids.is_empty() {
        return;
    }
    match BulkForm::read(&settings.db, ids, app.active_tab == Tab::Cortinas) {
        Ok(form) => {
            app.open_select = None;
            app.music.bulk_track_form = Some(form);
        }
        Err(error) => app.error = Some((label(app.language()), error.to_string())),
    }
}

fn save(app: &mut App) {
    let lang = app.language();
    let (Some(form), Ok((catalog, settings))) = (&mut app.music.bulk_track_form, &mut app.catalog)
    else {
        return;
    };
    if !form.has_changes() {
        return;
    }
    match form.save(&mut settings.db, lang) {
        Ok(tracks) => {
            let count = form.ids.len();
            catalog.music_tracks = tracks;
            if form.apply_equalizer || form.apply_speed {
                let gains = form.apply_equalizer.then_some(form.audio.gains);
                let speed = form.apply_speed.then_some(form.audio.speed);
                for track in catalog.tracks.iter_mut().filter(|track| form.ids.contains(&track.id)) {
                    if let Some(gains) = gains {
                        track.audio.gains = gains;
                    }
                    if let Some(speed) = speed {
                        track.audio.speed = speed;
                    }
                }
                for &id in &form.ids {
                    app.audio.apply_preview_track_audio(settings, id, gains, None, speed);
                }
                app.audio.broadcast.sync_track_audio(settings, &form.ids, gains, None, form.apply_speed);
            } else {
                app.audio.broadcast.refresh(settings);
            }
            close(app);
            app.music.invalidate();
            app.notify_tracks_saved(count);
        }
        Err(error) => {
            form.tab = SettingsTab::Information;
            form.error = Some(error.to_string());
            app.open_select = None;
        }
    }
}

fn form_mut(app: &mut App) -> &mut BulkForm {
    app.music.bulk_track_form.as_mut().unwrap()
}

fn close(app: &mut App) {
    app.open_select = None;
    app.music.bulk_track_form = None;
}

pub(crate) fn dialog(app: &App, form: &BulkForm, compact: bool, layers: &mut Vec<El>) {
    let kit = &app.dialog_kit();
    let lang = app.language();
    let fields = [
        (
            Field::Orchestra,
            "orchestra",
            lang.tr("Orchestra", "Orchestre", "Orquesta"),
        ),
        (
            Field::Voice,
            "voice",
            lang.tr("Voice", "Voix", "Voz"),
        ),
        (
            Field::Singers,
            "singers",
            lang.tr("Singers", "Chanteurs", "Cantantes"),
        ),
        (Field::Date, "date", lang.tr("Date", "Date", "Fecha")),
        (
            Field::Type,
            "type",
            lang.tr("Musical type", "Type musical", "Tipo musical"),
        ),
        (Field::Genre, "genre", lang.tr("Genre", "Genre", "Género")),
        (Field::Bpm, "bpm", "BPM"),
        (
            Field::Rating,
            "rating",
            lang.tr("Rating", "Note", "Puntuación"),
        ),
        (Field::Tags, "tags", lang.tr("Tags", "Tags", "Etiquetas")),
        (
            Field::Comments,
            "comments",
            lang.tr("Comments", "Commentaires", "Comentarios"),
        ),
    ];
    let mut select_layers = Vec::new();
    let (scroll_key, fields) = if form.tab == SettingsTab::Playback {
        ("music-bulk-playback-scroll", playback_fields(app, form))
    } else {
        let fields = fields
            .into_iter()
            .filter(|(field, _, _)| *field != Field::Orchestra || !form.cortinas)
            .filter(|(field, _, _)| *field != Field::Singers || form.voice_change() != Some(true))
            .map(|(field, key, label)| {
                let enabled = form.enabled.contains(&field);
                col()
                    .gap(4.0)
                    .child(
                        Checkbox::new(enabled)
                            .label(label)
                            .on_toggle(move |app: &mut App| {
                                let form = form_mut(app);
                                if !form.enabled.remove(&field) {
                                    form.enabled.insert(field);
                                }
                                form.error = None;
                                app.open_select = None;
                            })
                            .build(kit)
                            .key(format!("bulk-enable-{key}")),
                    )
                    .children(enabled.then(|| {
                        col()
                            .pl(28.0)
                            .child(editor(app, form, field, label, &mut select_layers))
                    }))
            });
        (
            "music-bulk-form-scroll",
            col().w_full().padding(FIELDS_PADDING).gap(8.0).children(fields),
        )
    };
    let count = form.ids.len();
    let summary = if count == 1 {
        lang.tr("track to edit", "morceau à modifier", "tema para editar")
    } else {
        lang.tr("tracks to edit", "morceaux à modifier", "temas para editar")
    };
    let instruction = match form.tab {
        SettingsTab::Information | SettingsTab::Database | SettingsTab::Lyrics => lang.tr(
            "Only checked fields will change. A blank value clears an optional field.",
            "Seuls les champs cochés seront modifiés. Laissez un champ facultatif vide pour l’effacer.",
            "Solo se modificarán los campos marcados. Deja vacío un campo opcional para borrarlo.",
        ),
        SettingsTab::Playback | SettingsTab::Restoration | SettingsTab::Versions => lang.tr(
            "Checked settings apply to all selected tracks.",
            "Les réglages cochés s’appliquent à toutes les pistes sélectionnées.",
            "Los ajustes marcados se aplican a todos los temas seleccionados.",
        ),
    };
    Dialog::new("music-bulk-edit", label(lang))
        .open(true)
        .width(DIALOG_WIDTH + ui::SECTION_WIDTH)
        .fit()
        .close_label(lang.close())
        .on_close(close)
        .child(
            col()
                .padding(FIELDS_PADDING)
                .gap(4.0)
                .child(ui::copy(&format!("{count} {summary}"), kit).key("bulk-track-count"))
                .child(ui::copy(instruction, kit).wrap()),
        )
        .child(settings_panel(
            app, kit, form.tab, false, compact,
            kit.scroll_bar(
                col()
                    .key(scroll_key)
                    .role("tabpanel")
                    .label(form.tab.label(lang))
                    .w_full()
                    .h(FIELDS_HEIGHT)
                    .shrink()
                    .min_h(0.0)
                    .scroll(ScrollSpec::default())
                    .child(fields),
            ),
            |app, tab| form_mut(app).tab = tab,
        ))
        .child(
            col()
                .padding(12.0)
                .gap(8.0)
                .children(form.error.as_ref().map(|error| ui::copy(error, kit).wrap()))
                .child(
                    row()
                        .justify_end()
                        .gap(8.0)
                        .child(ui::action(lang.cancel()).on_press(close).build(kit).key("music-bulk-cancel"))
                        .child(
                            ui::action(lang.tr("Save", "Enregistrer", "Guardar"))
                                .variant(ButtonVariant::Submit)
                                .disabled(!form.has_changes())
                                .on_press(save)
                                .build(kit)
                                .default_button()
                                .key("music-bulk-save"),
                        ),
                ),
        )
        .build(kit, layers);
    layers.extend(select_layers);
}

fn playback_fields(app: &App, form: &BulkForm) -> El {
    let kit = &app.dialog_kit();
    let lang = app.language();
    col()
        .w_full()
        .padding(FIELDS_PADDING)
        .gap(8.0)
        .child(
            Checkbox::new(form.apply_equalizer)
                .label(lang.tr("Equalizer", "Égaliseur", "Ecualizador"))
                .on_toggle(|app: &mut App| form_mut(app).apply_equalizer ^= true)
                .build(kit)
                .key("bulk-enable-equalizer"),
        )
        .children(form.apply_equalizer.then(|| {
            col().pl(28.0).child(track_audio_ui::equalizer_sliders(
                app,
                ["bulk-eq-bass", "bulk-eq-mid", "bulk-eq-treble"],
                form.audio.gains,
                118.0,
                |app, band, gain, _| form_mut(app).audio.gains[band] = gain,
            ))
        }))
        .child(
            Checkbox::new(form.apply_speed)
                .label(lang.tr("Speed", "Vitesse", "Velocidad"))
                .on_toggle(|app: &mut App| form_mut(app).apply_speed ^= true)
                .build(kit)
                .key("bulk-enable-speed"),
        )
        .children(form.apply_speed.then(|| {
            col().pl(28.0).gap(4.0)
                .child(track_audio_ui::speed_slider(app, form.audio.speed, None, |app, speed| {
                    form_mut(app).audio.speed = speed;
                }))
                .child(ui::copy(lang.tr(
                    "This also replaces speeds set for these tracks in the Broadcast queue.",
                    "Ce réglage remplace aussi les vitesses définies pour ces pistes dans la file de diffusion.",
                    "Este ajuste también sustituye las velocidades de estos temas en la cola de difusión.",
                ), kit).wrap())
        }))
}

fn editor(app: &App, form: &BulkForm, field: Field, label: &str, layers: &mut Vec<El>) -> El {
    let kit = &app.dialog_kit();
    let field_kit = app.field_kit(kit, Role::Form);
    let lang = app.language();
    let input = |key, value: &TextEdit, hint, edit: fn(&mut App) -> &mut TextEdit| {
        TextInput::new(value)
            .label(label)
            .placeholder(hint)
            .width(None)
            .on_edit(edit)
            .build(&field_kit)
            .key(key)
    };
    match field {
        Field::Orchestra => name_choice(
            app,
            "bulk-orchestra",
            label,
            lang.tr(
                "Create new orchestra",
                "Créer un nouvel orchestre",
                "Crear una nueva orquesta",
            ),
            Some(lang.tr("No orchestra", "Aucun orchestre", "Sin orquesta")),
            &form.orchestra,
            |form| &mut form.orchestra,
            layers,
        ),
        Field::Voice => voice_field(
            app,
            "bulk-voice",
            Some(form.instrumental),
            false,
            |app, instrumental| form_mut(app).instrumental = instrumental,
            layers,
        ),
        Field::Singers | Field::Tags => names_editor(app, form, field, layers),
        Field::Date => input(
            "bulk-date",
            &form.date,
            lang.tr("YYYY-MM-DD", "AAAA-MM-JJ", "AAAA-MM-DD"),
            |app| &mut form_mut(app).date,
        ),
        Field::Type => name_choice(
            app,
            "bulk-type",
            label,
            lang.tr(
                "Create new type",
                "Créer un nouveau type",
                "Crear un nuevo tipo",
            ),
            None,
            &form.track_type,
            |form| &mut form.track_type,
            layers,
        ),
        Field::Genre => input("bulk-genre", &form.genre, "", |app| {
            &mut form_mut(app).genre
        }),
        Field::Bpm => input("bulk-bpm", &form.bpm, "", |app| &mut form_mut(app).bpm),
        Field::Rating => col()
            .gap(4.0)
            .child(rating_stars(app, kit, form.rating, |app, rating| {
                form_mut(app).rating = rating
            }))
            .children(
                form.rating
                    .is_none()
                    .then(|| ui::copy(lang.tr("No rating", "Sans note", "Sin puntuación"), kit)),
            )
            .into(),
        Field::Comments => TextArea::new(&form.comments)
            .label(label)
            .rows(3)
            .width(None)
            .on_edit(|app: &mut App| &mut form_mut(app).comments)
            .build(&field_kit)
            .key("bulk-comments"),
    }
}

fn name_choice(
    app: &App,
    key: &'static str,
    label: &str,
    create: &str,
    empty: Option<&str>,
    choice: &NameChoice,
    edit: fn(&mut BulkForm) -> &mut NameChoice,
    layers: &mut Vec<El>,
) -> El {
    let kit = &app.dialog_kit();
    let offset = 1 + usize::from(empty.is_some());
    let options = [create.to_owned()]
        .into_iter()
        .chain(empty.map(str::to_owned))
        .chain(choice.choices.iter().cloned())
        .collect();
    let selected = if choice.draft.is_some() {
        Some(0)
    } else {
        choice
            .selected
            .map(|index| index + offset)
            .or(empty.map(|_| 1))
    };
    let placeholder = app
        .language()
        .tr("Choose a value", "Choisir une valeur", "Elegir un valor");
    let choose = move |app: &mut App, index: usize| {
        let choice = edit(form_mut(app));
        if index == 0 {
            choice.draft.get_or_insert_with(TextEdit::default);
        } else {
            choice.draft = None;
            choice.selected = index.checked_sub(offset);
        }
    };
    let picker = if empty.is_some() {
        ui::search_select(app, key, label, options, selected, placeholder, choose)
            .fill()
            .menu_width(WIDE_MENU_WIDTH - 28.0)
            .build(kit, layers)
    } else {
        ui::select(app, key, label, options, selected, placeholder, choose)
            .appearance(SelectAppearance::Field)
            .fill()
            .menu_width(WIDE_MENU_WIDTH - 28.0)
            .build(kit, layers)
    };
    col()
        .gap(4.0)
        .child(picker)
        .children(choice.draft.as_ref().map(|draft| {
            TextInput::new(draft)
                .label(create)
                .width(None)
                .on_edit(move |app: &mut App| edit(form_mut(app)).draft.as_mut().unwrap())
                .build(&app.field_kit(kit, Role::Form))
                .key(format!("{key}-new"))
        }))
        .into()
}

fn names_editor(app: &App, form: &BulkForm, field: Field, layers: &mut Vec<El>) -> El {
    let lang = app.language();
    let kit = &app.dialog_kit();
    let (key, names, replace, label, create) = if field == Field::Singers {
        (
            "bulk-singers",
            &form.singers,
            form.replace_singers,
            lang.tr(
                "Singers to apply",
                "Chanteurs à appliquer",
                "Cantantes para aplicar",
            ),
            lang.tr(
                "Create new singer",
                "Créer un nouveau chanteur",
                "Crear un nuevo cantante",
            ),
        )
    } else {
        (
            "bulk-tags",
            &form.tags,
            form.replace_tags,
            lang.tr(
                "Tags to apply",
                "Tags à appliquer",
                "Etiquetas para aplicar",
            ),
            lang.tr(
                "Create new tag",
                "Créer un nouveau tag",
                "Crear una nueva etiqueta",
            ),
        )
    };
    let edit: fn(&mut App) -> Option<&mut Names> = if field == Field::Singers {
        |app| Some(&mut form_mut(app).singers)
    } else {
        |app| Some(&mut form_mut(app).tags)
    };
    let replace_label = lang.tr(
        "Replace the existing list",
        "Remplacer la liste existante",
        "Reemplazar la lista existente",
    );
    let hint = if replace {
        lang.tr(
            "An empty list removes all existing values.",
            "Une liste vide supprime toutes les valeurs existantes.",
            "Una lista vacía elimina todos los valores existentes.",
        )
    } else {
        lang.tr(
            "Add to the existing list.",
            "Ajouter à la liste existante.",
            "Añadir a la lista existente.",
        )
    };
    col()
        .gap(4.0)
        .child(
            Checkbox::new(replace)
                .label(replace_label)
                .on_toggle(move |app: &mut App| {
                    let form = form_mut(app);
                    if field == Field::Singers {
                        form.replace_singers = !form.replace_singers;
                    } else {
                        form.replace_tags = !form.replace_tags;
                    }
                })
                .build(kit)
                .key(format!("{key}-replace")),
        )
        .child(ui::copy(hint, kit).wrap())
        .child(names_field(
            app,
            kit,
            key,
            label,
            create,
            names,
            (field == Field::Tags).then_some("bulk-remove-tag"),
            edit,
            layers,
        ))
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adds_to_each_tag_list_and_replaces_singers_only_when_requested() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("music.sqlite");
        crate::catalog::seed_user_tracks(&path, &[1, 2]).unwrap();
        let (_, mut settings) = catalog::open(&path).unwrap();
        let db = &mut settings.db;
        db.execute_batch(
            "UPDATE tracks SET is_local = 1, is_cortina = 1 WHERE id IN (1, 2);
             INSERT INTO tags (id, name) VALUES (10001, 'Tag one'), (10002, 'Tag two');
             INSERT INTO track_tags (track_id, tag_id) VALUES (1, 10001), (2, 10002);",
        )
        .unwrap();
        let singer = named_id(db, "singers", "Bulk test singer").unwrap();
        db.execute(
            "INSERT INTO track_singers (track_id, singer_id) VALUES (1, ?1), (2, ?1)",
            [singer],
        )
        .unwrap();
        let mut form = BulkForm::read(db, vec![1, 2], true).unwrap();
        form.enabled.extend([Field::Tags, Field::Singers]);
        form.tags.add("Bulk test tag".into());
        form.replace_singers = true;
        form.save(db, Language::default()).unwrap();

        let links = db
            .prepare(
                "SELECT tt.track_id, t.name FROM track_tags tt JOIN tags t ON t.id = tt.tag_id
                 WHERE tt.track_id IN (1, 2) AND t.name IN ('Tag one', 'Tag two', 'Bulk test tag')
                 ORDER BY tt.track_id, t.name",
            )
            .unwrap()
            .query_map([], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
            })
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();
        assert_eq!(
            links,
            [
                (1, "Bulk test tag"),
                (1, "Tag one"),
                (2, "Bulk test tag"),
                (2, "Tag two"),
            ]
            .map(|(id, name)| (id, name.to_owned())),
        );
        assert_eq!(
            db.query_row(
                "SELECT count(*) FROM track_singers WHERE track_id IN (1, 2)",
                [],
                |row| row.get::<_, i64>(0),
            )
            .unwrap(),
            0,
        );
    }

    #[test]
    fn instrumental_bulk_edit_clears_credits_and_adding_a_singer_reclassifies() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("music.sqlite");
        crate::catalog::seed_user_tracks(&path, &[1, 2]).unwrap();
        let (_, mut settings) = catalog::open(&path).unwrap();
        let db = &mut settings.db;
        db.execute(
            "UPDATE tracks SET is_local = 1 WHERE id IN (1, 2)",
            [],
        )
        .unwrap();
        let mut form = BulkForm::read(db, vec![1, 2], false).unwrap();
        form.enabled.extend([Field::Voice, Field::Singers]);
        form.instrumental = true;
        form.singers.add("Bulk test singer".into());
        let tracks = form.save(db, Language::default()).unwrap();
        assert_eq!(tracks.len(), 2);
        assert!(tracks.iter().all(Track::is_instrumental));
        assert_eq!(
            db.query_row(
                "SELECT count(*) FROM track_singers WHERE track_id IN (1, 2)",
                [],
                |row| row.get::<_, i64>(0),
            )
            .unwrap(),
            0,
        );

        form.enabled.remove(&Field::Voice);
        let tracks = form.save(db, Language::default()).unwrap();
        assert!(tracks.iter().all(|track| {
            !track.is_instrumental() && track.singers == ["Bulk test singer"]
        }));
    }
}
