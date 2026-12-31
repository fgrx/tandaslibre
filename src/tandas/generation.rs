use super::{
    error_label,
    track_matching::{is_modern, same_era, tempo, TrackProfile},
    TandaEditor, TandaForm,
};
use crate::{
    appearance::Role,
    catalog::{self, search_words, Catalog, Track},
    i18n::Language,
    library::UNKNOWN_ORCHESTRA,
    ui::{self, App},
};
use rune::{col, row, text, El, GrowthSpec, ScrollSpec, TextEdit};
use rune_kit::{ButtonVariant, Dialog, SelectAppearance, TextInput};
use std::{
    borrow::Cow,
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
};

const MIN_TRACKS: usize = 3;
const DEFAULT_TRACKS: usize = 4;
const MAX_TRACKS: usize = 10;
const SEARCH_ROW_HEIGHT: f32 = 48.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum GenerationMode {
    Criteria,
    Track,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Voice<S> {
    Instrumental,
    Singer(S),
    UnknownSinger,
}

pub(crate) struct GenerationForm {
    mode: GenerationMode,
    query: TextEdit,
    track_id: Option<i64>,
    musical_type: Option<String>,
    orchestras: Vec<(i64, String)>,
    orchestra: Option<i64>,
    voice: Option<Voice<String>>,
    year: TextEdit,
    count: usize,
    seed: u64,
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

    fn reference<'a>(&self, catalog: &'a Catalog) -> Option<&'a Track> {
        let id = self.track_id?;
        library_tracks(catalog).find(|track| track.id == id)
    }

    fn candidates<'a>(
        &'a self,
        catalog: &'a Catalog,
        reference: Option<&'a Track>,
    ) -> impl Iterator<Item = &'a Track> + 'a {
        let (musical_type, orchestra) = match self.mode {
            GenerationMode::Criteria => (self.musical_type.as_deref(), self.orchestra),
            GenerationMode::Track => (
                reference.map(|track| track.track_type.as_str()),
                reference.map(|track| track.primary_orchestra_id),
            ),
        };
        library_tracks(catalog).filter(move |track| {
            orchestra.is_some() && musical_type == Some(track.track_type.as_str())
        })
    }

    fn source<'a>(&'a self, reference: Option<&'a Track>) -> Option<Source<'a>> {
        match self.mode {
            GenerationMode::Criteria => {
                let voice = match self.voice.as_ref()? {
                    Voice::Instrumental => Voice::Instrumental,
                    Voice::Singer(singer) => Voice::Singer(singer.as_str()),
                    Voice::UnknownSinger => Voice::UnknownSinger,
                };
                Some(Source::Criteria(self.year().ok()?, voice))
            }
            GenerationMode::Track => reference.map(Source::Track),
        }
    }
}

pub(super) fn label(lang: Language) -> &'static str {
    lang.tr("Generate a tanda", "Générer une tanda", "Generar una tanda")
}

pub(super) fn open(app: &mut App) {
    app.music.tanda_create_menu = false;
    app.open_select = None;
    let Ok((_, settings)) = &app.catalog else { return };
    let orchestras = match crate::reference_data::choices(&settings.db, "orchestras", None) {
        Ok(names) => names,
        Err(error) => {
            app.error = Some((error_label(app.language()), error.to_string()));
            return;
        }
    };
    app.music.tanda_generation = Some(GenerationForm {
        mode: GenerationMode::Criteria,
        query: TextEdit::default(),
        track_id: None,
        musical_type: None,
        orchestras,
        orchestra: None,
        voice: None,
        year: TextEdit::default(),
        count: DEFAULT_TRACKS,
        seed: fastrand::u64(..),
    });
}

fn close(app: &mut App) {
    app.music.tanda_generation = None;
    app.open_select = None;
}

pub(crate) fn eligible(track: &Track) -> bool {
    !track.is_cortina && !track.primary.eq_ignore_ascii_case(UNKNOWN_ORCHESTRA)
}

fn library_tracks(catalog: &Catalog) -> impl Iterator<Item = &Track> {
    catalog.music_tracks.iter().filter(|track| eligible(track))
}

fn voices(track: &Track) -> impl Iterator<Item = Voice<&str>> {
    let uncredited = if track.is_instrumental() {
        Some(Voice::Instrumental)
    } else {
        track.singers.is_empty().then_some(Voice::UnknownSinger)
    };
    uncredited
        .into_iter()
        .chain(
            track
                .singers
                .iter()
                .map(|singer| Voice::Singer(singer.as_str())),
        )
}

