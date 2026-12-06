use super::{error_label, TandaEditor, TandaForm};
use crate::{
    appearance::Role,
    catalog::{instrumental_label, Catalog, Track},
    i18n::Language,
    library::UNKNOWN_ORCHESTRA,
    ui::{self, App},
};
use rune::{col, row, El, ScrollSpec, TextEdit};
use rune_kit::{ButtonVariant, Dialog, SelectAppearance, TextInput};
use std::{
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet},
};

const MIN_TRACKS: usize = 3;
const MAX_TRACKS: usize = 10;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Voice<S> {
    Instrumental,
    Singer(S),
}

pub(crate) struct GenerationForm {
    musical_type: Option<String>,
    orchestra: Option<i64>,
    voice: Option<Voice<String>>,
    year: TextEdit,
    count: usize,
}

impl GenerationForm {
    fn year(&self) -> Result<Option<i32>, ()> {
        let text = self.year.text.trim();
        if text.is_empty() {
            return Ok(None);
        }
        let year = text.parse().map_err(|_| ())?;
        if text.len() == 4 && (1000..=9999).contains(&year) {
            Ok(Some(year))
        } else {
            Err(())
        }
    }

    fn candidates<'a>(&'a self, catalog: &'a Catalog) -> impl Iterator<Item = &'a Track> + 'a {
        library_tracks(catalog).filter(move |track| {
            self.musical_type.as_deref() == Some(track.track_type.as_str())
                && self.orchestra == Some(track.primary_orchestra_id)
        })
    }
}

pub(super) fn label(lang: Language) -> &'static str {
    lang.tr("Generate a tanda", "Générer une tanda", "Generar una tanda")
}

pub(super) fn open(app: &mut App) {
    app.music.tanda_create_menu = false;
    app.open_select = None;
    app.music.tanda_generation = Some(GenerationForm {
        musical_type: None,
        orchestra: None,
        voice: None,
        year: TextEdit::default(),
        count: 4,
    });
}

fn close(app: &mut App) {
    app.music.tanda_generation = None;
    app.open_select = None;
}

fn library_tracks(catalog: &Catalog) -> impl Iterator<Item = &Track> {
    catalog
        .music_tracks
        .iter()
        .filter(|track| !track.is_cortina && !track.primary.eq_ignore_ascii_case(UNKNOWN_ORCHESTRA))
}

fn voices(track: &Track) -> impl Iterator<Item = Voice<&str>> {
    track
        .is_instrumental()
        .then_some(Voice::Instrumental)
        .into_iter()
        .chain(
            track
                .singers
                .iter()
                .filter(|singer| !instrumental_label(singer))
                .map(|singer| Voice::Singer(singer.as_str())),
        )
}

fn rating_order(track: &Track) -> (Reverse<Option<u8>>, i64) {
    (Reverse(track.rating), track.id)
}

fn reference_track<'a>(ranked: &[&'a Track], preferred: Voice<&str>) -> &'a Track {
    let has_dates = ranked.iter().any(|track| track.year.is_some());
    let eligible = || {
        ranked
            .iter()
            .copied()
            .filter(|track| !has_dates || track.year.is_some())
    };
    let best_rating = eligible().next().unwrap().rating;
    let minimum_rating = best_rating.map(|rating| rating.min(4));
    let well_rated = || eligible().filter(|track| track.rating >= minimum_rating);
    let matching = well_rated().filter(|track| voices(track).any(|voice| voice == preferred));
    fastrand::choose_multiple(matching, 1)
        .pop()
        .unwrap_or_else(|| fastrand::choose_multiple(well_rated(), 1).pop().unwrap())
}