fn rating_order(track: &Track) -> (Reverse<Option<u8>>, i64) {
    (Reverse(track.rating), track.id)
}

fn reference_track<'a>(
    ranked: &[&'a Track],
    preferred: impl Fn(&Track) -> bool,
    seed: u64,
) -> &'a Track {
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
    let matching = well_rated().filter(|track| preferred(track));
    let mut rng = fastrand::Rng::with_seed(seed);
    rng.choose_multiple(matching, 1)
        .pop()
        .unwrap_or_else(|| rng.choose_multiple(well_rated(), 1).pop().unwrap())
}

fn take_tracks<'a>(
    mut candidates: Vec<&'a Track>,
    count: usize,
    preferred: impl Fn(&Track) -> bool,
    fallback: &mut Option<Voice<&'a str>>,
    selected: &mut Vec<&'a Track>,
) {
    let matching = candidates.extract_if(.., |track| preferred(track));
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

enum Source<'a> {
    Criteria(Option<i32>, Voice<&'a str>),
    Track(&'a Track),
}

fn take_historical<'a>(
    candidates: Vec<&'a Track>,
    count: usize,
    year: Option<i32>,
    preferred: impl Fn(&Track) -> bool,
    selected: &mut Vec<&'a Track>,
) {
    let mut fallback = None;
    if let Some(year) = year {
        let distance = |track: &Track| track.year.map_or(u32::MAX, |date| date.abs_diff(year));
        let (nearby, mut outside): (Vec<_>, Vec<_>) = candidates
            .into_iter()
            .partition(|track| distance(track) <= 2);
        take_tracks(nearby, count, &preferred, &mut fallback, selected);
        let remaining = count - selected.len();
        if remaining > 0 {
            // Widen only as far as necessary, keeping all choices at the boundary.
            let mut distances: Vec<_> = outside.iter().map(|track| distance(track)).collect();
            let (_, limit, _) = distances.select_nth_unstable(remaining - 1);
            outside.retain(|track| distance(track) <= *limit);
            take_tracks(outside, count, preferred, &mut fallback, selected);
        }
    } else {
        take_tracks(candidates, count, preferred, &mut fallback, selected);
    }
}

fn take_ranked<'a>(
    candidates: impl Iterator<Item = &'a Track>,
    count: usize,
    profile: TrackProfile,
    preferred: impl Fn(&Track) -> bool,
    selected: &mut Vec<&'a Track>,
) {
    let remaining = count - selected.len();
    if remaining == 0 {
        return;
    }
    let mut ranked: Vec<_> = candidates
        .map(|track| (profile.fit(track), preferred(track), track))
        .collect();
    ranked.sort_unstable_by(
        |(left_fit, left_voice, left), (right_fit, right_voice, right)| {
            right_fit
                .compare(left_fit)
                .then_with(|| right_voice.cmp(left_voice))
                .then_with(|| rating_order(left).cmp(&rating_order(right)))
        },
    );
    selected.extend(
        ranked
            .into_iter()
            .take(remaining)
            .map(|(_, _, track)| track),
    );
}

fn generate(
    candidates: Vec<&Track>,
    orchestra: i64,
    count: usize,
    source: Source<'_>,
    seed: u64,
) -> Vec<i64> {
    let (mut same_orchestra, other_orchestras): (Vec<_>, Vec<_>) = candidates
        .into_iter()
        .partition(|track| track.primary_orchestra_id == orchestra);
    if same_orchestra.is_empty() {
        return Vec::new();
    }
    same_orchestra.sort_by_key(|track| rating_order(track));
    let preferred = |track: &Track| match source {
        Source::Criteria(_, voice) => voices(track).any(|profile| profile == voice),
        Source::Track(reference) => {
            voices(track).any(|profile| voices(reference).any(|v| v == profile))
        }
    };
    let (reference, year) = match source {
        Source::Track(track) => (Some(track), track.year),
        Source::Criteria(None, _) => {
            let track = reference_track(&same_orchestra, preferred, seed);
            (Some(track), track.year)
        }
        Source::Criteria(Some(year), _) => (None, Some(year)),
    };
    let bpm = reference.and_then(tempo).or_else(|| {
        let year = year.filter(|&year| is_modern(Some(year)))?;
        same_orchestra
            .iter()
            .filter_map(|&track| Some((track.year?, tempo(track)?, track)))
            .filter(|&(date, _, _)| is_modern(Some(date)))
            .min_by_key(|&(date, _, track)| (date.abs_diff(year), !preferred(track)))
            .map(|(_, bpm, _)| bpm)
    });
    let profile = TrackProfile {
        year,
        instrumental: match source {
            Source::Track(track) => track.is_instrumental(),
            Source::Criteria(_, voice) => voice == Voice::Instrumental,
        },
        bpm,
    };
    let mut selected = Vec::with_capacity(count);
    let same_orchestra_count = count.min(same_orchestra.len());
    if let Some(reference) = reference {
        same_orchestra.retain(|track| track.id != reference.id);
        selected.push(reference);
    }
    if is_modern(year) {
        take_ranked(
            same_orchestra.into_iter(),
            same_orchestra_count,
            profile,
            preferred,
            &mut selected,
        );
    } else {
        take_historical(
            same_orchestra,
            same_orchestra_count,
            year,
            preferred,
            &mut selected,
        );
    }
    take_ranked(
        other_orchestras
            .into_iter()
            .filter(|track| same_era(year, track.year)),
        count,
        profile,
        preferred,
        &mut selected,
    );
    selected.sort_by_key(|track| rating_order(track));
    if selected.len() > 2 {
        selected[1..].rotate_left(1);
    }
    selected.into_iter().map(|track| track.id).collect()
}

fn submit(app: &mut App, tracks: Vec<i64>) {
    if app.music.tanda_generation.is_some() {
        open_draft(app, tracks);
    }
}

fn automatic_reference<'a>(tracks: &mut [&'a Track]) -> Option<&'a Track> {
    // Count the same pools as generate: the orchestra, then other orchestras of the same era.
    let mut by_type = BTreeMap::new();
    let mut by_orchestra = BTreeMap::new();
    let mut by_era = BTreeMap::new();
    let mut by_both = BTreeMap::new();
    for t in tracks.iter() {
        let genre = t.track_type.as_str();
        let orchestra = t.primary_orchestra_id;
        *by_type.entry(genre).or_insert(0usize) += 1;
        *by_orchestra.entry((genre, orchestra)).or_insert(0usize) += 1;
        if t.year.is_some() {
            let era = is_modern(t.year);
            *by_era.entry((genre, era)).or_insert(0usize) += 1;
            *by_both.entry((genre, orchestra, era)).or_insert(0usize) += 1;
        }
    }
    fastrand::shuffle(tracks);
    tracks.iter().copied().max_by_key(|t| {
        let genre = t.track_type.as_str();
        let orchestra = t.primary_orchestra_id;
        let own = by_orchestra[&(genre, orchestra)];
        let total = if t.year.is_some() {
            let era = is_modern(t.year);
            own + by_era[&(genre, era)] - by_both[&(genre, orchestra, era)]
        } else {
            by_type[genre]
        };
        (total.min(DEFAULT_TRACKS), own.min(DEFAULT_TRACKS))
    })
}

pub(crate) fn automatic(app: &mut App, reference: Option<i64>) {
    let Ok((catalog, _)) = &app.catalog else { return };
    let mut tracks: Vec<_> = library_tracks(catalog).collect();
    let selected = if let Some(id) = reference {
        tracks.iter().copied().find(|t| t.id == id)
    } else {
        automatic_reference(&mut tracks)
    };
    let Some(track) = selected else {
        open(app);
        return;
    };
    tracks.retain(|t| t.track_type == track.track_type);
    let ids = generate(
        tracks,
        track.primary_orchestra_id,
        DEFAULT_TRACKS,
        Source::Track(track),
        fastrand::u64(..),
    );
    if ids.len() < MIN_TRACKS {
        let id = track.id;
        open(app);
        if let Some(form) = &mut app.music.tanda_generation {
            form.mode = GenerationMode::Track;
            form.track_id = Some(id);
        }
    } else {
        open_draft(app, ids);
    }
}