fn take_tracks<'a>(
    mut candidates: Vec<&'a Track>,
    count: usize,
    preferred: Voice<&str>,
    fallback: &mut Option<Voice<&'a str>>,
    selected: &mut Vec<&'a Track>,
) {
    let matching = candidates.extract_if(.., |track| voices(track).any(|voice| voice == preferred));
    selected.extend(matching.take(count - selected.len()));
    while selected.len() < count && !candidates.is_empty() {
        let mut by_voice = BTreeMap::<_, Vec<_>>::new();
        for &track in &candidates {
            for voice in voices(track) {
                by_voice.entry(voice).or_default().push(track);
            }
        }
        let remaining = count - selected.len();
        let Some((&voice, _)) = by_voice.iter().max_by_key(|(voice, tracks)| {
            (
                fallback.as_ref() == Some(*voice),
                tracks.len().min(remaining),
                Reverse(rating_order(tracks[0])),
            )
        }) else {
            break;
        };
        *fallback = Some(voice);
        let matching =
            candidates.extract_if(.., |track| voices(track).any(|profile| profile == voice));
        selected.extend(matching.take(remaining));
    }
}

fn generate(
    mut candidates: Vec<&Track>,
    count: usize,
    reference_year: Option<i32>,
    preferred: Voice<&str>,
) -> Vec<i64> {
    candidates.sort_by_key(|track| rating_order(track));
    let mut selected = Vec::with_capacity(count);
    let mut fallback = None;
    let period_center = match reference_year {
        Some(year) => Some(year).filter(|year| *year < 1960),
        None => {
            let reference = reference_track(&candidates, preferred);
            candidates.retain(|track| track.id != reference.id);
            selected.push(reference);
            reference.year
        }
    };
    if let Some(year) = period_center {
        let distance = |track: &Track| track.year.map_or(u32::MAX, |date| date.abs_diff(year));
        let (nearby, mut outside): (Vec<_>, Vec<_>) = candidates
            .into_iter()
            .partition(|track| distance(track) <= 2);
        take_tracks(nearby, count, preferred, &mut fallback, &mut selected);
        let remaining = count - selected.len();
        if remaining > 0 {
            // Widen only as far as necessary, keeping all choices at the boundary.
            let mut distances: Vec<_> = outside.iter().map(|track| distance(track)).collect();
            let (_, limit, _) = distances.select_nth_unstable(remaining - 1);
            outside.retain(|track| distance(track) <= *limit);
            take_tracks(outside, count, preferred, &mut fallback, &mut selected);
        }
    } else {
        take_tracks(candidates, count, preferred, &mut fallback, &mut selected);
    }
    selected.sort_by_key(|track| rating_order(track));
    selected[1..].rotate_left(1);
    selected.into_iter().map(|track| track.id).collect()
}

fn submit(app: &mut App, count: usize) {
    let (Some(form), Ok((catalog, settings))) = (&app.music.tanda_generation, &app.catalog) else {
        return;
    };
    let (Ok(year), Some(voice)) = (form.year(), &form.voice) else {
        return;
    };
    let candidates: Vec<_> = form.candidates(catalog).collect();
    if count != form.count.min(candidates.len()) || count < MIN_TRACKS {
        return;
    }
    let preferred = match voice {
        Voice::Instrumental => Voice::Instrumental,
        Voice::Singer(singer) => Voice::Singer(singer.as_str()),
    };
    let tracks = generate(candidates, count, year, preferred);
    match TandaForm::new(&settings.db, tracks, None) {
        Ok(mut draft) => {
            draft.editor = Some(TandaEditor::default());
            draft.suggest_from_selection(catalog);
            close(app);
            app.music.tanda_form = Some(draft);
        }
        Err(error) => app.error = Some((error_label(app.language()), error.to_string())),
    }
}