fn open_draft(app: &mut App, tracks: Vec<i64>) {
    let Ok((catalog, settings)) = &app.catalog else { return };
    if tracks.len() < MIN_TRACKS {
        return;
    }
    match TandaForm::new(&settings.db, tracks, None) {
        Ok(mut draft) => {
            if app.active_tab == catalog::Tab::Tandas {
                draft.folder = app.music.tanda_folders.selected_folder();
            }
            draft.editor = Some(TandaEditor::default());
            draft.suggest_from_selection(catalog);
            close(app);
            app.music.tanda_form = Some(draft);
        }
        Err(error) => app.error = Some((error_label(app.language()), error.to_string())),
    }
}

fn criteria_fields(
    app: &App,
    form: &GenerationForm,
    catalog: &Catalog,
    candidates: &[&Track],
    popups: &mut Vec<El>,
) -> El {
    let lang = app.language();
    let kit = &app.dialog_kit();
    let field_kit = app.field_kit(kit, Role::Form);
    let choose = lang.tr("Choose", "Choisir", "Elegir");
    let types = library_tracks(catalog)
        .map(|track| track.track_type.clone())
        .collect::<BTreeSet<_>>();
    let types = ui::type_names(types, &form.musical_type);
    let has_types = !types.is_empty();
    let available: BTreeSet<_> = library_tracks(catalog)
        .filter(|track| form.musical_type.as_deref() == Some(track.track_type.as_str()))
        .map(|track| track.primary_orchestra_id)
        .collect();
    let orchestras: Vec<_> = form.orchestras.iter()
        .filter(|(id, _)| available.contains(id))
        .map(|(id, name)| (name.as_str(), *id))
        .collect();
    let mut profiles = BTreeSet::from([Voice::Instrumental]);
    profiles.extend(
        candidates
            .iter()
            .filter(|track| Some(track.primary_orchestra_id) == form.orchestra)
            .flat_map(|track| voices(track)),
    );
    let profiles: Vec<_> = profiles
        .into_iter()
        .map(|voice| match voice {
            Voice::Instrumental => Voice::Instrumental,
            Voice::Singer(singer) => Voice::Singer(singer.to_owned()),
            Voice::UnknownSinger => Voice::UnknownSinger,
        })
        .collect();
    let type_label = lang.tr("Type", "Type", "Tipo");
    let type_field = ui::filter_field(
        kit,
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
        .appearance(SelectAppearance::Field)
        .fill()
        .disabled(!has_types)
        .build(kit, popups),
    );
    let orchestra_label = lang.tr("Orchestra", "Orchestre", "Orquesta");
    let orchestra_ids: Vec<_> = orchestras.iter().map(|&(_, id)| id).collect();
    let orchestra_field = ui::filter_field(
        kit,
        orchestra_label,
        ui::search_select(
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
            lang.tr(
                "Search orchestras",
                "Rechercher un orchestre",
                "Buscar una orquesta",
            ),
            move |app, index| {
                if let Some(form) = &mut app.music.tanda_generation {
                    if form.orchestra != orchestra_ids.get(index).copied() {
                        form.orchestra = orchestra_ids.get(index).copied();
                        form.voice = None;
                    }
                }
            },
        )
        .fill()
        .disabled(orchestras.is_empty())
        .build(kit, popups),
    );
    let voice_label = lang.tr(
        "Voice",
        "Chanteur ou instrumental",
        "Cantante o instrumental",
    );
    let voice_field = ui::filter_field(
        kit,
        voice_label,
        ui::search_select(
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
                    Voice::UnknownSinger => catalog::unknown_singer(lang).into(),
                })
                .collect(),
            profiles
                .iter()
                .position(|voice| Some(voice) == form.voice.as_ref()),
            lang.tr("Search voices", "Rechercher une voix", "Buscar una voz"),
            move |app, index| {
                if let Some(form) = &mut app.music.tanda_generation {
                    form.voice = profiles.get(index).cloned();
                }
            },
        )
        .fill()
        .disabled(candidates.is_empty())
        .build(kit, popups),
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
    let year_error = form.year().is_err().then(|| {
        ui::copy(
            lang.tr(
                "Enter a four-digit year.",
                "Saisis une année à quatre chiffres.",
                "Introduce un año de cuatro cifras.",
            ),
            kit,
        )
    });
    col()
        .w_full()
        .gap(12.0)
        .child(type_field)
        .child(orchestra_field)
        .child(voice_field)
        .child(year_field)
        .children(year_error)
}

fn track_details(track: &Track, lang: Language) -> String {
    let voice = track.singer_credit(lang);
    let mut details = format!("{} · {} · {voice}", track.primary, track.track_type);
    if let Some(year) = track.year {
        details.push_str(&format!(" · {year}"));
    }
    details
}

fn track_fields(
    app: &App,
    form: &GenerationForm,
    catalog: &Catalog,
    reference: Option<&Track>,
) -> El {
    const SEARCH_KEY: &str = "tanda-generation-search";
    const RESULTS_KEY: &str = "tanda-generation-results";
    let lang = app.language();
    let kit = &app.dialog_kit();
    let label = lang.tr(
        "Reference track",
        "Morceau de référence",
        "Tema de referencia",
    );
    let fields = col().w_full().gap(8.0);
    if let Some(track) = reference {
        let background = app.track_scheduled(track).then(|| ui::scheduled_background(kit.c.layer_01));
        let scheduled_kit = background.map(|color| app.surface_kit(color));
        let track_kit = scheduled_kit.as_ref().unwrap_or(kit);
        return fields
            .child(ui::filter_field(
                kit,
                label,
                col()
                    .w_full()
                    .fill(background.unwrap_or(rune::Color::TRANSPARENT))
                    .child(
                        text(track.display_title(lang))
                            .font(kit.ty.body)
                            .color(track_kit.c.text_base)
                            .wrap(),
                    )
                    .child(ui::copy(track_details(track, lang), track_kit)),
            ))
            .child(
                row().child(
                    ui::action(lang.tr("Change track", "Changer de morceau", "Cambiar de tema"))
                        .variant(ButtonVariant::Outline)
                        .on_press_tx(|app: &mut App, tx| {
                            if let Some(form) = &mut app.music.tanda_generation {
                                form.track_id = None;
                                tx.focus(SEARCH_KEY, true);
                            }
                        })
                        .build(kit)
                        .key("tanda-generation-change-track"),
                ),
            );
    }

    let search = TextInput::new(&form.query)
        .label(label)
        .placeholder(lang.tr(
            "Search by title, orchestra or singer",
            "Rechercher par titre, orchestre ou chanteur",
            "Buscar por título, orquesta o cantante",
        ))
        .leading_icon(kit.glyph.search)
        .width(None)
        .on_edit(|app: &mut App| &mut app.music.tanda_generation.as_mut().unwrap().query)
        .on_change(|_: &mut App, tx| tx.scroll_to_instant(RESULTS_KEY, 0.0, 0.0))
        .build(&app.field_kit(kit, Role::Search))
        .key(SEARCH_KEY);
    let fields = fields.child(ui::filter_field(kit, label, search));
    let words = search_words(&form.query.text);
    if words.is_empty() {
        return fields;
    }
    let matches: Vec<_> = catalog
        .music_tracks
        .iter()
        .enumerate()
        .filter(|(_, track)| eligible(track) && track.matches_search(&words))
        .map(|(index, _)| index)
        .collect();
    if matches.is_empty() {
        return fields.child(ui::copy(
            lang.tr(
                "No matching tracks.",
                "Aucun morceau trouvé.",
                "No se encontraron temas.",
            ),
            kit,
        ));
    }
    let matches = Rc::new(matches);
    let keys = matches.clone();
    fields.child(
        kit.scroll_bar(
            col()
                .key(RESULTS_KEY)
                .h(matches.len().min(4) as f32 * SEARCH_ROW_HEIGHT)
                .w_full()
                .scroll(ScrollSpec::default())
                .child(col().w_full().growth(GrowthSpec::default()).virtual_rows(
                    matches.len(),
                    SEARCH_ROW_HEIGHT,
                    move |app: &App, index| {
                        let (catalog, _) = app.catalog.as_ref().unwrap();
                        Cow::Owned(format!(
                            "tanda-generation-track-{}",
                            catalog.music_tracks[keys[index]].id
                        ))
                    },
                    move |app: &App, index| {
                        let (catalog, _) = app.catalog.as_ref().unwrap();
                        track_result(app, &catalog.music_tracks[matches[index]])
                    },
                )),
        ),
    )
}