pub(crate) fn dialog(app: &App, form: &GenerationForm, layers: &mut Vec<El>) {
    let Ok((catalog, _)) = &app.catalog else {
        return;
    };
    let lang = app.language();
    let kit = &app.dialog_kit();
    let field_kit = app.field_kit(kit, Role::Form);
    let mut popups = Vec::new();
    let choose = lang.tr("Choose", "Choisir", "Elegir");
    let types: Vec<_> = library_tracks(catalog)
        .map(|track| track.track_type.clone())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let has_types = !types.is_empty();
    let orchestras: BTreeSet<_> = library_tracks(catalog)
        .filter(|track| form.musical_type.as_deref() == Some(track.track_type.as_str()))
        .map(|track| (track.primary.as_str(), track.primary_orchestra_id))
        .collect();
    let candidates: Vec<_> = form.candidates(catalog).collect();
    let mut profiles = BTreeSet::from([Voice::Instrumental]);
    profiles.extend(candidates.iter().flat_map(|track| voices(track)));
    let profiles: Vec<_> = profiles
        .into_iter()
        .map(|voice| match voice {
            Voice::Instrumental => Voice::Instrumental,
            Voice::Singer(singer) => Voice::Singer(singer.to_owned()),
        })
        .collect();
    let count = candidates.len().min(form.count);

    let mut select_field = |label, select: ui::Select| {
        ui::filter_field(
            kit,
            label,
            select
                .appearance(SelectAppearance::Field)
                .fill()
                .build(kit, &mut popups),
        )
        .w_full()
    };
    let type_label = lang.tr("Type", "Type", "Tipo");
    let type_field = select_field(
        type_label,
        ui::select(
            app,
            "tanda-generation-type",
            type_label,
            types.clone(),
            types
                .iter()
                .position(|name| Some(name) == form.musical_type.as_ref()),
            choose,
            move |app, index| {
                if let Some(form) = &mut app.music.tanda_generation {
                    if form.musical_type.as_ref() != types.get(index) {
                        form.musical_type = types.get(index).cloned();
                        form.orchestra = None;
                        form.voice = None;
                    }
                }
            },
        )
        .disabled(!has_types),
    );
    let orchestra_label = lang.tr("Orchestra", "Orchestre", "Orquesta");
    let orchestra_ids: Vec<_> = orchestras.iter().map(|&(_, id)| id).collect();
    let orchestra_field = select_field(
        orchestra_label,
        ui::select(
            app,
            "tanda-generation-orchestra",
            orchestra_label,
            orchestras
                .iter()
                .map(|&(name, _)| name.to_owned())
                .collect(),
            orchestra_ids
                .iter()
                .position(|&id| Some(id) == form.orchestra),
            choose,
            move |app, index| {
                if let Some(form) = &mut app.music.tanda_generation {
                    if form.orchestra != orchestra_ids.get(index).copied() {
                        form.orchestra = orchestra_ids.get(index).copied();
                        form.voice = None;
                    }
                }
            },
        )
        .disabled(orchestras.is_empty()),
    );
    let voice_label = lang.tr(
        "Voice",
        "Chanteur ou instrumental",
        "Cantante o instrumental",
    );
    let voice_field = select_field(
        voice_label,
        ui::select(
            app,
            "tanda-generation-voice",
            voice_label,
            profiles
                .iter()
                .map(|voice| match voice {
                    Voice::Instrumental => lang
                        .tr("Instrumental", "Instrumental", "Instrumental")
                        .into(),
                    Voice::Singer(singer) => singer.clone(),
                })
                .collect(),
            profiles
                .iter()
                .position(|voice| Some(voice) == form.voice.as_ref()),
            choose,
            move |app, index| {
                if let Some(form) = &mut app.music.tanda_generation {
                    form.voice = profiles.get(index).cloned();
                }
            },
        )
        .disabled(candidates.is_empty()),
    );
    let count_label = lang.tr(
        "Number of tracks",
        "Nombre de morceaux",
        "Cantidad de temas",
    );
    let count_field = select_field(
        count_label,
        ui::select(
            app,
            "tanda-generation-count",
            count_label,
            (MIN_TRACKS..=MAX_TRACKS)
                .map(|count| count.to_string())
                .collect(),
            Some(form.count - MIN_TRACKS),
            choose,
            |app, index| {
                if let Some(form) = &mut app.music.tanda_generation {
                    form.count = MIN_TRACKS + index;
                }
            },
        ),
    );
    let year_label = lang.tr(
        "Reference year (optional)",
        "Année de référence (facultative)",
        "Año de referencia (opcional)",
    );
    let year_field = ui::filter_field(
        kit,
        year_label,
        TextInput::new(&form.year)
            .label(year_label)
            .width(None)
            .on_edit(|app: &mut App| &mut app.music.tanda_generation.as_mut().unwrap().year)
            .build(&field_kit)
            .key("tanda-generation-year"),
    );
    let invalid_year = form.year().is_err();
    let year_error = invalid_year.then(|| {
        ui::copy(
            lang.tr(
                "Enter a four-digit year.",
                "Saisis une année à quatre chiffres.",
                "Introduce un año de cuatro cifras.",
            ),
            kit,
        )
    });
    let availability = if !has_types {
        Some(lang.tr(
            "Add tracks with a known orchestra to your music library to generate a tanda.",
            "Ajoute des morceaux avec un orchestre identifié à ta bibliothèque pour générer une tanda.",
            "Añade temas con una orquesta identificada a la biblioteca para generar una tanda.",
        ).to_owned())
    } else if form.orchestra.is_some() && count < form.count {
        Some(shortage(lang, count))
    } else {
        None
    };
    let action = if (MIN_TRACKS..form.count).contains(&count) {
        match lang {
            Language::English => format!("Generate with {count} tracks"),
            Language::French => format!("Générer avec {count} morceaux"),
            Language::Spanish => format!("Generar con {count} temas"),
        }
    } else {
        label(lang).to_owned()
    };

    Dialog::new("tanda-generation", label(lang))
        .open(true)
        .width(480.0)
        .fit()
        .close_label(lang.close())
        .on_close(close)
        .child(
            col()
                .shrink()
                .min_h(0.0)
                .padding(12.0)
                .gap(16.0)
                .child(
                    kit.scroll_bar(
                        col()
                            .key("tanda-generation-fields")
                            .w_full()
                            .shrink()
                            .min_h(0.0)
                            .scroll(ScrollSpec::default())
                            .child(
                                col()
                                    .w_full()
                                    .gap(12.0)
                                    .child(type_field)
                                    .child(orchestra_field)
                                    .child(voice_field)
                                    .child(count_field)
                                    .child(year_field)
                                    .children(year_error)
                                    .children(availability.map(|message| ui::copy(message, kit))),
                            ),
                    ),
                )
                .child(
                    row()
                        .justify_end()
                        .flex_wrap()
                        .gap(8.0)
                        .child(ui::action(lang.cancel()).on_press(close).build(kit))
                        .child(
                            ui::action(&action)
                                .variant(ButtonVariant::Submit)
                                .disabled(
                                    count < MIN_TRACKS || form.voice.is_none() || invalid_year,
                                )
                                .on_press(move |app| submit(app, count))
                                .build(kit)
                                .key("tanda-generation-submit"),
                        ),
                ),
        )
        .build(kit, layers);
    layers.extend(popups);
}