fn track_result(app: &App, track: &Track) -> El {
    let lang = app.language();
    let id = track.id;
    let title = track.display_title(lang);
    let details = track_details(track, lang);
    let kit = app.dialog_kit();
    let background = app.track_scheduled(track).then(|| ui::scheduled_background(kit.c.layer_01));
    let scheduled_kit = background.map(|color| app.surface_kit(color));
    ui::action(&format!("{title} · {details}"))
        .variant(ButtonVariant::Ghost)
        .label_with(move |font, color| {
            col()
                .w_full()
                .min_w(0.0)
                .child(text(title).font(font).color(color).truncate().w_full())
                .child(text(details).font(font).color(color).truncate().w_full())
        })
        .on_press_tx(move |app: &mut App, tx| {
            if let Some(form) = &mut app.music.tanda_generation {
                form.track_id = Some(id);
                tx.focus("tanda-generation-change-track", true);
            }
        })
        .build(scheduled_kit.as_ref().unwrap_or(&kit))
        .fill(background.unwrap_or(rune::Color::TRANSPARENT))
        .h(SEARCH_ROW_HEIGHT)
        .w_full()
        .justify_start()
}

pub(crate) fn dialog(app: &App, form: &GenerationForm, layers: &mut Vec<El>) {
    let Ok((catalog, _)) = &app.catalog else {
        return;
    };
    let lang = app.language();
    let kit = &app.dialog_kit();
    let reference = form.reference(catalog);
    let candidates: Vec<_> = form.candidates(catalog, reference).collect();
    let orchestra = match form.mode {
        GenerationMode::Criteria => form.orchestra,
        GenerationMode::Track => reference.map(|track| track.primary_orchestra_id),
    };
    let mut popups = Vec::new();
    let mode_controls = row().gap(8.0).flex_wrap().children(
        [
            (
                GenerationMode::Criteria,
                "tanda-generation-mode-criteria",
                lang.tr("By criteria", "Par critères", "Por criterios"),
            ),
            (
                GenerationMode::Track,
                "tanda-generation-mode-track",
                lang.tr(
                    "From a track",
                    "À partir d’un morceau",
                    "A partir de un tema",
                ),
            ),
        ]
        .into_iter()
        .map(|(mode, key, label)| {
            let selected = form.mode == mode;
            ui::action(label)
                .variant(if selected {
                    ButtonVariant::Contrast
                } else {
                    ButtonVariant::Ghost
                })
                .on_press(move |app: &mut App| {
                    if let Some(form) = &mut app.music.tanda_generation {
                        form.mode = mode;
                        app.open_select = None;
                    }
                })
                .build(kit)
                .key(key)
                .checked(selected)
        }),
    );
    let source_fields = match form.mode {
        GenerationMode::Criteria => criteria_fields(app, form, catalog, &candidates, &mut popups),
        GenerationMode::Track => track_fields(app, form, catalog, reference),
    };
    let selection = orchestra
        .zip(form.source(reference))
        .map(|(orchestra, source)| generate(candidates, orchestra, form.count, source, form.seed));
    let source_ready = selection.is_some();
    let tracks = selection.unwrap_or_default();
    let count = tracks.len();
    let count_label = lang.tr(
        "Number of tracks",
        "Nombre de morceaux",
        "Cantidad de temas",
    );
    let count_field = ui::filter_field(
        kit,
        count_label,
        ui::select(
            app,
            "tanda-generation-count",
            count_label,
            (MIN_TRACKS..=MAX_TRACKS)
                .map(|count| count.to_string())
                .collect(),
            Some(form.count - MIN_TRACKS),
            lang.tr("Choose", "Choisir", "Elegir"),
            |app, index| {
                if let Some(form) = &mut app.music.tanda_generation {
                    form.count = MIN_TRACKS + index;
                }
            },
        )
        .appearance(SelectAppearance::Field)
        .fill()
        .build(kit, &mut popups),
    )
    .w_full();
    let availability = if library_tracks(catalog).next().is_none() {
        Some(lang.tr(
            "Add tracks with a known orchestra to your music library to generate a tanda.",
            "Ajoute des morceaux avec un orchestre identifié à ta bibliothèque pour générer une tanda.",
            "Añade temas con una orquesta identificada a la biblioteca para generar una tanda.",
        ).to_owned())
    } else if source_ready && count < form.count {
        Some(shortage(lang, count, form.mode))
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
                .child(mode_controls)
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
                                    .padding(4.0)
                                    .gap(12.0)
                                    .child(source_fields)
                                    .child(count_field)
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
                                .disabled(count < MIN_TRACKS)
                                .on_press(move |app| submit(app, tracks.clone()))
                                .build(kit)
                                .default_button()
                                .key("tanda-generation-submit"),
                        ),
                ),
        )
        .build(kit, layers);
    layers.extend(popups);
}