fn shortage(lang: Language, count: usize) -> String {
    if count < MIN_TRACKS {
        return match lang {
            Language::English => format!("Tracks available: {count}. Choose another type or orchestra to find at least 3 tracks."),
            Language::French => format!("Morceaux disponibles : {count}. Choisis un autre type ou orchestre pour trouver au moins 3 morceaux."),
            Language::Spanish => format!("Temas disponibles: {count}. Elige otro tipo u orquesta para encontrar al menos 3 temas."),
        };
    }
    match lang {
        Language::English => format!("Only {count} tracks match this type and orchestra."),
        Language::French => {
            format!("Seuls {count} morceaux correspondent à ce type et à cet orchestre.")
        }
        Language::Spanish => format!("Solo {count} temas coinciden con este tipo y esta orquesta."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{catalog, tandas};
    use rune::{Env, Key, KeyEvent, Mods, Runtime};

    #[test]
    fn generates_a_shorter_tanda_in_the_editor_and_saves_only_on_confirmation() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("tandas.sqlite");
        std::fs::write(&path, catalog::SHIPPED_DATABASE).unwrap();
        let (_, settings) = catalog::open(&path).unwrap();
        let db = &settings.db;
        db.execute_batch(
            "UPDATE tracks SET is_user_track = 1, is_local = 1
             WHERE id IN (1, 2, 3, 5, 12, 21, 176);
             UPDATE tracks SET is_cortina = 1 WHERE id = 5;
             UPDATE tracks SET rating = CASE id WHEN 3 THEN 5 WHEN 1 THEN 4 WHEN 12 THEN 3 ELSE 2 END
             WHERE id IN (1, 3, 12, 21);",
        )
        .unwrap();
        let mut runtime = rune::App::new(ui::spec())
            .init(move || App::new(catalog::open(&path)))
            .headless_runtime((640.0, 520.0), Env::default());
        runtime.frame(0.0);
        let click = |runtime: &mut Runtime<App>, key: &str| {
            let (x, y) = runtime.find(key).unwrap_or_else(|| panic!("missing {key}"));
            runtime.pointer_move(x, y);
            runtime.pointer_down(x, y);
            runtime.pointer_up(x, y);
            runtime.frame(0.3);
        };
        let choose = |runtime: &mut Runtime<App>, key: &str, value: &str| {
            click(runtime, key);
            let option = runtime
                .elements()
                .into_iter()
                .find(|el| el.role == "option" && el.label.as_deref() == Some(value) && !el.exiting)
                .unwrap_or_else(|| panic!("missing option {value}"));
            click(runtime, &option.path);
        };

        click(&mut runtime, "t-tandas");
        click(&mut runtime, "tandas-create-trigger");
        click(&mut runtime, "tandas-create-automatic");
        choose(&mut runtime, "tanda-generation-type-trigger", "Milonga");
        choose(
            &mut runtime,
            "tanda-generation-orchestra-trigger",
            "Rodolfo BIAGI",
        );
        choose(
            &mut runtime,
            "tanda-generation-voice-trigger",
            "Jorge Ortiz",
        );
        click(&mut runtime, "tanda-generation-submit");
        assert!(runtime.state.music.tanda_form.is_none());

        choose(&mut runtime, "tanda-generation-type-trigger", "Tango");
        choose(
            &mut runtime,
            "tanda-generation-orchestra-trigger",
            "Rodolfo BIAGI",
        );
        choose(
            &mut runtime,
            "tanda-generation-voice-trigger",
            "Instrumental",
        );
        choose(&mut runtime, "tanda-generation-count-trigger", "6");
        assert!(runtime.elements().iter().any(|el| {
            el.path.ends_with("/tanda-generation-submit")
                && el.label.as_deref().is_some_and(|label| label.contains('4'))
        }));
        click(&mut runtime, "tanda-generation-year");
        runtime.key(KeyEvent {
            key: Key::Text("x".to_owned()),
            mods: Mods::default(),
        });
        runtime.frame(0.3);
        click(&mut runtime, "tanda-generation-submit");
        assert!(runtime.state.music.tanda_form.is_none());
        click(&mut runtime, "tanda-generation-year");
        runtime.key(KeyEvent {
            key: Key::Backspace,
            mods: Mods::default(),
        });
        runtime.frame(0.3);
        click(&mut runtime, "tanda-generation-submit");
        let draft = runtime.state.music.tanda_form.as_ref().unwrap();
        assert!(draft.editor.is_some());
        assert_eq!(draft.tracks, [3, 12, 21, 1]);
        assert!(tandas::read(db, None).unwrap().is_empty());
        click(&mut runtime, "tanda-create");
        assert_eq!(tandas::read(db, None).unwrap()[0].tracks, [3, 12, 21, 1]);
    }

    #[test]
    fn prioritizes_the_period_then_the_preferred_voice_and_a_coherent_fallback() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("tandas.sqlite");
        std::fs::write(&path, catalog::SHIPPED_DATABASE).unwrap();
        let (mut catalog, _) = catalog::open(&path).unwrap();
        catalog
            .tracks
            .retain(|track| [1, 3, 9, 12, 19, 21].contains(&track.id));
        for track in &mut catalog.tracks {
            track.rating = Some(match track.id {
                1 => 5,
                19 => 4,
                12 => 3,
                21 => 2,
                _ => 1,
            });
        }
        let tracks = || catalog.tracks.iter().collect();
        assert_eq!(
            generate(tracks(), 3, Some(1940), Voice::Instrumental),
            [12, 3, 21]
        );
        assert_eq!(
            generate(tracks(), 3, Some(1960), Voice::Singer("Hugo Duval")),
            [1, 9, 19]
        );
        for track in &mut catalog.tracks {
            track.year = match track.id {
                19 => Some(1959),
                21 => Some(1962),
                _ => track.year,
            };
        }
        assert_eq!(
            generate(
                catalog.tracks.iter().collect(),
                3,
                None,
                Voice::Singer("Hugo Duval")
            ),
            [1, 21, 19]
        );
    }
}