fn shortage(lang: Language, count: usize, mode: GenerationMode) -> String {
    if count < MIN_TRACKS {
        if mode == GenerationMode::Track {
            return match lang {
                Language::English => format!("Tracks available: {count}. Choose another reference track to find at least 3 tracks."),
                Language::French => format!("Morceaux disponibles : {count}. Choisis un autre morceau de référence pour trouver au moins 3 morceaux."),
                Language::Spanish => format!("Temas disponibles: {count}. Elige otro tema de referencia para encontrar al menos 3 temas."),
            };
        }
        return match lang {
            Language::English => format!("Tracks available: {count}. Choose another type or orchestra to find at least 3 tracks."),
            Language::French => format!("Morceaux disponibles : {count}. Choisis un autre type ou orchestre pour trouver au moins 3 morceaux."),
            Language::Spanish => format!("Temas disponibles: {count}. Elige otro tipo u orquesta para encontrar al menos 3 temas."),
        };
    }
    match lang {
        Language::English => {
            format!("Only {count} tracks of this type are available for this tanda.")
        }
        Language::French => {
            format!("Seuls {count} morceaux de ce type sont disponibles pour cette tanda.")
        }
        Language::Spanish => {
            format!("Solo hay {count} temas de este tipo disponibles para esta tanda.")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{catalog, tandas};
    use rune::{Env, Key, KeyEvent, Mods, Runtime};

    #[test]
    fn automatic_generation_keeps_the_reference_and_excludes_cortinas() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("automatic.sqlite");
        catalog::seed_user_tracks(&path, &[1, 2, 3, 4, 5, 6]).unwrap();
        let (_, settings) = catalog::open(&path).unwrap();
        settings.db.execute_batch(
            "UPDATE tracks SET is_local = 1, is_cortina = (id = 5),
             primary_orchestra_id = (SELECT primary_orchestra_id FROM tracks WHERE id = 1),
             musical_type_id = (SELECT musical_type_id FROM tracks WHERE id = 1),
             rating = CASE WHEN id = 6 THEN 1 ELSE 5 END WHERE id BETWEEN 1 AND 6;"
        ).unwrap();
        let mut app = App::new(catalog::open(&path));
        automatic(&mut app, Some(6));
        let draft = app.music.tanda_form.unwrap();
        assert_eq!(draft.tracks.len(), DEFAULT_TRACKS);
        assert!(draft.tracks.contains(&6));
        assert!(!draft.tracks.contains(&5));
        assert!(draft.editor.is_some());
        assert!(tandas::read(&settings.db, None).unwrap().is_empty());
    }

    #[test]
    fn generates_a_shorter_tanda_in_the_editor_and_saves_only_on_confirmation() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("tandas.sqlite");
        crate::catalog::seed_user_tracks(&path, &[1, 2, 3, 5, 12, 21, 176]).unwrap();
        let (_, settings) = catalog::open(&path).unwrap();
        let db = &settings.db;
        db.execute_batch(
            "UPDATE tracks SET is_local = 1
              WHERE id IN (1, 2, 3, 5, 12, 21, 176);
             UPDATE tracks SET title = 'Carillón' WHERE id = 12;
              UPDATE tracks SET is_cortina = 1 WHERE id = 5;
              UPDATE tracks SET musical_type_id = (SELECT musical_type_id FROM tracks WHERE id = 1),
                  date = '1940-01-01', rating = 1 WHERE id = 176;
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
            if matches!(
                key,
                "tanda-generation-orchestra-trigger" | "tanda-generation-voice-trigger"
            ) {
                runtime.paste(value.split_whitespace().last().unwrap().to_lowercase());
                runtime.frame(0.3);
                assert!(runtime.elements().iter().any(|el| {
                    el.role == "option" && el.label.as_deref() == Some(value) && !el.exiting
                }));
                runtime.key(KeyEvent {
                    key: Key::Enter,
                    mods: Mods::default(),
                });
                runtime.frame(0.3);
                return;
            }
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
                && el.label.as_deref().is_some_and(|label| label.contains('5'))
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
        assert_eq!(draft.tracks, [3, 12, 21, 176, 1]);
        assert!(tandas::read(db, None).unwrap().is_empty());
        click(&mut runtime, "tanda-create");
        assert_eq!(
            tandas::read(db, None).unwrap()[0].tracks,
            [3, 12, 21, 176, 1]
        );

        click(&mut runtime, "tandas-create-trigger");
        click(&mut runtime, "tandas-create-automatic");
        click(&mut runtime, "tanda-generation-mode-track");
        click(&mut runtime, "tanda-generation-submit");
        assert!(runtime.state.music.tanda_form.is_none());
        click(&mut runtime, "tanda-generation-search");
        runtime.key(KeyEvent {
            key: Key::Text("carillon biagi".to_owned()),
            mods: Mods::default(),
        });
        runtime.frame(0.3);
        click(&mut runtime, "tanda-generation-track-12");
        click(&mut runtime, "tanda-generation-change-track");
        assert!(runtime.find("tanda-generation-track-12").is_some());
        click(&mut runtime, "tanda-generation-track-12");
        choose(&mut runtime, "tanda-generation-count-trigger", "3");
        click(&mut runtime, "tanda-generation-submit");
        let draft = runtime.state.music.tanda_form.as_ref().unwrap();
        assert_eq!(draft.tracks, [3, 21, 12]);
        assert_eq!(tandas::read(db, None).unwrap().len(), 1);
    }

    #[test]
    fn prioritizes_the_period_then_the_preferred_voice_and_a_coherent_fallback() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("tandas.sqlite");
        catalog::seed_user_tracks(&path, &[]).unwrap();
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
        let orchestra = catalog.find_track(1).unwrap().primary_orchestra_id;
        assert_eq!(
            generate(
                tracks(),
                orchestra,
                3,
                Source::Criteria(Some(1940), Voice::Instrumental),
                0,
            ),
            [12, 3, 21]
        );
        for track in &mut catalog.tracks {
            track.year = match track.id {
                1 => Some(1959),
                19 => Some(1959),
                21 => Some(1961),
                _ => track.year,
            };
        }
        assert_eq!(
            generate(
                catalog.tracks.iter().collect(),
                orchestra,
                3,
                Source::Criteria(None, Voice::Singer("Hugo Duval")),
                0,
            ),
            [1, 21, 19]
        );
    }

    #[test]
    fn fills_modern_tandas_by_voice_and_tempo_then_widens_the_year_window() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("tandas.sqlite");
        std::fs::write(&path, catalog::SHIPPED_DATABASE).unwrap();
        let (mut catalog, _) = catalog::open(&path).unwrap();
        let fixtures = [
            (1, 1, 2008, Some(120.0), Some("Alice")),
            (2, 1, 2008, None, Some("Alice")),
            (3, 2, 1998, Some(130.0), Some("Bruno")),
            (4, 2, 2018, Some(125.0), Some("Camille")),
            (5, 2, 2008, Some(121.0), None),
            (6, 2, 2020, Some(120.0), Some("Camille")),
            (7, 2, 1959, Some(120.0), Some("Bruno")),
        ];
        let tracks = &mut catalog.tracks[..fixtures.len()];
        for (track, (id, orchestra, year, bpm, singer)) in tracks.iter_mut().zip(fixtures) {
            track.id = id;
            track.primary_orchestra_id = orchestra;
            track.year = Some(year);
            track.bpm = bpm;
            track.singers = singer.into_iter().map(str::to_owned).collect();
            track.instrumental = singer.is_none();
        }
        let selection = |count, source| {
            generate(tracks.iter().collect(), 1, count, source, 0)
                .into_iter()
                .collect::<BTreeSet<_>>()
        };
        let reference = &tracks[0];
        assert_eq!(
            selection(3, Source::Track(reference)),
            BTreeSet::from([1, 2, 4]),
        );
        assert_eq!(
            selection(4, Source::Criteria(Some(2008), Voice::Singer("Alice"))),
            BTreeSet::from([1, 2, 3, 4]),
        );
        assert_eq!(
            selection(6, Source::Track(reference)),
            BTreeSet::from([1, 2, 3, 4, 5, 6]),
        );
        assert_eq!(selection(7, Source::Track(reference)).len(), 6);
    }
}
