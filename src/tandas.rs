use crate::{
    audio_ui::{PreviewSource, PreviewTrack},
    broadcast::{BroadcastTanda, Entry, QueueTarget},
    catalog::{self, instrumental_label, Catalog, PlaybackMode, Settings, Tab, Track},
    i18n::Language,
    music_ui::{self, ADD_ICON, DUPLICATE_ICON, EDIT_ICON, INFO_ICON, TRASH_ICON},
    playlists,
    track_audio_ui,
    track_color::{self, TrackColor},
    track_edit::{self, Names},
    ui::{self, App},
};
use rune::{
    col, el, icon, row, text, Align, Color, Cursor, Cx, Drag, El, GrowthSpec, HasPopup, Icon, Key, Live,
    Phase, Pick, ScrollSpec, TextEdit, TextStyle, Tx,
};
use rune_kit::{
    ButtonVariant, Checkbox, ControlSize, Dialog, IconButtonVariant, Menu, MenuItem, Placement,
    ScrollBar, ScrollBarStyle, SelectAppearance, TextArea, TextInput,
};
use crate::appearance::{IconButton, Role};
use rusqlite::{params, Connection};
use crate::history::Action;
use std::{
    borrow::Cow,
    cmp::Reverse,
    collections::{BTreeSet, HashMap, HashSet},
    error::Error,
    rc::Rc,
};

pub(crate) mod folders;
mod generation;
mod track_matching;
mod inspiration;
pub(crate) use generation::{
    automatic as generate_automatic, dialog as generation_dialog,
    eligible as generation_eligible, GenerationForm,
};

const EDIT_TRACKS: &str = "tanda-edit-tracks";
const SEARCH_RESULTS: &str = "tanda-search-results";
pub(crate) const TANDAS_SCROLL: &str = "tandas-scroll";
const TRACK_HEIGHT: f32 = 52.0;
const SEARCH_HEIGHT: f32 = 52.0;
const CARD_ROW_ESTIMATE: f32 = 240.0;
const EDIT_WIDTH: f32 = 960.0;
const EDIT_HEIGHT: f32 = 600.0;
const TRACKS_ICON: Icon = Icon::svg(
    "tanda-tracks",
    r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round">
        <path d="M4 5h16M4 10h16M4 15h8m4 0v5l4-2.5z"/>
    </svg>"#,
);

#[derive(Clone, PartialEq)]
pub(crate) struct Tanda {
    id: i64,
    pub(crate) title: Option<String>,
    orchestra: Option<String>,
    orchestra_id: Option<i64>,
    orchestra_rank: Option<i64>,
    orchestra_modern: bool,
    musical_type: String,
    type_id: i64,
    comment: Option<String>,
    pub(crate) created_at: Option<String>,
    pub(crate) rating: Option<u8>,
    equalizer: Option<[i8; 3]>,
    pub(crate) tags: Vec<String>,
    tracks: Vec<i64>,
}

impl Tanda {
    pub(crate) fn ball_source(&self) -> (i64, &[i64], Option<[i8; 3]>) {
        (self.id, &self.tracks, self.equalizer)
    }
    pub(crate) fn membership_label(&self, lang: Language) -> String {
        let title = self.title.as_deref().filter(|s| !s.trim().is_empty())
            .map(str::to_owned).unwrap_or_else(|| format!("{} #{}", untitled(lang), self.id));
        std::iter::once(title.as_str())
            .chain(self.orchestra.as_deref())
            .chain([self.musical_type.as_str()])
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>().join(" · ")
    }

    pub(crate) fn command_item(&self, lang: Language) -> (i64, String, String) {
        let label = self.title.as_deref().unwrap_or_else(|| untitled(lang));
        let name = format!("{label} · {} · {}", self.orchestra.as_deref().unwrap_or(""), self.musical_type);
        let search = catalog::search_words(&format!("{name} {}", self.tags.join(" "))).join(" ");
        (self.id, name, search)
    }

    pub(crate) fn id(&self) -> i64 { self.id }
    pub(crate) fn tracks(&self) -> &[i64] { &self.tracks }
    pub(crate) fn orchestra(&self) -> Option<&str> { self.orchestra.as_deref() }
    pub(crate) fn musical_type(&self) -> &str { &self.musical_type }

    pub(crate) fn palette_details(&self, app: &App, db: &Catalog, kit: &rune_kit::Kit, panel: El) -> El {
        let lang = app.language();
        let id = self.id;
        let title = self.title.as_deref().unwrap_or_else(|| untitled(lang));
        let duration = app.audio.tanda_duration(self.tracks.iter().map(|&id| db.find_track(id)));
        let meta = self.orchestra.iter().chain([&self.musical_type])
            .filter(|s| !s.is_empty())
            .cloned()
            .chain(duration.map(|d| crate::audio_ui::duration_label(Some(d))))
            .collect::<Vec<_>>().join(" · ");
        panel
            .child(text(title).font(TextStyle::new(17., 620.)).color(kit.c.text_base).wrap())
            .children((!meta.is_empty()).then(|| ui::copy(meta, kit)))
            .child(music_ui::rating_stars(app, kit, self.rating, move |app, rating| {
                rate_tanda(app, id, rating);
            }))
            .children((!self.tags.is_empty()).then(|| ui::copy(self.tags.join(" · "), kit)))
            .children((self.created_at.is_some() || self.comment.is_some()).then(|| {
                card_details(lang, kit, self).key("command-tanda-info")
            }))
    }

    fn is_instrumental<'a>(&self, track_by_id: &impl Fn(i64) -> Option<&'a Track>) -> bool {
        self.tags.iter().any(|tag| instrumental_label(tag))
            || self.title.as_deref().is_some_and(|title| {
                title
                    .split(|c: char| !c.is_alphabetic())
                    .any(instrumental_label)
            })
            || self
                .comment
                .as_deref()
                .is_some_and(|comment| comment.lines().any(instrumental_label))
            || self.has_only_instrumental_tracks(track_by_id)
    }

    fn has_only_instrumental_tracks<'a>(
        &self,
        track_by_id: &impl Fn(i64) -> Option<&'a Track>,
    ) -> bool {
        !self.tracks.is_empty()
            && self
                .tracks
                .iter()
                .all(|&id| track_by_id(id).is_some_and(Track::is_instrumental))
    }
}

pub(crate) fn show_result(app: &mut App, id: i64, tx: &mut rune::Tx) {
    app.select_tab(Tab::Tandas);
    let Some(tanda) = app.music.tandas.iter().find(|t| t.id == id) else { return };
    let title = tanda.title.as_ref().or(tanda.orchestra.as_ref()).unwrap_or(&tanda.musical_type);
    app.music.tanda_filters = TandaFilters { query: TextEdit::new(title), ..Default::default() };
    app.music.smart.clear(Tab::Tandas);
    app.music.tanda_folders.show_created(None);
    app.commands.tanda = Some(id);
    tx.scroll_center(format!("tanda-{id}"));
}

pub(crate) fn track_order(app: &App, tanda: Option<i64>) -> Option<&[i64]> {
    match tanda {
        Some(id) => app.music.tandas.iter()
            .find(|tanda| tanda.id == id)
            .map(|tanda| tanda.tracks.as_slice()),
        None => app.music.tanda_form.as_ref().map(|form| form.tracks.as_slice()),
    }
}

#[derive(Default)]
enum OrchestraFilter {
    Instrumental,
    #[default]
    All,
    Named(String),
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum TandaSort {
    #[default]
    NewestFirst,
    OldestFirst,
    Orchestra,
    FolderAddition,
}

impl TandaSort {
    const OPTIONS: [Self; 4] = [
        Self::NewestFirst,
        Self::OldestFirst,
        Self::Orchestra,
        Self::FolderAddition,
    ];

    fn for_scope(self, in_folder: bool) -> Self {
        if !in_folder && self == Self::FolderAddition {
            Self::default()
        } else {
            self
        }
    }

    fn label(self, lang: Language) -> &'static str {
        match self {
            Self::NewestFirst => lang.tr(
                "Newest first",
                "Plus récentes d’abord",
                "Más recientes primero",
            ),
            Self::OldestFirst => lang.tr(
                "Oldest first",
                "Plus anciennes d’abord",
                "Más antiguas primero",
            ),
            Self::Orchestra => lang.tr("By orchestra", "Par orchestre", "Por orquesta"),
            Self::FolderAddition => lang.tr(
                "By order added",
                "Par ordre d’ajout",
                "Por orden de adición",
            ),
        }
    }

    fn sort(self, matches: &mut [usize], tandas: &[Tanda], folders: &folders::State) {
        match self {
            Self::NewestFirst => matches.sort_by_key(|&index| {
                let tanda = &tandas[index];
                Reverse((tanda.created_at.as_deref(), tanda.id))
            }),
            Self::OldestFirst => matches.sort_by_key(|&index| {
                let tanda = &tandas[index];
                let date = tanda.created_at.as_deref();
                (date.is_none(), date, tanda.id)
            }),
            Self::Orchestra => matches.sort_by_key(|&index| {
                let tanda = &tandas[index];
                (
                    tanda.orchestra_rank.unwrap_or(i64::MAX),
                    tanda.orchestra.as_deref(),
                )
            }),
            Self::FolderAddition => matches.sort_by_key(|&index| {
                folders.addition_order(tandas[index].id).unwrap_or(i64::MAX)
            }),
        }
    }
}

#[derive(Default)]
pub(crate) struct TandaFilters {
    query: TextEdit,
    advanced: bool,
    orchestra: OrchestraFilter,
    instrumentals: bool,
    musical_type: Option<String>,
    tag: Option<String>,
    stars: Option<u8>,
    sort: TandaSort,
}

impl TandaFilters {
    fn is_constrained(&self) -> bool {
        !matches!(self.orchestra, OrchestraFilter::All)
            || self.instrumentals
            || self.musical_type.is_some()
            || self.tag.is_some()
            || self.stars.is_some()
    }

    fn matches_filters<'a>(
        &self,
        tanda: &Tanda,
        track_by_id: &impl Fn(i64) -> Option<&'a Track>,
    ) -> bool {
        let orchestra_matches = match &self.orchestra {
            OrchestraFilter::Instrumental => tanda.is_instrumental(track_by_id),
            OrchestraFilter::All => true,
            OrchestraFilter::Named(name) => tanda.orchestra.as_ref() == Some(name),
        };
        orchestra_matches
            && self
                .musical_type
                .as_ref()
                .is_none_or(|ty| ty == &tanda.musical_type)
            && self.tag.as_ref().is_none_or(|tag| tanda.tags.contains(tag))
            && self
                .stars
                .is_none_or(|stars| stars == tanda.rating.unwrap_or(0))
            && (!self.instrumentals || tanda.has_only_instrumental_tracks(track_by_id))
    }
}

fn matches_query<'a>(
    tanda: &Tanda,
    words: &[String],
    track_by_id: &impl Fn(i64) -> Option<&'a Track>,
) -> bool {
    if words.is_empty() {
        return true;
    }
    let title = tanda.title.as_deref().map(catalog::key);
    let metadata = tanda
        .orchestra
        .iter()
        .chain([&tanda.musical_type])
        .chain(&tanda.comment)
        .chain(&tanda.tags)
        .map(|value| catalog::key(value))
        .collect::<Vec<_>>();
    words.iter().all(|word| {
        if title.as_ref().is_some_and(|title| title.contains(word)) {
            return true;
        }
        if catalog::instrumental_search_word(word) {
            return tanda.has_only_instrumental_tracks(track_by_id);
        }
        metadata.iter().any(|value| value.contains(word))
            || tanda
                .tracks
                .iter()
                .filter_map(|&id| track_by_id(id))
                .any(|track| track.search.contains(word))
    })
}

pub(crate) struct TandaForm {
    tracks: Vec<i64>,
    folder: Option<i64>,
    broadcast_entries: Option<Vec<Entry>>,
    name: TextEdit,
    orchestras: Vec<(i64, String)>,
    types: Vec<(i64, String)>,
    orchestra: Option<usize>,
    musical_type: Option<usize>,
    comment: TextEdit,
    rating: Option<u8>,
    tags: Names,
    original: Option<Tanda>,
    editor: Option<TandaEditor>,
    similar: Option<SimilarTanda>,
}

enum TandaAction {
    AddTracks(Vec<i64>),
    Broadcast(QueueTarget, &'static str),
}

pub(crate) struct TandaPicker {
    automatic: bool,
    action: TandaAction,
    query: TextEdit,
    selected: Option<i64>,
}

#[derive(Default)]
struct TandaEditor {
    tab: EditTab,
    query: TextEdit,
    search_type: Option<String>,
    search_orchestra: Option<String>,
    search_tag: Option<String>,
    search_instrumentals: bool,
    search_filter_revision: u64,
    preview_rows: std::cell::RefCell<Vec<PreviewRow>>,
    draft_range: Option<(usize, usize)>,
    inspiration_limits: inspiration::Limits,
    viewport: ui::DragViewport,
    drag: Option<TrackDrag>,
    custom_title: bool,
    custom_type: bool,
    custom_orchestra: bool,
    confirm_delete: bool,
    track_color: Option<Option<TrackColor>>,
    use_equalizer: bool,
    gains: [i8; 3],
}

impl TandaEditor {
    fn equalizer(&self) -> Option<[i8; 3]> {
        self.use_equalizer.then_some(self.gains)
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum EditTab {
    #[default]
    Tracks,
    Details,
    Inspiration,
    Equalizer,
}

impl EditTab {
    fn label(self, lang: Language) -> &'static str {
        match self {
            Self::Tracks => lang.tr("Tracks", "Morceaux", "Temas"),
            Self::Inspiration => lang.tr("Inspiration", "Inspiration", "Inspiración"),
            Self::Details => lang.tr("Information", "Informations", "Información"),
            Self::Equalizer => lang.tr("Equalizer", "Égaliseur", "Ecualizador"),
        }
    }
}

struct TrackDrag {
    from: usize,
    target: Option<(usize, bool)>,
}

impl TrackDrag {
    fn destination(&self, anchor: usize, after: bool) -> usize {
        reordered_index(self.from, anchor, after)
    }
}

pub(crate) struct CardTrackDrag {
    tanda: i64,
    from: usize,
    track: i64,
    target: Option<CardTrackTarget>,
}

pub(crate) struct CardDeletion {
    tanda: i64,
    folder: Option<i64>,
}

pub(crate) struct CardTrackRemoval {
    tanda: i64,
    index: usize,
    tracks: Vec<i64>,
}

pub(crate) struct CardTrackTarget {
    tanda: i64,
    anchor: usize,
    after: bool,
}

struct TandaCardHit(i64);

struct CardTrackHandle {
    index: usize,
    track: i64,
}

struct CardTrackHit {
    index: usize,
    rect: Live<[f32; 4]>,
}

pub(crate) fn create_label(lang: Language) -> &'static str {
    lang.tr("Create a tanda", "Créer une tanda", "Crear una tanda")
}

pub(crate) fn add_track_label(lang: Language) -> &'static str {
    lang.tr(
        "Add to an existing tanda",
        "Ajouter à une tanda existante",
        "Añadir a una tanda existente",
    )
}

fn error_label(lang: Language) -> &'static str {
    lang.tr(
        "Could not create the tanda",
        "Impossible de créer la tanda",
        "No se pudo crear la tanda",
    )
}

enum CreateSource {
    Menu,
    Broadcast(BroadcastTanda),
}

pub(crate) fn new_empty(app: &mut App) {
    app.music.tanda_create_menu = false;
    open_create(app, Vec::new(), CreateSource::Menu);
}

pub(crate) fn open(app: &mut App, tracks: Vec<i64>) {
    if !tracks.is_empty() {
        open_create(app, tracks, CreateSource::Menu);
    }
}

pub(crate) fn open_add_track(app: &mut App, track: i64) {
    open_add_tracks(app, vec![track]);
}

pub(crate) fn open_add_tracks(app: &mut App, tracks: Vec<i64>) {
    if !tracks.is_empty() {
        open_picker(app, TandaAction::AddTracks(tracks));
    }
}

pub(crate) fn pick_for_broadcast(app: &mut App, target: QueueTarget, title: &'static str, tx: &mut rune::Tx) {
    open_picker(app, TandaAction::Broadcast(target, title));
    tx.focus("tanda-add-search", true);
}

fn open_picker(app: &mut App, action: TandaAction) {
    crate::ball::suggestion::reset(app);
    load(app);
    app.music.add_to_tanda = Some(TandaPicker {
        automatic: false,
        action,
        query: TextEdit::default(),
        selected: None,
    });
}

pub(crate) fn open_broadcast(app: &mut App, tanda: BroadcastTanda) {
    if tanda.entries.is_empty() {
        return;
    }
    open_create(
        app,
        tanda.entries.iter().map(|entry| entry.track).collect(),
        CreateSource::Broadcast(tanda),
    );
}

fn open_create(app: &mut App, tracks: Vec<i64>, source: CreateSource) {
    if app.active_tab != Tab::Tandas {
        folders::load(app);
    }
    let Ok((catalog, settings)) = &app.catalog else {
        return;
    };
    match TandaForm::new(&settings.db, tracks, None) {
        Ok(mut form) => {
            if app.active_tab == Tab::Tandas {
                form.folder = app.music.tanda_folders.selected_folder();
            }
            if let CreateSource::Broadcast(tanda) = source {
                form.name = TextEdit::new(&tanda.title);
                form.orchestra = form.orchestras.iter().position(|(id, _)| *id == tanda.orchestra);
                form.musical_type = form.types.iter().position(|(id, _)| *id == tanda.musical_type);
                form.broadcast_entries = Some(tanda.entries);
            } else if form.tracks.is_empty() {
                form.editor = Some(TandaEditor::default());
            } else if form.tracks.len() > 1 || app.active_tab == Tab::Music {
                form.suggest_from_selection(catalog);
            }
            app.music.tanda_form = Some(form);
        }
        Err(error) => app.error = Some((error_label(app.language()), error.to_string())),
    }
    app.open_select = None;
}

impl TandaForm {
    fn can_create(&self) -> bool {
        !self.tracks.is_empty()
            && !self.name.text.trim().is_empty()
            && self.orchestra.is_some()
            && self.musical_type.is_some()
    }

    fn has_pending_edits(&self, original: &Tanda) -> bool {
        self.name.text.trim() != original.title.as_deref().unwrap_or("").trim()
            || self.comment.text.trim() != original.comment.as_deref().unwrap_or("").trim()
            || self.orchestra.map(|index| self.orchestras[index].0) != original.orchestra_id
            || self.musical_type.map(|index| self.types[index].0) != Some(original.type_id)
            || self.rating != original.rating
            || self.tags.has_changes(&original.tags)
            || self
                .editor
                .as_ref()
                .is_some_and(|edit| {
                    edit.track_color.is_some() || edit.equalizer() != original.equalizer
                })
    }

    fn suggest_from_selection(&mut self, catalog: &Catalog) {
        let tracks_by_id: HashMap<_, _> = catalog
            .music_tracks
            .iter()
            .map(|track| (track.id, track))
            .collect();
        let suggestion = suggest(
            self.tracks
                .iter()
                .filter_map(|id| tracks_by_id.get(id).copied()),
            &type_ids(&self.types),
        );
        let editor = self.editor.as_ref();
        if !editor.is_some_and(|editor| editor.custom_type) {
            self.musical_type = self
                .types
                .iter()
                .position(|(id, _)| Some(*id) == suggestion.musical_type);
        }
        if !editor.is_some_and(|editor| editor.custom_orchestra) {
            self.orchestra = self
                .orchestras
                .iter()
                .position(|(id, _)| Some(*id) == suggestion.orchestra);
        }
        if !editor.is_some_and(|editor| editor.custom_title) {
            self.name = TextEdit::new(suggestion.title);
        }
    }

    fn new(db: &Connection, tracks: Vec<i64>, original: Option<Tanda>) -> rusqlite::Result<Self> {
        let orchestras = crate::reference_data::choices(db, "orchestras", None)?;
        let types = crate::reference_data::choices(db, "musical_types", None)?;
        let orchestra = original.as_ref().and_then(|tanda| {
            orchestras
                .iter()
                .position(|(id, _)| Some(*id) == tanda.orchestra_id)
        });
        let musical_type = original
            .as_ref()
            .and_then(|tanda| types.iter().position(|(id, _)| *id == tanda.type_id));
        Ok(Self {
            tracks,
            folder: None,
            broadcast_entries: None,
            name: TextEdit::new(
                original
                    .as_ref()
                    .and_then(|t| t.title.as_deref())
                    .unwrap_or(""),
            ),
            orchestras,
            types,
            orchestra,
            musical_type,
            rating: original.as_ref().and_then(|tanda| tanda.rating),
            comment: TextEdit::new(
                original
                    .as_ref()
                    .and_then(|t| t.comment.as_deref())
                    .unwrap_or(""),
            ),
            tags: Names::new(
                db,
                "tags",
                original
                    .as_ref()
                    .map(|t| t.tags.clone())
                    .unwrap_or_default(),
            )?,
            editor: original.as_ref().map(|tanda| TandaEditor {
                use_equalizer: tanda.equalizer.is_some(),
                gains: tanda.equalizer.unwrap_or_default(),
                ..TandaEditor::default()
            }),
            original,
            similar: None,
        })
    }
}

fn refresh_draft_suggestion(app: &mut App) {
    if let (Some(form), Ok((catalog, _))) = (&mut app.music.tanda_form, &app.catalog) {
        if form.original.is_none() && form.editor.is_some() {
            form.suggest_from_selection(catalog);
        }
    }
}

struct Suggestion {
    title: String,
    orchestra: Option<i64>,
    musical_type: Option<i64>,
}

fn type_ids(types: &[(i64, String)]) -> HashMap<&str, i64> {
    types.iter().map(|(id, name)| (name.as_str(), *id)).collect()
}

fn suggest<'a>(
    selected: impl Iterator<Item = &'a Track> + Clone,
    type_ids: &HashMap<&str, i64>,
) -> Suggestion {
    let types = rank_choices(selected.clone().filter_map(|track| {
        let name = track.track_type.as_str();
        Some((*type_ids.get(name)?, name))
    }));
    let orchestras = rank_choices(
        selected
            .clone()
            .map(|track| (track.primary_orchestra_id, track.primary.as_str())),
    );
    let years = selected.filter_map(|track| track.year);
    let period = match (years.clone().min(), years.max()) {
        (Some(first), Some(last)) if first != last => Some(format!("{first}–{last}")),
        (Some(year), _) => Some(year.to_string()),
        _ => None,
    };
    let mut title = Vec::new();
    title.extend(types.first().map(|&(_, name, _)| name));
    title.extend(orchestras.first().map(|&(_, name, _)| name));
    title.extend(period.as_deref());
    Suggestion {
        title: title.join(" · "),
        orchestra: orchestras.first().map(|&(id, _, _)| id),
        musical_type: types.first().map(|&(id, _, _)| id),
    }
}

pub(crate) fn rank_choices<'a>(
    values: impl Iterator<Item = (i64, &'a str)>,
) -> Vec<(i64, &'a str, usize)> {
    let mut ranked: Vec<(i64, &str, usize)> = Vec::new();
    for (id, name) in values {
        if let Some((_, _, count)) = ranked.iter_mut().find(|(seen, _, _)| *seen == id) {
            *count += 1;
        } else {
            ranked.push((id, name, 1));
        }
    }
    // The stable sort keeps the first occurrence first when counts are equal.
    ranked.sort_by_key(|&(_, _, count)| std::cmp::Reverse(count));
    ranked
}

#[derive(PartialEq, Eq)]
pub(crate) struct SimilarTanda {
    id: i64,
    title: Option<String>,
    common: usize,
    total: usize,
}

fn similar_tanda(
    db: &Connection,
    existing: &[Tanda],
    tracks: &[i64],
    musical_type: i64,
) -> rusqlite::Result<Option<SimilarTanda>> {
    let tracks: HashSet<_> = tracks.iter().copied().collect();
    let musical_type: String = db.query_row(
        "SELECT name FROM musical_types WHERE id = ?1",
        [musical_type],
        |row| row.get(0),
    )?;
    let three_track_type = ["Vals", "Valse", "Cortina"]
        .iter()
        .any(|name| musical_type.eq_ignore_ascii_case(name));
    let mut cortinas = db.prepare_cached("SELECT 1 FROM all_tracks WHERE id = ?1 AND is_cortina")?;
    let mut all_cortinas = !tracks.is_empty();
    for &track in &tracks {
        if !cortinas.exists([track])? {
            all_cortinas = false;
            break;
        }
    }

    Ok(existing
        .iter()
        .filter_map(|tanda| {
            let saved: HashSet<_> = tanda.tracks.iter().copied().collect();
            let common = tracks.intersection(&saved).count();
            // A short subset should not count as a full match for a longer tanda.
            let total = tracks.len().max(saved.len());
            let minimum = match total {
                3 if three_track_type || all_cortinas => 2,
                4 if !all_cortinas && musical_type.eq_ignore_ascii_case("Tango") => 3,
                _ => (total * 4).div_ceil(5),
            };
            (common > 0 && common >= minimum).then_some((tanda, common, total))
        })
        .max_by_key(|(tanda, common, total)| (*common, Reverse(*total), tanda.id))
        .map(|(tanda, common, total)| SimilarTanda {
            id: tanda.id,
            title: tanda.title.clone(),
            common,
            total,
        }))
}

enum CreateOutcome {
    NeedsConfirmation(SimilarTanda),
    Created(Option<Vec<Track>>),
}

fn insert(
    settings: &mut Settings,
    form: &TandaForm,
    confirmed: Option<&SimilarTanda>,
) -> Result<CreateOutcome, Box<dyn Error>> {
    let (Some(orchestra), Some(musical_type)) = (form.orchestra, form.musical_type) else {
        return Err(rusqlite::Error::QueryReturnedNoRows.into());
    };
    let lang = settings.language();
    let tx = settings.record(Action::CreateTanda)?;
    let tracks = if let Some(entries) = &form.broadcast_entries {
        broadcast_tracks(&tx, &mut playlists::music_files(&tx)?, entries, lang)?
    } else {
        form.tracks.clone()
    };
    let musical_type = form.types[musical_type].0;
    if let Some(similar) = similar_tanda(&tx, &read(&tx, None)?, &tracks, musical_type)? {
        if confirmed != Some(&similar) {
            return Ok(CreateOutcome::NeedsConfirmation(similar));
        }
    }
    let id = create(
        &tx,
        form.name.text.trim(),
        form.orchestras[orchestra].0,
        musical_type,
        form.comment.text.trim(),
        form.rating,
        &tracks,
    )?;
    let equalizer = if let Some(entries) = &form.broadcast_entries {
        entries.first().and_then(|first| {
            first
                .equalizer
                .filter(|&gains| entries.iter().all(|entry| entry.equalizer == Some(gains)))
        })
    } else {
        form.editor.as_ref().and_then(TandaEditor::equalizer)
    };
    if equalizer.is_some() {
        write_equalizer(&tx, id, equalizer)?;
    }
    form.tags.write(&tx, id, "tags", "tanda_tags", "tanda_id", "tag_id")?;
    if let Some(folder) = form.folder {
        folders::add_to_folder(&tx, id, folder)?;
    }
    let library = form
        .broadcast_entries
        .as_ref()
        .map(|_| catalog::read_tracks(&tx, true))
        .transpose()?;
    tx.commit()?;
    Ok(CreateOutcome::Created(library))
}

fn create(
    db: &Connection,
    title: &str,
    orchestra: i64,
    musical_type: i64,
    comment: &str,
    rating: Option<u8>,
    tracks: &[i64],
) -> rusqlite::Result<i64> {
    let id = db.query_row(
        "INSERT INTO tandas (title, primary_orchestra_id, musical_type_id, description, created_at, rating)
         VALUES (?1, ?2, ?3, nullif(?4, ''), date('now', 'localtime'), ?5) RETURNING id",
        params![title, orchestra, musical_type, comment, rating],
        |row| row.get(0),
    )?;
    write_tracks(db, id, tracks, &[])?;
    Ok(id)
}

pub(crate) fn create_imported(
    db: &Connection,
    library: &Catalog,
    tracks: &[i64],
    name: &str,
) -> rusqlite::Result<()> {
    let types = crate::library::named_ids(db, "SELECT id, name FROM musical_types", [])?;
    let type_ids = types.iter().map(|(id, name)| (name.as_str(), *id)).collect();
    let selection = tracks.iter().filter_map(|&id| library.find_track(id));
    let suggestion = suggest(selection, &type_ids);
    let (Some(orchestra), Some(musical_type)) = (suggestion.orchestra, suggestion.musical_type) else {
        return Err(rusqlite::Error::QueryReturnedNoRows);
    };
    let title = if name.is_empty() { &suggestion.title } else { name };
    create(db, title, orchestra, musical_type, "", None, tracks)?;
    Ok(())
}

fn broadcast_tracks(
    db: &Connection,
    files: &mut HashMap<String, playlists::MusicFile>,
    entries: &[Entry],
    lang: Language,
) -> Result<Vec<i64>, Box<dyn Error>> {
    entries
        .iter()
        .map(|entry| playlists::save_broadcast_track(db, files, entry, lang))
        .collect()
}

fn write_tracks(
    db: &Connection,
    id: i64,
    tracks: &[i64],
    original: &[i64],
) -> rusqlite::Result<()> {
    let mut link = db.prepare(
        "INSERT INTO tanda_tracks (tanda_id, position, track_id)
         SELECT ?1, ?2, id FROM all_tracks WHERE id = ?3 AND (?4 OR (is_user_track = 1 AND is_local = 1))",
    )?;
    for (index, track) in tracks.iter().enumerate() {
        if link.execute(params![
            id,
            index as i64 + 1,
            track,
            original.contains(track)
        ])? != 1
        {
            return Err(rusqlite::Error::QueryReturnedNoRows);
        }
    }
    Ok(())
}

fn close_add_track(app: &mut App) {
    app.music.add_to_tanda = None;
}

fn submit_picker(app: &mut App) {
    let Some(form) = &app.music.add_to_tanda else { return };
    let Some(tanda) = form.selected else { return };
    match &form.action {
        TandaAction::AddTracks(tracks) => {
            let tracks = tracks.clone();
            append_tracks(app, tanda, &tracks);
        }
        TandaAction::Broadcast(target, _) => {
            let target = *target;
            close_add_track(app);
            enqueue_tanda(app, tanda, target);
        }
    }
}

pub(crate) fn insert_imported(
    db: &Connection,
    tanda: i64,
    tracks: &[i64],
    insertion: Option<(i64, bool)>,
) -> rusqlite::Result<bool> {
    let Some((anchor, after)) = insertion else {
        let mut changed = false;
        for &track in tracks {
            changed |= append_local_track(db, tanda, track)? > 0;
        }
        return Ok(changed);
    };
    let original = read(db, Some(tanda))?.pop()
        .ok_or(rusqlite::Error::QueryReturnedNoRows)?.tracks;
    let index = original.iter().position(|&id| id == anchor)
        .ok_or(rusqlite::Error::QueryReturnedNoRows)? + usize::from(after);
    let ordered = insert_unique(&original, index, tracks.iter().copied());
    if ordered.len() == original.len() {
        return Ok(false);
    }
    replace_tracks(db, tanda, &ordered, &original)?;
    Ok(true)
}

fn insert_unique(original: &[i64], index: usize, tracks: impl Iterator<Item = i64>) -> Vec<i64> {
    let mut seen: HashSet<_> = original.iter().copied().collect();
    let mut ordered = original.to_vec();
    ordered.splice(index..index, tracks.filter(|id| seen.insert(*id)));
    ordered
}

fn append_local_track(db: &Connection, tanda: i64, track: i64) -> rusqlite::Result<usize> {
    db.execute(
        "INSERT INTO tanda_tracks (tanda_id, position, track_id)
         SELECT ?1,
                (SELECT COALESCE(MAX(position), 0) + 1 FROM tanda_tracks WHERE tanda_id = ?1),
                id
         FROM tracks
         WHERE id = ?2 AND is_local = 1
           AND NOT EXISTS (SELECT 1 FROM tanda_tracks WHERE tanda_id = ?1 AND track_id = ?2)",
        params![tanda, track],
    )
}

pub(crate) fn append_track(app: &mut App, tanda: i64, track: i64) {
    append_tracks(app, tanda, &[track]);
}

fn append_tracks(app: &mut App, tanda: i64, tracks: &[i64]) {
    let Ok((_, settings)) = &app.catalog else { return };
    let result = settings.recorded(Action::TandaTracks(tanda), |db| {
        tracks.iter().try_fold(0, |count, &track| {
            Ok(count + append_local_track(db, tanda, track)?)
        })
    });
    let error = match result {
        Ok(0) => {
            load(app);
            if let Some(form) = &mut app.music.add_to_tanda {
                form.selected = None;
            }
            if app.music.tandas.iter().any(|t| t.id == tanda && tracks.iter().all(|id| t.tracks.contains(id))) {
                return;
            }
            app.language().tr(
                "The track is no longer available in the local library.",
                "Le morceau n’est plus disponible dans la bibliothèque locale.",
                "El tema ya no está disponible en la biblioteca local.",
            ).to_owned()
        }
        Ok(count) => {
            close_add_track(app);
            load(app);
            let lang = app.language();
            app.notify(if count == 1 {
                lang.tr(
                    "Track added to the tanda",
                    "Morceau ajouté à la tanda",
                    "Tema añadido a la tanda",
                )
            } else {
                lang.tr(
                    "Tracks added to the tanda",
                    "Morceaux ajoutés à la tanda",
                    "Temas añadidos a la tanda",
                )
            });
            return;
        }
        Err(error) => error.to_string(),
    };
    app.error = Some((
        app.language().tr(
            "Could not add the track",
            "Impossible d’ajouter le morceau",
            "No se pudo añadir el tema",
        ),
        error,
    ));
}

fn close(app: &mut App) {
    app.music.tanda_form = None;
    app.open_select = None;
}

fn submit(app: &mut App) {
    if app
        .music
        .tanda_form
        .as_ref()
        .is_some_and(|form| form.original.is_some())
    {
        save_edit(app, false);
    } else {
        submit_create(app, false);
    }
}

fn submit_create(app: &mut App, confirmed: bool) {
    let (Some(form), Ok((catalog, settings))) = (&mut app.music.tanda_form, &mut app.catalog) else {
        return;
    };
    if form.original.is_some() || !form.can_create() || (confirmed && form.similar.is_none()) {
        return;
    }
    let accepted = form.similar.as_ref().filter(|_| confirmed);
    match insert(settings, form, accepted) {
        Ok(CreateOutcome::NeedsConfirmation(similar)) => {
            form.similar = Some(similar);
            app.open_select = None;
        }
        Ok(CreateOutcome::Created(library)) => {
            if let Some(library) = library {
                catalog.music_tracks = library;
                app.music.invalidate();
            } else if form.editor.is_none() {
                app.music.clear_selection();
            }
            close(app);
            load(app);
            let lang = app.language();
            app.notify(lang.tr("Tanda created", "Tanda créée", "Tanda creada"));
        }
        Err(error) => app.error = Some((error_label(app.language()), error.to_string())),
    }
}

fn request_delete(app: &mut App) {
    if let Some(edit) = app
        .music
        .tanda_form
        .as_mut()
        .filter(|form| form.original.is_some())
        .and_then(|form| form.editor.as_mut())
    {
        edit.confirm_delete = true;
        app.open_select = None;
    }
}

pub(crate) fn open_edit(app: &mut App, id: i64) {
    let Ok((_, settings)) = &app.catalog else {
        return;
    };
    let result = read(&settings.db, Some(id)).and_then(|mut tandas| {
        let original = tandas.pop().ok_or(rusqlite::Error::QueryReturnedNoRows)?;
        TandaForm::new(&settings.db, original.tracks.clone(), Some(original))
    });
    match result {
        Ok(form) => {
            app.open_select = None;
            app.music.tanda_form = Some(form);
        }
        Err(error) => app.error = Some((edit_error(app.language()), error.to_string())),
    }
}

pub(crate) fn duplicate(app: &mut App, id: i64) {
    let lang = app.language();
    let Ok((_, settings)) = &mut app.catalog else {
        return;
    };
    let result = (|| {
        let tx = settings.record(Action::CreateTanda)?;
        let copy: i64 = tx.query_row(
            "INSERT INTO tandas (title, primary_orchestra_id, musical_type_id, description,
                                 created_at, rating, modern, eq_bass, eq_mid, eq_treble)
             SELECT title, primary_orchestra_id, musical_type_id, description,
                    date('now', 'localtime'), rating, modern, eq_bass, eq_mid, eq_treble
             FROM tandas WHERE id = ?1 RETURNING id",
            [id],
            |row| row.get(0),
        )?;
        tx.execute(
            "INSERT INTO tanda_tracks (tanda_id, position, track_id)
             SELECT ?2, position, track_id FROM tanda_tracks WHERE tanda_id = ?1",
            params![id, copy],
        )?;
        tx.execute(
            "INSERT INTO tanda_tags (tanda_id, tag_id)
             SELECT ?2, tag_id FROM tanda_tags WHERE tanda_id = ?1",
            params![id, copy],
        )?;
        tx.execute(
            "INSERT INTO tanda_folder_tandas (tanda_id, folder_id)
             SELECT ?2, folder_id FROM tanda_folder_tandas WHERE tanda_id = ?1",
            params![id, copy],
        )?;
        tx.commit()
    })();
    match result {
        Ok(()) => {
            load(app);
            app.notify(lang.tr("Tanda duplicated", "Tanda dupliquée", "Tanda duplicada"));
        }
        Err(error) => app.error = Some((
            lang.tr(
                "Could not duplicate the tanda",
                "Impossible de dupliquer la tanda",
                "No se pudo duplicar la tanda",
            ),
            error.to_string(),
        )),
    }
}

fn edit_error(lang: Language) -> &'static str {
    lang.tr(
        "Could not edit the tanda",
        "Impossible de modifier la tanda",
        "No se pudo editar la tanda",
    )
}

fn rate_tanda(app: &mut App, id: i64, rating: Option<u8>) {
    let (Some(tanda), Ok((_, settings))) = (
        app.music.tandas.iter_mut().find(|tanda| tanda.id == id),
        &app.catalog,
    ) else {
        return;
    };
    match settings.recorded(Action::EditTanda, |db| db.execute(
        "UPDATE tandas SET rating = ?2 WHERE id = ?1",
        params![id, rating],
    )) {
        Ok(1) => {
            tanda.rating = rating;
            let lang = app.language();
            app.notify(lang.tr("Tanda updated", "Tanda modifiée", "Tanda modificada"));
        }
        Ok(_) => load(app),
        Err(error) => app.error = Some((edit_error(app.language()), error.to_string())),
    }
}

pub(crate) fn shift_tracks(app: &mut App, down: bool, tx: &mut Tx) -> bool {
    if app.music.tanda_drag.is_some() {
        return false;
    }
    let mut browsing = false;
    if let Some(id) = app.commands.tanda {
        let prefix = format!("tanda-browse-{id}-");
        if let Some(from) = tx.focused().and_then(|k| k.strip_prefix(&prefix))
            .and_then(|s| s.parse::<usize>().ok())
        {
            browsing = track_order(app, Some(id)).and_then(|tracks| tracks.get(from))
                .is_some_and(|&track| app.music.tanda_selection.borrow().contains(&(id, track)));
            if !browsing {
                let to = if down { from + 1 } else { from.saturating_sub(1) };
                if reorder_tanda(app, id, from, to) {
                    tx.focus(format!("{prefix}{to}"), true);
                }
                return true;
            }
        }
    }
    let selected = app.music.tanda_selection.borrow();
    let Some(&(id, _)) = selected.iter().next() else { return false };
    if selected.iter().any(|&(other, _)| other != id) {
        return false;
    }
    let Some(order) = track_order(app, Some(id)) else { return false };
    let mut tracks = order.to_vec();
    let mut indices = (0..tracks.len()).filter(|&i| selected.contains(&(id, tracks[i])));
    let edge = if down { indices.next_back() } else { indices.next() };
    let Some(edge) = edge else { return false };
    let Some(to) = edge.checked_add_signed(if down { 1 } else { -1 })
        .filter(|&i| i < tracks.len()) else { return true };
    let mut block = Vec::new();
    tracks.retain(|&track| {
        if selected.contains(&(id, track)) {
            block.push(track);
            false
        } else {
            true
        }
    });
    drop(selected);
    let start = if down { to + 1 - block.len() } else { to };
    tracks.splice(start..start, block);
    if update_card_tracks(app, id, tracks) {
        let prefix = if browsing { "tanda-browse" } else { "tanda-select" };
        tx.focus(format!("{prefix}-{id}-{to}"), true);
    }
    true
}

fn reorder_tanda(app: &mut App, id: i64, from: usize, to: usize) -> bool {
    let Some(tanda) = app.music.tandas.iter().find(|tanda| tanda.id == id) else {
        return false;
    };
    if from == to || from >= tanda.tracks.len() || to >= tanda.tracks.len() {
        return false;
    }
    let mut tracks = tanda.tracks.clone();
    let track = tracks.remove(from);
    tracks.insert(to, track);
    update_card_tracks(app, id, tracks)
}

fn update_card_tracks(app: &mut App, id: i64, tracks: Vec<i64>) -> bool {
    let lang = app.language();
    let (Some(tanda), Ok((_, settings))) = (
        app.music.tandas.iter_mut().find(|tanda| tanda.id == id),
        &mut app.catalog,
    ) else {
        return false;
    };
    if tracks == tanda.tracks {
        return true;
    }
    match save_tracks(settings, id, &tanda.tracks, &tracks) {
        Ok(true) => {
            tanda.tracks = tracks;
            app.notify(lang.tr("Tanda updated", "Tanda modifiée", "Tanda modificada"));
            true
        }
        Ok(false) => {
            load(app);
            app.error = Some((
                edit_error(lang),
                lang.tr(
                    "The tanda has changed. Its latest order is now shown.",
                    "La tanda a changé. Son ordre actuel est maintenant affiché.",
                    "La tanda ha cambiado. Ahora se muestra su orden actual.",
                )
                .into(),
            ));
            false
        }
        Err(error) => {
            app.error = Some((edit_error(lang), error.to_string()));
            false
        }
    }
}

fn request_card_track_removal(app: &mut App, id: i64, index: usize, track: i64) {
    if let Some(tanda) = app.music.tandas.iter().find(|tanda| {
        tanda.id == id && tanda.tracks.len() > 1 && tanda.tracks.get(index) == Some(&track)
    }) {
        app.music.tanda_track_removal = Some(CardTrackRemoval {
            tanda: id,
            index,
            tracks: tanda.tracks.clone(),
        });
    }
}

fn remove_card_track(app: &mut App) {
    let lang = app.language();
    let (Some(removal), Ok((_, settings))) = (app.music.tanda_track_removal.take(), &mut app.catalog)
    else {
        return;
    };
    let mut tracks = removal.tracks.clone();
    tracks.remove(removal.index);
    match save_tracks(settings, removal.tanda, &removal.tracks, &tracks) {
        Ok(true) => {
            load(app);
            app.notify(lang.tr(
                "Track removed from the tanda",
                "Morceau retiré de la tanda",
                "Tema quitado de la tanda",
            ));
        }
        Ok(false) => {
            load(app);
            app.error = Some((
                edit_error(lang),
                lang.tr(
                    "The tanda has changed. Its latest version is now shown.",
                    "La tanda a changé. Sa version actuelle est maintenant affichée.",
                    "La tanda ha cambiado. Ahora se muestra su versión actual.",
                )
                .into(),
            ));
        }
        Err(error) => app.error = Some((edit_error(lang), error.to_string())),
    }
}

fn save_tracks(
    settings: &mut Settings,
    id: i64,
    original: &[i64],
    tracks: &[i64],
) -> rusqlite::Result<bool> {
    let tx = settings.record(Action::TandaTracks(id))?;
    if !read(&tx, Some(id))?
        .first()
        .is_some_and(|saved| saved.tracks == original)
    {
        return Ok(false);
    }
    replace_tracks(&tx, id, tracks, original)?;
    tx.commit()?;
    Ok(true)
}

fn change_editor_tracks(app: &mut App, tracks: Vec<i64>) {
    let lang = app.language();
    let (Some(form), Ok((_, settings))) = (&mut app.music.tanda_form, &mut app.catalog) else {
        return;
    };
    if form.tracks == tracks {
        return;
    }
    if let Some(edit) = &mut form.editor {
        edit.draft_range = None;
        if form.tracks.len() != tracks.len() {
            edit.search_filter_revision += 1;
        }
    }
    let Some(original) = &mut form.original else {
        form.tracks = tracks;
        refresh_draft_suggestion(app);
        return;
    };
    if tracks.is_empty() {
        request_delete(app);
        return;
    }
    match save_tracks(settings, original.id, &original.tracks, &tracks) {
        Ok(true) => {
            form.tracks = tracks.clone();
            original.tracks = tracks;
            load(app);
            app.notify(lang.tr("Tracks saved", "Morceaux enregistrés", "Temas guardados"));
        }
        Ok(false) => edit_conflict(app),
        Err(error) => app.error = Some((edit_error(lang), error.to_string())),
    }
}

fn move_card_track(app: &mut App, drag: CardTrackDrag, target: CardTrackTarget) {
    let lang = app.language();
    let Ok((_, settings)) = &mut app.catalog else {
        return;
    };
    let Some(source) = app.music.tandas.iter().find(|tanda| tanda.id == drag.tanda) else {
        return;
    };
    let Some(destination) = app.music.tandas.iter().find(|tanda| tanda.id == target.tanda) else {
        return;
    };
    if source.tracks.len() < 2
        || source.tracks.get(drag.from) != Some(&drag.track)
        || destination.tracks.contains(&drag.track)
        || target.anchor >= destination.tracks.len()
    {
        return;
    }

    let mut remaining = source.tracks.clone();
    remaining.remove(drag.from);
    let mut received = destination.tracks.clone();
    received.insert(target.anchor + usize::from(target.after), drag.track);
    let result = (|| {
        let tx = settings.record(Action::Transfer)?;
        for tanda in [source, destination] {
            if !read(&tx, Some(tanda.id))?
                .first()
                .is_some_and(|saved| saved.tracks == tanda.tracks)
            {
                return Ok(false);
            }
        }
        replace_tracks(&tx, source.id, &remaining, &source.tracks)?;
        // All received tracks were already linked to one of the two tandas.
        replace_tracks(&tx, destination.id, &received, &received)?;
        tx.commit()?;
        Ok::<_, rusqlite::Error>(true)
    })();
    match result {
        Ok(true) => {
            load(app);
            app.notify(lang.tr("Track moved", "Morceau déplacé", "Tema movido"));
        }
        Ok(false) => {
            load(app);
            app.error = Some((
                edit_error(lang),
                lang.tr(
                    "One of the tandas has changed. Its latest version is now shown.",
                    "Une des tandas a changé. Sa version actuelle est maintenant affichée.",
                    "Una de las tandas ha cambiado. Ahora se muestra su versión actual.",
                )
                .into(),
            ));
        }
        Err(error) => app.error = Some((edit_error(lang), error.to_string())),
    }
}

fn save_edit(app: &mut App, delete: bool) {
    let lang = app.language();
    let (Some(form), Ok((catalog, settings))) = (&app.music.tanda_form, &mut app.catalog) else {
        return;
    };
    let (Some(original), Some(editor)) = (&form.original, &form.editor) else {
        return;
    };
    let result = update(settings, form, original, delete);
    match result {
        Ok(true) => {
            if let Some(color) = editor.track_color.filter(|_| !delete) {
                let ids: HashSet<_> = form.tracks.iter().copied().collect();
                for track in catalog
                    .music_tracks
                    .iter_mut()
                    .chain(&mut catalog.tracks)
                    .filter(|track| ids.contains(&track.id))
                {
                    track.color = color;
                }
                app.music.revision += 1;
                app.audio.broadcast.refresh(settings);
            }
            if !delete && editor.equalizer() != original.equalizer {
                app.audio.sync_tanda_preview_equalizer(settings, original.id, editor.equalizer());
            }
            close(app);
            load(app);
            app.notify(if delete {
                lang.tr("Tanda deleted", "Tanda supprimée", "Tanda eliminada")
            } else {
                lang.tr("Tanda updated", "Tanda modifiée", "Tanda modificada")
            });
        }
        Ok(false) => edit_conflict(app),
        Err(error) => app.error = Some((edit_error(lang), error.to_string())),
    }
}

fn edit_conflict(app: &mut App) {
    let lang = app.language();
    close(app);
    load(app);
    app.error = Some((
        edit_error(lang),
        lang.tr(
            "The tanda has changed since you opened it. Open it again to see the latest version.",
            "La tanda a changé depuis son ouverture. Rouvrez-la pour voir la dernière version.",
            "La tanda ha cambiado desde que la abriste. Vuelve a abrirla para ver la última versión.",
        ).into(),
    ));
}

fn update(
    settings: &mut Settings,
    form: &TandaForm,
    original: &Tanda,
    delete: bool,
) -> rusqlite::Result<bool> {
    let tx = settings.record(if delete { Action::DeleteTanda } else { Action::EditTanda })?;
    let id = original.id;
    if read(&tx, Some(id))?.first() != Some(original) {
        return Ok(false);
    }
    if delete {
        delete_tanda(&tx, id)?;
    } else {
        let musical_type = form
            .musical_type
            .ok_or(rusqlite::Error::QueryReturnedNoRows)?;
        tx.execute(
            "UPDATE tandas SET title = nullif(?2, ''), primary_orchestra_id = ?3,
             musical_type_id = ?4, description = nullif(?5, ''), rating = ?6 WHERE id = ?1",
            params![
                id,
                form.name.text.trim(),
                form.orchestra.map(|index| form.orchestras[index].0),
                form.types[musical_type].0,
                form.comment.text.trim(),
                form.rating,
            ],
        )?;
        if let Some(color) = form.editor.as_ref().and_then(|edit| edit.track_color) {
            for table in ["tracks", "builtin_tracks"] {
                tx.execute(
                    &format!("UPDATE {table} SET display_color = ?2
                     WHERE id IN (SELECT track_id FROM tanda_tracks WHERE tanda_id = ?1)"),
                    params![id, color.map(|color| color.id)],
                )?;
            }
        }
        if let Some(edit) = &form.editor {
            let equalizer = edit.equalizer();
            if equalizer != original.equalizer {
                write_equalizer(&tx, id, equalizer)?;
            }
        }
        form.tags
            .write(&tx, id, "tags", "tanda_tags", "tanda_id", "tag_id")?;
    }
    tx.commit()?;
    Ok(true)
}

fn delete_tanda(db: &Connection, id: i64) -> rusqlite::Result<()> {
    db.execute("DELETE FROM tandas WHERE id = ?1", [id])?;
    Ok(())
}

fn write_equalizer(db: &Connection, id: i64, equalizer: Option<[i8; 3]>) -> rusqlite::Result<()> {
    let [bass, mid, treble] = equalizer.map_or([None; 3], |gains| gains.map(Some));
    db.execute(
        "UPDATE tandas SET eq_bass = ?2, eq_mid = ?3, eq_treble = ?4 WHERE id = ?1",
        params![id, bass, mid, treble],
    )?;
    Ok(())
}

pub(crate) fn read_equalizer(db: &Connection, id: i64) -> rusqlite::Result<Option<[i8; 3]>> {
    use rusqlite::OptionalExtension;
    db.query_row(
        "SELECT eq_bass, eq_mid, eq_treble FROM tandas WHERE id = ?1",
        [id],
        |row| catalog::read_equalizer_override(row, 0),
    )
    .optional()
    .map(Option::flatten)
}

fn replace_tracks(
    db: &Connection,
    id: i64,
    tracks: &[i64],
    original: &[i64],
) -> rusqlite::Result<()> {
    // The first-track foreign key is deferred until commit.
    db.execute("DELETE FROM tanda_tracks WHERE tanda_id = ?1", [id])?;
    write_tracks(db, id, tracks, original)
}

fn automatic_menu(app: &App, open: bool, target: QueueTarget, layers: &mut Vec<El>) -> El {
    let label = app.language().tr("Automatic tanda", "Tanda automatique", "Tanda automática");
    let toggle = |app: &mut App, value| {
        if let Some(form) = &mut app.music.add_to_tanda {
            form.automatic = value;
        }
    };
    if open {
        let mut menu = Menu::new("automatic-tanda")
            .label(label)
            .open(true)
            .placement(Placement::BottomStart)
            .on_close(move |app: &mut App| toggle(app, false));
        for (kind, key) in [
            (crate::ball::suggestion::Kind::Saved, "suggest-saved"),
            (crate::ball::suggestion::Kind::Generate, "suggest-generate"),
        ] {
            menu = menu.item(MenuItem::new(kind.label(app.language())).key(key)
                .on_select(move |app: &mut App| {
                    toggle(app, false);
                    kind.start(app, target);
                }));
        }
        menu.build(&app.menu_kit(), layers);
    }
    ui::action(label).icon(&ui::BRAIN_ICON)
        .on_press(move |app: &mut App| toggle(app, !open))
        .build(&app.dialog_kit()).key("automatic-tanda-trigger")
        .has_popup(HasPopup::Menu).expanded(open)
}

pub(crate) fn picker_dialog(app: &App, form: &TandaPicker, layers: &mut Vec<El>) {
    if crate::ball::suggestion::dialog(app, layers) { return; }
    let Ok((catalog, _)) = &app.catalog else { return };
    let kit = &crate::ball::suggestion::dialog_kit(app);
    let lang = app.language();
    let scroll = "tanda-add-results";
    let (title, selection) = match &form.action {
        TandaAction::AddTracks(ids) => (add_track_label(lang), Some(ids.as_slice())),
        TandaAction::Broadcast(_, title) => (*title, None),
    };
    let words = catalog::search_words(&form.query.text);
    let tracks = track_index(catalog);
    let track_by_id = |id| indexed_track(catalog, &tracks, id);
    let tandas = &app.music.tandas;
    let mut matches: Vec<_> = tandas
        .iter()
        .enumerate()
        .filter(|(_, tanda)| (selection.is_some() || !tanda.tracks.is_empty()) && matches_query(tanda, &words, &track_by_id))
        .map(|(index, _)| index)
        .collect();
    TandaSort::default().sort(&mut matches, tandas, &app.music.tanda_folders);
    let empty = if tandas.is_empty() {
        lang.tr("No tandas yet.", "Aucune tanda pour le moment.", "Aún no hay tandas.")
    } else {
        lang.tr(
            "No tandas match the search.",
            "Aucune tanda ne correspond à la recherche.",
            "Ninguna tanda coincide con la búsqueda.",
        )
    };
    let search = TextInput::new(&form.query)
        .label(lang.tr("Tanda search", "Recherche de tandas", "Búsqueda de tandas"))
        .placeholder(tanda_search_placeholder(lang))
        .leading_icon(kit.glyph.search)
        .width(None)
        .on_edit(|app: &mut App| &mut app.music.add_to_tanda.as_mut().unwrap().query)
        .on_change(move |app: &mut App, tx| {
            app.music.add_to_tanda.as_mut().unwrap().selected = None;
            tx.scroll_to_instant(scroll, 0.0, 0.0);
        })
        .build(&app.field_kit(kit, Role::Search))
        .key("tanda-add-search");
    let results = col()
        .w_full()
        .gap(4.0)
        .children(matches.is_empty().then(|| ui::copy(empty, kit).key("tanda-add-empty")))
        .children(matches.into_iter().map(|index| {
            let tanda = &tandas[index];
            let id = tanda.id;
            let added = selection.is_some_and(|ids| ids.iter().all(|id| tanda.tracks.contains(id)));
            let selected = form.selected == Some(id);
            let title = tanda.title.as_deref().unwrap_or_else(|| untitled(lang));
            let orchestra = tanda.orchestra.as_deref().unwrap_or_else(|| {
                lang.tr("No orchestra", "Aucun orchestre", "Sin orquesta")
            });
            let duration = app.audio.tanda_duration(tanda.tracks.iter().map(|&id| track_by_id(id)));
            let label = format!("{} - {title} - {orchestra}", tanda.musical_type);
            let status = lang.tr("Already added", "Déjà ajouté", "Ya añadido");
            let mut accessible = label.clone();
            if let Some(duration) = duration {
                accessible.push_str(&format!(" · {}", crate::audio_ui::duration_label(Some(duration))));
            }
            if added {
                accessible.push_str(&format!(" · {status}"));
            }
            let duration = crate::audio_ui::duration_label(duration);
            ui::action(&accessible)
                .variant(if selected { ButtonVariant::Contrast } else { ButtonVariant::Ghost })
                .disabled(added)
                .label_with(move |font, color| {
                    row()
                        .w_full()
                        .min_w(0.0)
                        .center_y()
                        .gap(12.0)
                        .child(text(label).font(font).color(color).truncate().shrink().min_w(0.0).grow(1.0))
                        .child(text(duration).font(font).color(color))
                        .children(added.then(|| text(status).font(font).color(color)))
                })
                .on_press(move |app: &mut App| {
                    if let Some(form) = &mut app.music.add_to_tanda {
                        form.selected = Some(id);
                    }
                })
                .build(kit)
                .key(format!("tanda-add-choice-{id}"))
                .checked(selected)
                .w_full()
                .justify_start()
        }));
    let mut popup = Vec::new();
    let automatic = match form.action {
        TandaAction::Broadcast(target @ (QueueTarget::End | QueueTarget::Before(_)), _) =>
            Some(automatic_menu(app, form.automatic, target, &mut popup)),
        _ => None,
    };
    let mut dialog = Dialog::new("music-add-tanda", title);
    if let Some([id]) = selection {
        dialog = dialog.description(track_title(catalog.find_track(*id), lang));
    } else if selection.is_some() {
        dialog = dialog.description(lang.tr(
            "Tracks already in the tanda will be skipped.",
            "Les morceaux déjà dans la tanda seront ignorés.",
            "Se omitirán los temas que ya estén en la tanda.",
        ));
    }
    dialog
        .open(true)
        .width(560.0)
        .fit()
        .close_label(lang.close())
        .on_close(close_add_track)
        .child(
            col()
                .padding(12.0)
                .gap(12.0)
                .shrink()
                .min_h(0.0)
                .child(search)
                .child(kit.scroll_bar(
                    col()
                        .key(scroll)
                        .w_full()
                        .max_h(300.0)
                        .min_h(0.0)
                        .shrink()
                        .scroll(ScrollSpec::default())
                        .child(results),
                ))
                .child(
                    row()
                        .justify_end()
                        .flex_wrap()
                        .gap(8.0)
                        .children(automatic)
                        .child(el().grow(1.0))
                        .child(ui::action(lang.cancel()).on_press(close_add_track).build(kit))
                        .child(
                            ui::action(lang.tr("Add", "Ajouter", "Añadir"))
                                .variant(ButtonVariant::Submit)
                                .disabled(form.selected.is_none())
                                .on_press(submit_picker)
                                .build(kit)
                                .default_button()
                                .key("tanda-add-submit"),
                        ),
                ),
        )
        .build(kit, layers);
    layers.extend(popup);
}

pub(crate) fn allows_history(form: &TandaForm, action: Option<Action>) -> bool {
    form.original.as_ref().is_some_and(|t| action == Some(Action::TandaTracks(t.id)))
}

pub(crate) fn sync_editor_tracks(app: &mut App) {
    let Some(form) = &mut app.music.tanda_form else { return };
    let Some(original) = &mut form.original else { return };
    if let Some(tanda) = app.music.tandas.iter().find(|t| t.id == original.id) {
        form.tracks.clone_from(&tanda.tracks);
        original.tracks.clone_from(&tanda.tracks);
    }
}

pub(crate) fn dialog(app: &App, form: &TandaForm, compact: bool, layers: &mut Vec<El>) {
    if let Some(similar) = &form.similar {
        confirm_similar(
            app,
            false,
            [similar.description(app.language())],
            |app| {
                if let Some(form) = &mut app.music.tanda_form {
                    form.similar = None;
                }
            },
            |app| submit_create(app, true),
            layers,
        );
        return;
    }
    let kit = &app.dialog_kit();
    let lang = app.language();
    if form
        .editor
        .as_ref()
        .is_some_and(|edit| edit.confirm_delete)
    {
        confirm_delete(app, layers);
        return;
    }
    let editing = form.original.is_some();
    let show_submit = form
        .original
        .as_ref()
        .is_none_or(|original| {
            form.editor
                .as_ref()
                .is_some_and(|edit| matches!(edit.tab, EditTab::Details | EditTab::Equalizer))
                || form.has_pending_edits(original)
        });
    let has_editor = form.editor.is_some();
    let mut popups = Vec::new();
    let (key, heading, button, button_key) = if editing {
        (
            "tanda-edit",
            edit_label(lang),
            lang.tr("Save", "Enregistrer", "Guardar"),
            "tanda-save",
        )
    } else {
        (
            "music-create-tanda",
            lang.tr("New tanda", "Nouvelle tanda", "Nueva tanda"),
            lang.tr("Create", "Créer", "Crear"),
            "tanda-create",
        )
    };
    let untitled = form
        .original
        .as_ref()
        .is_some_and(|original| original.title.is_none());
    let can_submit = if editing {
        (!form.name.text.trim().is_empty() || untitled) && form.musical_type.is_some()
    } else {
        form.can_create()
    };
    let creation_inset = 16.0;
    let content = match &form.editor {
        Some(edit) => {
            let panel = match edit.tab {
                EditTab::Tracks => editor_tracks(app, form, edit, &mut popups),
                EditTab::Inspiration => inspiration::view(app, form),
                EditTab::Details => col()
                    .key("tanda-information-scroll")
                    .w_full()
                    .grow(1.0)
                    .min_h(0.0)
                    .scroll(ScrollSpec::default())
                    .child(
                        col()
                            .w_full()
                            .pl(4.0)
                            .pr(16.0)
                            .py(4.0)
                            .child(details_fields(app, form, kit, &mut popups)),
                    )
                    .scroll_bar_styled(ScrollBarStyle::from_kit(kit).always_visible()),
                EditTab::Equalizer => kit.scroll_bar(
                    col()
                        .key("tanda-equalizer-scroll")
                        .w_full()
                        .grow(1.0)
                        .min_h(0.0)
                        .scroll(ScrollSpec::default())
                        .child(
                            col()
                                .w_full()
                                .padding(4.0)
                                .child(editor_equalizer(app, edit)),
                        ),
                ),
            };
            let width = if compact { ui::COMPACT_SECTION_WIDTH } else { ui::SECTION_WIDTH };
            ui::section_layout(
                app, kit, EDIT_HEIGHT, width, "tanda-navigation-scroll",
                editor_tabs(app, edit.tab, heading, editing, width, compact),
                col()
                    .key("tanda-edit-panel")
                    .role("tabpanel")
                    .label(edit.tab.label(lang))
                    .pl(12.0)
                    .w_full()
                    .grow(1.0)
                    .min_h(0.0)
                    .child(panel.grow(1.0).min_h(0.0)),
            )
        }
        None => kit.scroll_bar(
            col()
                .key("tanda-create-scroll")
                .w_full()
                .max_h(520.0)
                .scroll(ScrollSpec::default())
                .child(
                    col()
                        .w_full()
                        .px(creation_inset)
                        .py(6.0)
                        .child(details_fields(app, form, kit, &mut popups)),
                ),
        )
        .shrink()
        .min_h(0.0),
    };
    Dialog::new(key, heading)
        .open(true)
        .on_key(move |app: &mut App, event, tx| {
            (has_editor && (navigate_previews(app, event, tx)
                || ui::commands::editor_sidebar(app, event, tx, "tanda-edit-tabs", "tanda-edit-panel")))
                || app.history_shortcut(event, tx)
        })
        .width(if has_editor { EDIT_WIDTH + ui::SECTION_WIDTH + 12.0 } else { 600.0 })
        .fit()
        .close_label(lang.close())
        .on_close(close)
        .child(
            col()
                .shrink()
                .min_h(0.0)
                .padding(12.0)
                .gap(12.0)
                .child(content)
                .children(has_editor.then(|| {
                    el().w_full().h(1.0).fill(kit.c.border_base).a11y_hidden()
                }))
                .children(
                    (!editing)
                        .then(|| folders::creation_folder_field(app, form.folder, &mut popups))
                        .flatten()
                        .map(|field| {
                            if has_editor {
                                field.max_w(396.0)
                            } else {
                                col().w_full().px(creation_inset).child(field)
                            }
                        }),
                )
                .children(has_editor.then(|| app.audio.tanda_preview(app)).flatten())
                .child(
                    row()
                        .px(if has_editor { 0.0 } else { creation_inset })
                        .flex_wrap()
                        .justify_end()
                        .center_y()
                        .gap(8.0)
                        .children(editing.then(|| {
                            ui::action(delete_label(lang))
                                .variant(ButtonVariant::Danger)
                                .on_press(request_delete)
                                .build(kit)
                                .no_press_on_return()
                                .key("tanda-delete-request")
                        }))
                        .child(
                            ui::action(if show_submit { lang.cancel() } else { lang.close() })
                                .on_press(close)
                                .build(kit)
                                .key("tanda-cancel"),
                        )
                        .children(show_submit.then(|| {
                            ui::action(button)
                                .variant(ButtonVariant::Submit)
                                .disabled(!can_submit)
                                .on_press(submit)
                                .build(kit)
                                .default_button()
                                .key(button_key)
                        })),
                ),
        )
        .build(kit, layers);
    layers.extend(popups);
}

fn editor_tabs(app: &App, active: EditTab, heading: &str, editing: bool, width: f32, compact: bool) -> El {
    let kit = &app.dialog_kit();
    let lang = app.language();
    ui::section_list("tanda-edit-tabs", heading, width)
        .tab_always(true)
        .children(
            [
                (EditTab::Tracks, "tanda-tab-tracks", &TRACKS_ICON),
                (EditTab::Details, "tanda-tab-information", &INFO_ICON),
                (EditTab::Inspiration, "tanda-tab-inspiration", &inspiration::ICON),
                (EditTab::Equalizer, "tanda-tab-equalizer", &track_audio_ui::EQUALIZER_ICON),
            ]
            .into_iter()
            .filter(|(tab, _, _)| editing || !matches!(tab, EditTab::Inspiration))
            .map(|(tab, key, icon)| {
                let selected = active == tab;
                ui::section_button(
                    kit, tab.label(lang), icon, selected, compact,
                    move |app| {
                        if let Some(edit) = app
                            .music
                            .tanda_form
                            .as_mut()
                            .and_then(|form| form.editor.as_mut())
                        {
                            edit.tab = tab;
                            edit.drag = None;
                            app.open_select = None;
                        }
                    },
                )
                .key(key)
            }),
        )
}

fn details_fields(app: &App, form: &TandaForm, kit: &rune_kit::Kit, popups: &mut Vec<El>) -> El {
    let lang = app.language();
    let field_kit = app.field_kit(kit, Role::Form);
    let name = lang.tr("Tanda name", "Nom de la tanda", "Nombre de la tanda");
    let orchestra = lang.tr("Main orchestra", "Orchestre principal", "Orquesta principal");
    let musical_type = lang.tr("Type", "Type", "Tipo");
    let notes = lang.tr("Notes", "Notes", "Notas");
    let rating = lang.tr("Rating", "Note", "Puntuación");
    let choose = lang.tr("Choose", "Choisir", "Elegir");
    let editing = form.original.is_some();
    let has_editor = form.editor.is_some();
    let mut orchestras = form
        .orchestras
        .iter()
        .map(|(_, name)| name.clone())
        .collect::<Vec<_>>();
    let orchestra_index = if editing {
        orchestras.insert(
            0,
            lang.tr(
                "No main orchestra",
                "Aucun orchestre principal",
                "Sin orquesta principal",
            )
            .into(),
        );
        Some(form.orchestra.map_or(0, |index| index + 1))
    } else {
        form.orchestra
    };
    let field_width = if has_editor { 640.0 } else { 540.0 };
    let orchestra_select = ui::search_select(
        app,
        "tanda-orchestra",
        orchestra,
        orchestras,
        orchestra_index,
        lang.tr(
            "Search orchestras",
            "Rechercher un orchestre",
            "Buscar una orquesta",
        ),
        move |app, index| {
            if let Some(form) = &mut app.music.tanda_form {
                form.orchestra = if editing {
                    index.checked_sub(1)
                } else {
                    Some(index)
                };
                if let Some(editor) = &mut form.editor {
                    editor.custom_orchestra = true;
                }
            }
        },
    )
    .fill()
    .menu_width(field_width)
    .build(kit, popups);
    let type_select = ui::select(
        app,
        "tanda-type",
        musical_type,
        form.types.iter().map(|(_, name)| name.clone()).collect(),
        form.musical_type,
        choose,
        |app, index| {
            if let Some(form) = &mut app.music.tanda_form {
                form.musical_type = Some(index);
                if let Some(editor) = &mut form.editor {
                    editor.custom_type = true;
                }
            }
        },
    )
    .appearance(SelectAppearance::Field)
    .fill()
    .menu_width(field_width)
    .build(kit, popups);
    let orchestra_field = col()
        .gap(4.0)
        .child(ui::copy(orchestra, kit))
        .child(orchestra_select);
    let type_field = col()
        .gap(4.0)
        .child(ui::copy(musical_type, kit))
        .child(type_select);
    let tags = track_edit::tags_field(
        app,
        kit,
        "tanda-tags",
        "tanda-remove-tag",
        &form.tags,
        |app| Some(&mut app.music.tanda_form.as_mut()?.tags),
        popups,
    );
    let notes_field = col().gap(4.0).child(ui::copy(notes, kit)).child(
        TextArea::new(&form.comment)
            .label(notes)
            .width(None)
            .auto_grow(if has_editor { 3 } else { 5 }, usize::MAX)
            .wrap_anywhere()
            .on_edit(|app: &mut App| &mut app.music.tanda_form.as_mut().unwrap().comment)
            .build(&field_kit)
            .key("tanda-comment"),
    );
    let name_input = TextInput::new(&form.name)
        .label(name)
        .placeholder(name)
        .width(None)
        .on_edit(|app: &mut App| &mut app.music.tanda_form.as_mut().unwrap().name)
        .on_change(|app: &mut App, _| {
            if let Some(editor) = app
                .music
                .tanda_form
                .as_mut()
                .and_then(|form| form.editor.as_mut())
            {
                editor.custom_title = true;
            }
        });
    let name_input = if form.original.is_none() && form.editor.is_none() {
        name_input.autofocus()
    } else {
        name_input
    };
    let name_input = name_input.build(&field_kit).key("tanda-name");
    let name_field = col().gap(4.0).child(ui::copy(name, kit)).child(name_input);
    let rating_field = col()
        .key("tanda-rating")
        .gap(4.0)
        .child(ui::copy(rating, kit))
        .child(music_ui::rating_stars(app, kit, form.rating, |app, rating| {
            if let Some(form) = &mut app.music.tanda_form {
                form.rating = rating;
            }
        }));
    let color_field = form.editor.as_ref().filter(|_| editing).and_then(|edit| {
        let (catalog, _) = app.catalog.as_ref().ok()?;
        let mut colors = form
            .tracks
            .iter()
            .filter_map(|&id| catalog.find_track(id))
            .map(|track| track.color);
        let first = colors.next()?;
        let current = colors.all(|color| color == first).then_some(first);
        Some(track_color::tanda_picker(
            app, kit, current, edit.track_color,
            |app, color| {
                if let Some(edit) = app.music.tanda_form.as_mut().and_then(|form| form.editor.as_mut()) {
                    edit.track_color = color;
                }
            },
        ))
    });
    let fields = col().w_full().gap(12.0);
    let fields = if has_editor {
        fields.max_w(field_width)
            .child(name_field)
            .child(orchestra_field)
            .child(type_field)
            .children(color_field)
            .child(rating_field)
            .child(tags)
            .child(notes_field)
    } else {
        fields
            .child(
                row()
                    .items_start()
                    .flex_wrap()
                    .gap(12.0)
                    .child(name_field.w(160.0).grow(1.0).shrink().min_w(0.0))
                    .child(rating_field),
            )
            .child(orchestra_field)
            .child(type_field)
            .child(tags)
            .child(notes_field)
    };
    fields.children(form.broadcast_entries.as_ref().map(|entries| {
        col()
            .w_full()
            .children(entries.iter().enumerate().map(|(index, entry)| {
                ui::copy(format!("{}. {}", index + 1, entry.label(lang)), kit)
            }))
    }))
}

fn edit_label(lang: Language) -> &'static str {
    lang.tr("Edit tanda", "Modifier la tanda", "Editar la tanda")
}

fn delete_label(lang: Language) -> &'static str {
    lang.tr("Delete tanda", "Supprimer la tanda", "Eliminar la tanda")
}

fn remove_track_label(lang: Language) -> &'static str {
    lang.tr("Remove from tanda", "Retirer de la tanda", "Quitar de la tanda")
}

pub(crate) fn remove_track_dialog(app: &App, removal: &CardTrackRemoval, layers: &mut Vec<El>) {
    let lang = app.language();
    let kit = &app.dialog_kit();
    let track = app
        .catalog
        .as_ref()
        .ok()
        .and_then(|(catalog, _)| catalog.find_track(removal.tracks[removal.index]));
    let cancel = |app: &mut App| app.music.tanda_track_removal = None;
    let heading = lang.tr(
        "Remove this track from the tanda?",
        "Retirer ce morceau de la tanda ?",
        "¿Quitar este tema de la tanda?",
    );
    Dialog::new("tanda-track-removal", heading)
        .open(true)
        .fit()
        .close_label(lang.close())
        .on_close(cancel)
        .child(
            col()
                .padding(12.0)
                .gap(12.0)
                .child(ui::copy(track_title(track, lang), kit))
                .child(
                    row()
                        .justify_end()
                        .flex_wrap()
                        .gap(8.0)
                        .child(
                            ui::action(lang.cancel())
                                .on_press(cancel)
                                .build(kit)
                                .key("tanda-track-removal-cancel"),
                        )
                        .child(
                            ui::action(remove_track_label(lang))
                                .variant(ButtonVariant::Danger)
                                .on_press(remove_card_track)
                                .build(kit)
                                .no_press_on_return()
                                .key("tanda-track-removal-confirm"),
                        ),
                ),
        )
        .build(kit, layers);
}

impl SimilarTanda {
    pub(crate) fn description(&self, lang: Language) -> String {
        let title = self.title.as_deref().unwrap_or_else(|| untitled(lang));
        let common = self.common;
        match (lang, common) {
            (Language::English, 1) => format!("“{title}” already has 1 track in common."),
            (Language::English, _) => format!("“{title}” already has {common} tracks in common."),
            (Language::French, 1) => format!("« {title} » a déjà 1 morceau en commun."),
            (Language::French, _) => format!("« {title} » a déjà {common} morceaux en commun."),
            (Language::Spanish, 1) => format!("«{title}» ya tiene 1 tema en común."),
            (Language::Spanish, _) => format!("«{title}» ya tiene {common} temas en común."),
        }
    }
}

pub(crate) fn confirm_similar(
    app: &App,
    batch: bool,
    descriptions: impl IntoIterator<Item = String>,
    cancel: fn(&mut App),
    confirm: fn(&mut App),
    layers: &mut Vec<El>,
) {
    let lang = app.language();
    let kit = &app.dialog_kit();
    let heading = if batch {
        lang.tr(
            "Create the selected tandas anyway?",
            "Créer quand même les tandas sélectionnées ?",
            "¿Crear las tandas seleccionadas de todos modos?",
        )
    } else {
        lang.tr(
            "Create this tanda anyway?",
            "Créer quand même cette tanda ?",
            "¿Crear esta tanda de todos modos?",
        )
    };
    Dialog::new("tanda-similarity", heading)
        .open(true)
        .width(560.0)
        .fit()
        .close_label(lang.close())
        .on_close(cancel)
        .child(
            col()
                .shrink()
                .min_h(0.0)
                .padding(12.0)
                .gap(12.0)
                .child(kit.scroll_bar(
                    col()
                        .key("tanda-similarity-list")
                        .w_full()
                        .shrink()
                        .min_h(0.0)
                        .max_h(280.0)
                        .scroll(ScrollSpec::default())
                        .gap(8.0)
                        .children(
                            descriptions
                                .into_iter()
                                .map(|text| ui::copy(text, kit).wrap_anywhere()),
                        ),
                ))
                .child(
                    row()
                        .justify_end()
                        .flex_wrap()
                        .gap(8.0)
                        .child(
                            ui::action(lang.cancel())
                                .on_press(cancel)
                                .build(kit)
                                .key("tanda-similarity-cancel"),
                        )
                        .child(
                            ui::action(lang.tr(
                                "Create anyway",
                                "Créer quand même",
                                "Crear de todos modos",
                            ))
                            .variant(ButtonVariant::Submit)
                            .on_press(confirm)
                            .build(kit)
                            .default_button()
                            .key("tanda-similarity-confirm"),
                        ),
                ),
        )
        .build(kit, layers);
}

fn confirm_delete(app: &App, layers: &mut Vec<El>) {
    let cancel = |app: &mut App| {
        if let Some(edit) = app
            .music
            .tanda_form
            .as_mut()
            .and_then(|form| form.editor.as_mut())
        {
            edit.confirm_delete = false;
        }
    };
    delete_dialog(app, layers, None, cancel, |app| save_edit(app, true));
}

pub(crate) fn card_delete_dialog(app: &App, deletion: &CardDeletion, layers: &mut Vec<El>) {
    let cancel = |app: &mut App| app.music.tanda_deletion = None;
    delete_dialog(app, layers, deletion.folder, cancel, |app| {
        let (Some(deletion), Ok((_, settings))) = (app.music.tanda_deletion.take(), &app.catalog)
        else {
            return;
        };
        let lang = app.language();
        match settings.recorded(Action::DeleteTanda, |db| delete_tanda(db, deletion.tanda)) {
            Ok(()) => {
                load(app);
                app.notify(lang.tr("Tanda deleted", "Tanda supprimée", "Tanda eliminada"));
            }
            Err(error) => app.error = Some((
                lang.tr(
                    "Could not delete the tanda",
                    "Impossible de supprimer la tanda",
                    "No se pudo eliminar la tanda",
                ),
                error.to_string(),
            )),
        }
    });
}

fn delete_dialog(
    app: &App,
    layers: &mut Vec<El>,
    folder: Option<i64>,
    cancel: fn(&mut App),
    delete: fn(&mut App),
) {
    let lang = app.language();
    let kit = &app.dialog_kit();
    let (message, label) = if folder.is_some() {
        (
            lang.tr(
                "You can remove this tanda from the current playlist only. Deleting it permanently removes it everywhere, but keeps its tracks in your library.",
                "Vous pouvez retirer cette tanda de la playlist en cours uniquement. La suppression définitive la retire de partout, mais conserve ses morceaux dans votre bibliothèque.",
                "Puedes quitar esta tanda solo de la lista actual. Si la eliminas definitivamente, desaparecerá de todas partes, pero sus temas se conservarán en tu biblioteca.",
            ),
            lang.tr("Delete permanently", "Supprimer définitivement", "Eliminar definitivamente"),
        )
    } else {
        (
            lang.tr(
                "Delete this tanda? Its tracks will stay in your library.",
                "Supprimer cette tanda ? Ses morceaux resteront dans votre bibliothèque.",
                "¿Eliminar esta tanda? Sus temas permanecerán en tu biblioteca.",
            ),
            delete_label(lang),
        )
    };
    Dialog::new("tanda-delete", delete_label(lang))
        .open(true)
        .fit()
        .close_label(lang.close())
        .on_close(cancel)
        .child(
            col()
                .padding(12.0)
                .gap(12.0)
                .child(ui::copy(message, kit).max_w(460.0))
                .child(
                    row()
                        .justify_end()
                        .flex_wrap()
                        .gap(8.0)
                        .child(
                            ui::action(lang.cancel())
                                .on_press(cancel)
                                .build(kit)
                                .key("tanda-keep"),
                        )
                        .children(folder.map(|folder| {
                            ui::action(lang.tr(
                                "Remove from playlist",
                                "Retirer de la playlist",
                                "Quitar de la lista",
                            ))
                            .on_press(move |app: &mut App| {
                                if let Some(deletion) = app.music.tanda_deletion.take() {
                                    folders::remove_card_from_folder(app, deletion.tanda, folder);
                                }
                            })
                            .build(kit)
                            .no_press_on_return()
                            .key("tanda-remove-from-playlist")
                        }))
                        .child(
                            ui::action(label)
                                .variant(ButtonVariant::Danger)
                                .on_press(delete)
                                .build(kit)
                                .no_press_on_return()
                                .key("tanda-delete-confirm"),
                        ),
                ),
        )
        .build(kit, layers);
}

pub(crate) fn read(db: &Connection, id: Option<i64>) -> rusqlite::Result<Vec<Tanda>> {
    let mut statement = db.prepare(
        "WITH contents AS (
             SELECT tanda_id, position, track_id, NULL AS tag_name FROM tanda_tracks
             WHERE ?1 IS NULL OR tanda_id = ?1
             UNION ALL
             SELECT link.tanda_id, NULL, NULL, tag.name FROM tanda_tags link
             JOIN tags tag ON tag.id = link.tag_id
             WHERE ?1 IS NULL OR link.tanda_id = ?1
         )
         SELECT t.id, t.title, o.name, t.primary_orchestra_id, ty.name, t.musical_type_id,
                t.description, t.created_at, t.rating, contents.track_id, contents.tag_name,
                 o.ranking, t.eq_bass, t.eq_mid, t.eq_treble, coalesce(o.is_modern, 0)
         FROM tandas t JOIN musical_types ty ON ty.id = t.musical_type_id
         LEFT JOIN orchestras o ON o.id = t.primary_orchestra_id
         LEFT JOIN contents ON contents.tanda_id = t.id
         WHERE ?1 IS NULL OR t.id = ?1
         ORDER BY t.id DESC, contents.position, contents.tag_name COLLATE NOCASE",
    )?;
    let mut rows = statement.query([id])?;
    let mut tandas: Vec<Tanda> = Vec::new();
    while let Some(row) = rows.next()? {
        let id = row.get(0)?;
        if tandas.last().is_none_or(|tanda| tanda.id != id) {
            tandas.push(Tanda {
                id,
                title: row.get(1)?,
                orchestra: row.get(2)?,
                orchestra_id: row.get(3)?,
                orchestra_rank: row.get(11)?,
                orchestra_modern: row.get(15)?,
                musical_type: row.get(4)?,
                type_id: row.get(5)?,
                comment: row.get(6)?,
                created_at: row.get(7)?,
                rating: row.get(8)?,
                equalizer: catalog::read_equalizer_override(row, 12)?,
                tags: Vec::new(),
                tracks: Vec::new(),
            });
        }
        let tanda = tandas.last_mut().unwrap();
        if let Some(track) = row.get::<_, Option<i64>>(9)? {
            tanda.tracks.push(track);
        }
        if let Some(tag) = row.get::<_, Option<String>>(10)? {
            tanda.tags.push(tag);
        }
    }
    Ok(tandas)
}

pub(crate) fn load(app: &mut App) {
    let Ok((_, settings)) = &app.catalog else {
        return;
    };
    match read(&settings.db, None) {
        Ok(tandas) => {
            let filters = &mut app.music.tanda_filters;
            if let OrchestraFilter::Named(name) = &filters.orchestra {
                if !tandas
                    .iter()
                    .any(|tanda| tanda.orchestra.as_ref() == Some(name))
                {
                    filters.orchestra = OrchestraFilter::All;
                }
            }
            if filters
                .musical_type
                .as_ref()
                .is_some_and(|ty| !tandas.iter().any(|tanda| &tanda.musical_type == ty))
            {
                filters.musical_type = None;
            }
            if filters
                .tag
                .as_ref()
                .is_some_and(|tag| !tandas.iter().any(|tanda| tanda.tags.contains(tag)))
            {
                filters.tag = None;
            }
            app.music.expanded_tanda_details.retain(|id| {
                tandas.iter().any(|tanda| {
                    tanda.id == *id && (tanda.created_at.is_some() || tanda.comment.is_some())
                })
            });
            app.music.tandas = tandas;
            app.music.tanda_membership_changed();
            folders::load(app);
        }
        Err(error) => {
            app.error = Some((
                app.language().tr(
                    "Could not load tandas",
                    "Impossible de charger les tandas",
                    "No se pudieron cargar las tandas",
                ),
                error.to_string(),
            ))
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PreviewRow {
    Draft(usize),
    Result(i64),
    Local(i64),
    MoreLocal,
    Discovery(i64),
    MoreDiscovery,
}

impl PreviewRow {
    fn actions() -> El {
        row()
            .focus_group()
            .focus_group_axis(rune::FocusGroupAxis::Horizontal)
            .focus_group_wrap(false)
            .focus_group_active("preview")
    }

    fn selectable(self, description: El) -> El {
        description.on_press(move |_: &mut App, tx: &mut Tx| {
            tx.focus_in(self.key(), "preview", true);
        })
    }

    fn key(self) -> String {
        match self {
            Self::Draft(i) => format!("tanda-draft-{i}"),
            Self::Result(id) => format!("tanda-result-{id}"),
            Self::Local(id) => format!("tanda-inspiration-local-{id}"),
            Self::MoreLocal => "tanda-inspiration-more-local".into(),
            Self::Discovery(id) => format!("tanda-inspiration-discovery-{id}"),
            Self::MoreDiscovery => "tanda-inspiration-more-discovery".into(),
        }
    }

    fn focused(tx: &Tx) -> Option<Self> {
        tx.focused_path()?.split('/').find_map(|part| {
            if let Some(i) = part.strip_prefix("tanda-draft-") {
                Some(Self::Draft(i.parse().ok()?))
            } else if let Some(id) = part.strip_prefix("tanda-result-") {
                Some(Self::Result(id.parse().ok()?))
            } else if part == "tanda-inspiration-more-local" {
                Some(Self::MoreLocal)
            } else if part == "tanda-inspiration-more-discovery" {
                Some(Self::MoreDiscovery)
            } else if let Some(id) = part.strip_prefix("tanda-inspiration-discovery-") {
                Some(Self::Discovery(id.parse().ok()?))
            } else {
                Some(Self::Local(part.strip_prefix("tanda-inspiration-local-")?.parse().ok()?))
            }
        })
    }

    fn focus(self, edit: &TandaEditor, tx: &mut Tx) {
        let scope = match self {
            Self::Draft(_) => EDIT_TRACKS.to_owned(),
            Self::Result(_) => format!("{SEARCH_RESULTS}-{}", edit.search_filter_revision),
            Self::Local(_) | Self::Discovery(_) | Self::MoreLocal | Self::MoreDiscovery =>
                "tanda-inspiration-scroll".to_owned(),
        };
        let row = self.key();
        tx.scroll_center_unless_visible_in_instant(scope, &row);
        match self {
            Self::MoreLocal | Self::MoreDiscovery => tx.focus_when_shown(row, true),
            Self::Discovery(id) => tx.focus_when_shown_in(row, format!("like-{id}"), true),
            _ => tx.focus_when_shown_in(row, "preview", true),
        }
    }
}

pub(crate) fn focus_first_preview(app: &App, tx: &mut Tx) -> bool {
    let Some(edit) = app.music.tanda_form.as_ref().and_then(|form| form.editor.as_ref()) else {
        return false;
    };
    if matches!(edit.tab, EditTab::Tracks | EditTab::Inspiration) {
        if let Some(first) = edit.preview_rows.borrow().first() {
            first.focus(edit, tx);
            return true;
        }
    }
    false
}

pub(crate) fn navigate_previews(app: &mut App, event: &rune::KeyEvent, tx: &mut Tx) -> bool {
    if !matches!(event.key, Key::Up | Key::Down) || app.open_select.is_some()
    {
        return false;
    }
    let Some(form) = &mut app.music.tanda_form else { return false };
    let Some(edit) = &mut form.editor else { return false };
    if !matches!(edit.tab, EditTab::Tracks | EditTab::Inspiration) {
        return false;
    }
    let down = event.key == Key::Down;
    let extend = event.mods == (rune::Mods { shift: true, ..Default::default() });
    if (extend || ui::commands::reorder_shortcut(event)) && !tx.text_focused() {
        let Some(PreviewRow::Draft(from)) = PreviewRow::focused(tx) else { return false };
        let len = form.tracks.len();
        if edit.drag.is_some() || from >= len { return false; }
        let anchor = edit.draft_range.filter(|&(a, end)| a < len && end == from)
            .map_or(from, |(a, _)| a);
        let delta = if down { 1 } else { -1 };
        let to = from.saturating_add_signed(delta).min(len - 1);
        if extend {
            edit.draft_range = Some((anchor, to));
            PreviewRow::Draft(to).focus(edit, tx);
            return true;
        }
        let (first, last) = (anchor.min(from), anchor.max(from));
        let mut tracks = form.tracks.clone();
        if down && last + 1 < len {
            tracks[first..=last + 1].rotate_right(1);
        } else if !down && first > 0 {
            tracks[first - 1..=last].rotate_left(1);
        } else {
            return true;
        }
        PreviewRow::Draft(to).focus(edit, tx);
        change_editor_tracks(app, tracks);
        if let Some(edit) = app.music.tanda_form.as_mut().and_then(|f| f.editor.as_mut()) {
            edit.draft_range = (anchor != from).then_some((anchor.saturating_add_signed(delta), to));
        }
        return true;
    }
    if event.mods != rune::Mods::default() {
        return false;
    }
    edit.draft_range = None;
    let rows = edit.preview_rows.borrow();
    let target = if tx.focus_within("tanda-search") {
        if down {
            rows.iter().find(|row| matches!(row, PreviewRow::Result(_)))
        } else {
            rows.iter().rev().find(|row| matches!(row, PreviewRow::Draft(_)))
        }
    } else if let Some(current) = PreviewRow::focused(tx) {
        let Some(i) = rows.iter().position(|row| *row == current) else { return false };
        rows.get(if down { (i + 1).min(rows.len() - 1) } else { i.saturating_sub(1) })
    } else if tx.focused().is_none() || tx.focus_within(EDIT_TRACKS) || tx.focus_within("close") {
        if down { rows.first() } else { rows.last() }
    } else {
        None
    };
    let Some(target) = target else { return false };
    target.focus(edit, tx);
    true
}

fn track_section_heading(kit: &rune_kit::Kit, label: &str) -> El {
    text(label)
        .font(TextStyle {
            size: kit.ty.body_medium.size * 1.2,
            weight: 700.0,
            ..kit.ty.body_medium
        })
        .color(kit.c.text_base)
}

fn editor_tracks(app: &App, form: &TandaForm, edit: &TandaEditor, popups: &mut Vec<El>) -> El {
    let kit = &app.dialog_kit();
    let lang = app.language();
    let Ok((catalog, _)) = &app.catalog else {
        return el();
    };
    let count = form.tracks.len();
    let remove = remove_track_label(lang);
    let reorder = lang.tr(
        "Drag to reorder",
        "Faire glisser pour changer l’ordre",
        "Arrastra para cambiar el orden",
    );
    let viewport = edit.viewport.bind(
        col()
            .key(EDIT_TRACKS)
            .focusable(true)
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .scroll(ScrollSpec::default())
            .children(form.tracks.iter().enumerate().map(|(index, &id)| {
                let track = catalog.find_track(id);
                let background = track.filter(|track| app.track_scheduled(track))
                    .map(|_| ui::scheduled_background(kit.c.layer_01));
                let scheduled_kit = background.map(|color| app.surface_kit(color));
                let kit = scheduled_kit.as_ref().unwrap_or(kit);
                let color = edit.track_color.unwrap_or_else(|| track.and_then(|track| track.color));
                let moving = edit.drag.as_ref().is_some_and(|drag| drag.from == index);
                let selected = edit.draft_range.is_some_and(|(a, b)| (a.min(b)..=a.max(b)).contains(&index));
                let description = row()
                    .key("tanda-draft-track-description")
                    .grow(1.0)
                    .min_w(0.0)
                    .h_full()
                    .center_y()
                    .gap(6.0)
                    .children(color.map(|color| track_color::swatch(color, kit.c.text_base)))
                    .child(track_text(app, kit, track, false));
                let description = if count > 1 {
                    description
                        .cursor(if moving { Cursor::Grabbing } else { Cursor::Grab })
                        .help(reorder)
                        .on_drag(drag_track)
                } else {
                    description
                };
                let target = edit
                    .drag
                    .as_ref()
                    .and_then(|drag| drag.target)
                    .filter(|&(anchor, _)| anchor == index);
                PreviewRow::actions()
                    .key(PreviewRow::Draft(index).key())
                    .border(if selected { 2.0 } else { 0.0 }, kit.c.border_focus)
                    .w_full()
                    .h(TRACK_HEIGHT)
                    .center_y()
                    .gap(6.0)
                    .px(4.0)
                    .radius(4.0)
                    .fill(background.unwrap_or(Color::TRANSPARENT))
                    .opacity(if moving { 0.55 } else { 1.0 })
                    .child(PreviewRow::Draft(index).selectable(description))
                    .child(music_ui::track_details_button(
                        app,
                        kit,
                        format!("tanda-draft-details-{index}"),
                        id,
                    ))
                    .children(crate::track_audio_ui::track_button_in_list(
                        app, id, "track-audio-settings-button", ControlSize::Regular,
                        Some(track_edit::TrackList::TandaDraft { row: index }),
                    ))
                    .child(track_preview_button(
                        app,
                        &app.kit,
                        id,
                        track,
                        Some(PreviewList::Draft(
                            form.original.as_ref().map(|tanda| tanda.id),
                        )),
                        ControlSize::Regular,
                    ).focus_on_press())
                    .child(
                        IconButton::new(kit.glyph.close)
                            .label(remove)
                            .help(remove)
                            .variant(IconButtonVariant::Ghost)
                            .on_press(move |app: &mut App| {
                                if let Some(form) = &app.music.tanda_form {
                                    if form.tracks.get(index) == Some(&id) {
                                        let mut tracks = form.tracks.clone();
                                        tracks.remove(index);
                                        change_editor_tracks(app, tracks);
                                    }
                                }
                            })
                            .build(kit)
                            .no_press_on_return()
                            .key("remove"),
                    )
                    .children(target.map(|(_, after)| {
                        el().absolute(0.0, if after { TRACK_HEIGHT - 2.0 } else { 0.0 })
                            .w_full()
                            .h(2.0)
                            .fill(kit.c.text_accent)
                            .a11y_hidden()
                    }))
            })),
    );
    let tracks_label = lang.tr(
        "Tracks in the tanda",
        "Morceaux de la tanda",
        "Temas de la tanda",
    );
    let duration = crate::audio_ui::duration_label(
        app.audio.tanda_duration(form.tracks.iter().map(|&id| catalog.find_track(id))),
    );
    let current = col()
        .w_full()
        .h(32.0 + count.clamp(1, 4) as f32 * TRACK_HEIGHT)
        .shrink()
        .min_h(0.0)
        .gap(6.0)
        .child(
            row()
                .w_full()
                .center_y()
                .gap(12.0)
                .child(track_section_heading(kit, tracks_label))
                .child(text(format!("({count}) · {duration}")).font(kit.ty.body).color(kit.c.text_muted))
                .children((form.original.is_none() && !form.name.text.trim().is_empty()).then(|| {
                    text(&form.name.text)
                        .key("tanda-draft-title")
                        .font(kit.ty.body)
                        .color(kit.c.text_muted)
                        .max_lines(1)
                        .min_w(0.0)
                        .shrink()
                        .help(&form.name.text)
                })),
        )
        .child(if count == 0 {
            let message = if form.original.is_none() {
                lang.tr(
                    "Add tracks from the library to suggest a title, type and main orchestra.",
                    "Ajoutez des morceaux de la bibliothèque pour suggérer un titre, un type et un orchestre principal.",
                    "Añade temas de la biblioteca para sugerir un título, un tipo y una orquesta principal.",
                )
            } else {
                lang.tr("No tracks", "Aucun morceau", "Ningún tema")
            };
            ui::copy(message, kit).wrap()
        } else {
            viewport
                .scroll_bar_styled(ScrollBarStyle::from_kit(kit).always_visible())
                .grow(1.0)
                .min_h(0.0)
        });
    col()
        .w_full()
        .gap(12.0)
        .child(current)
        .child(el().w_full().h(1.0).fill(kit.c.border_base).a11y_hidden())
        .child(search(app, catalog, form, edit, popups))
}

fn editor_equalizer(app: &App, edit: &TandaEditor) -> El {
    let kit = &app.dialog_kit();
    let lang = app.language();
    col()
        .w_full()
        .max_w(640.0)
        .gap(12.0)
        .child(
            Checkbox::new(edit.use_equalizer)
                .label(lang.tr(
                    "Use the tanda equalizer",
                    "Utiliser l’égaliseur de la tanda",
                    "Usar el ecualizador de la tanda",
                ))
                .on_toggle(|app: &mut App| {
                    if let Some(edit) = app.music.tanda_form.as_mut().and_then(|form| form.editor.as_mut()) {
                        edit.use_equalizer = !edit.use_equalizer;
                    }
                })
                .build(kit)
                .key("tanda-equalizer-enabled"),
        )
        .child(ui::copy(lang.tr(
            "When enabled, this equalizer applies to every track played as part of this tanda. Otherwise, each track uses its own equalizer.",
            "Une fois activé, cet égaliseur s’applique à tous les morceaux joués dans cette tanda. Sinon, chaque morceau utilise son propre égaliseur.",
            "Al activarlo, este ecualizador se aplica a todos los temas que se reproducen en esta tanda. Si está desactivado, cada tema usa su propio ecualizador.",
        ), kit).wrap())
        .children(edit.use_equalizer.then(|| {
            col()
                .w_full()
                .gap(12.0)
                .child(track_audio_ui::equalizer_sliders(
                    app,
                    ["track-eq-bass", "track-eq-mid", "track-eq-treble"],
                    edit.gains,
                    320.0,
                    |app, band, gain, _| {
                        if let Some(edit) = app.music.tanda_form.as_mut().and_then(|form| form.editor.as_mut()) {
                            edit.gains[band] = gain;
                        }
                    },
                ))
                .child(row().child(
                    ui::action(lang.tr("Reset to 0 dB", "Remettre à 0 dB", "Restablecer a 0 dB"))
                        .variant(ButtonVariant::Outline)
                        .disabled(edit.gains == [0; 3])
                        .on_press(|app: &mut App| {
                            if let Some(edit) = app.music.tanda_form.as_mut().and_then(|form| form.editor.as_mut()) {
                                edit.gains = [0; 3];
                            }
                        })
                        .build(kit)
                        .key("tanda-equalizer-reset"),
                ))
        }))
}

fn drag_track(app: &mut App, drag: &mut Drag, tx: &mut Tx) {
    let Some(form) = &mut app.music.tanda_form else {
        return;
    };
    let Some(edit) = &mut form.editor else {
        return;
    };
    let [x, y] = drag.window_point();
    let [left, top, width, height] = edit.viewport.rect.get();
    let target = if (left..left + width).contains(&x) && (top..top + height).contains(&y) {
        let offset = y - top + edit.viewport.scroll.get().offset[1];
        let index = (offset / TRACK_HEIGHT) as usize;
        (index < form.tracks.len()).then_some((index, offset % TRACK_HEIGHT >= TRACK_HEIGHT / 2.0))
    } else {
        None
    };
    let moved = drag.dx.hypot(drag.dy) > 4.0;
    match drag.phase {
        Phase::Down => edit.drag = target.map(|(from, _)| TrackDrag { from, target: None }),
        Phase::Move => {
            if let Some(state) = &mut edit.drag {
                state.target = target.filter(|&(index, _)| moved && index != state.from);
                if moved {
                    edit.viewport.scroll_near_edge(EDIT_TRACKS, [x, y], tx);
                }
            }
        }
        Phase::Up => {
            if let Some(state) = edit.drag.take() {
                if let Some((anchor, after)) = target.filter(|&(index, _)| {
                    moved && !drag.cancelled() && state.from < form.tracks.len() && index != state.from
                }) {
                    let mut tracks = form.tracks.clone();
                    let track = tracks.remove(state.from);
                    tracks.insert(state.destination(anchor, after), track);
                    change_editor_tracks(app, tracks);
                    tx.focus(EDIT_TRACKS, false);
                }
            }
        }
    }
}

fn rank_matches(tracks: &[Track], matches: &mut [usize], draft: &[&Track]) {
    if draft.is_empty() {
        return;
    }
    // Keep library order for ties. Each track in the tanda has one vote per criterion.
    matches.sort_by_cached_key(|&index| {
        let candidate = &tracks[index];
        let mut types = 0;
        let mut orchestras = 0;
        let mut voices = 0;
        let mut year_distance = 0_u64;
        let mut added = false;
        for track in draft {
            added |= candidate.id == track.id;
            if candidate.track_type == track.track_type && !track.track_type.is_empty() {
                types += 1;
            }
            if candidate.primary_orchestra_id == track.primary_orchestra_id
                && !track.primary.is_empty()
                && !track.primary.eq_ignore_ascii_case(crate::library::UNKNOWN_ORCHESTRA)
            {
                orchestras += 1;
            }
            if candidate.is_instrumental() == track.is_instrumental() {
                voices += 1;
                if track.is_instrumental() || track.singers.iter().any(|s| candidate.singers.contains(s)) {
                    voices += 1;
                }
            }
            if let Some(year) = track.year {
                year_distance += u64::from(candidate.year.map_or(u32::MAX, |y| y.abs_diff(year)));
            }
        }
        (added, -types, -orchestras, -voices, year_distance)
    });
}

fn search(
    app: &App,
    catalog: &Catalog,
    form: &TandaForm,
    edit: &TandaEditor,
    popups: &mut Vec<El>,
) -> El {
    let kit = &app.dialog_kit();
    let lang = app.language();
    let label = lang.tr(
        "Search the library",
        "Rechercher dans la bibliothèque",
        "Buscar en la biblioteca",
    );
    let words = catalog::search_words(&edit.query.text);
    let mut types = BTreeSet::new();
    let mut orchestras = BTreeSet::new();
    let mut tags = BTreeSet::new();
    let mut matches = Vec::new();
    for (index, track) in catalog.music_tracks.iter().enumerate() {
        types.insert(&track.track_type);
        orchestras.extend(&track.orchestra_names);
        tags.extend(&track.tags);
        if edit
            .search_type
            .as_ref()
            .is_none_or(|ty| ty == &track.track_type)
            && edit
                .search_orchestra
                .as_ref()
                .is_none_or(|name| track.orchestra_names.contains(name))
            && edit
                .search_tag
                .as_ref()
                .is_none_or(|tag| track.tags.contains(tag))
            && (!edit.search_instrumentals || track.is_instrumental())
            && track.matches_search(&words)
        {
            matches.push(index);
        }
    }
    let draft: Vec<_> = form.tracks.iter().filter_map(|&id| catalog.find_track(id)).collect();
    rank_matches(&catalog.music_tracks, &mut matches, &draft);
    let mut filter = |key,
                      labels,
                      names: Vec<String>,
                      current: &Option<String>,
                      width,
                      field: fn(&mut TandaEditor) -> &mut Option<String>| {
        let change = move |app: &mut App, choice| {
            if let Some(editor) = app.music.tanda_form.as_mut().and_then(|form| form.editor.as_mut())
            {
                *field(editor) = choice;
                editor.search_filter_revision += 1;
            }
        };
        let picker = if key == "tanda-search-orchestra" {
            ui::search_name_select(app, key, labels, names, current.as_deref(), change)
                .width(width)
                .build(kit, popups)
        } else {
            ui::name_select(app, key, labels, names, current, change)
                .width(width)
                .build(kit, popups)
        };
        picker.shrink().min_w(0.0)
    };
    let result_key = format!("{SEARCH_RESULTS}-{}", edit.search_filter_revision);
    let query_result_key = result_key.clone();
    let query = TextInput::new(&edit.query)
        .label(label)
        .placeholder(lang.tr(
            "Title, orchestra, singer, tag",
            "Titre, orchestre, chanteur, tag",
            "Título, orquesta, cantante, etiqueta",
        ))
        .width(None)
        .on_edit(|app: &mut App| {
            &mut app
                .music
                .tanda_form
                .as_mut()
                .unwrap()
                .editor
                .as_mut()
                .unwrap()
                .query
        })
        .on_change(move |_: &mut App, tx| tx.scroll_to_instant(query_result_key.clone(), 0.0, 0.0))
        .build(&app.field_kit(kit, Role::Search))
        .key("tanda-search");
    let panel = col()
        .w_full()
        .h(0.0)
        .grow(1.0)
        .min_h(112.0)
        .gap(6.0)
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .gap(8.0)
                .child(track_section_heading(kit, lang.tr(
                    "Add to the tanda", "Ajouter dans la tanda", "Añadir a la tanda",
                )))
                .child(
                    ui::instrumentals_checkbox(kit, lang, edit.search_instrumentals, |app| {
                        if let Some(editor) = app
                            .music
                            .tanda_form
                            .as_mut()
                            .and_then(|form| form.editor.as_mut())
                        {
                            editor.search_instrumentals = !editor.search_instrumentals;
                            editor.search_filter_revision += 1;
                        }
                    })
                    .key("tanda-search-instrumentals"),
                ),
        )
        .child(
            row()
                .w_full()
                .center_y()
                .gap(8.0)
                .child(col().w(0.0).grow(1.0).min_w(100.0).child(query))
                .child(filter(
                    "tanda-search-type",
                    (
                        lang.tr("Type", "Type", "Tipo"),
                        lang.tr("All types", "Tous les types", "Todos los tipos"),
                    ),
                    ui::type_names(types.into_iter().cloned(), &edit.search_type),
                    &edit.search_type,
                    122.0,
                    |edit| &mut edit.search_type,
                ))
                .child(filter(
                    "tanda-search-orchestra",
                    (
                        lang.tr("Orchestra", "Orchestre", "Orquesta"),
                        lang.tr("All orchestras", "Tous les orchestres", "Todas las orquestas"),
                    ),
                    form.orchestras
                        .iter()
                        .filter(|(_, name)| orchestras.contains(name))
                        .map(|(_, name)| name.clone())
                        .collect(),
                    &edit.search_orchestra,
                    158.0,
                    |edit| &mut edit.search_orchestra,
                ))
                .child(filter(
                    "tanda-search-tag",
                    ui::tag_labels(lang),
                    tags.into_iter().cloned().collect(),
                    &edit.search_tag,
                    138.0,
                    |edit| &mut edit.search_tag,
                )),
        );
    {
        let mut rows = edit.preview_rows.borrow_mut();
        rows.clear();
        rows.extend(form.tracks.iter().enumerate().filter_map(|(i, &id)| {
            catalog.find_track(id).is_some_and(Track::can_find_file).then_some(PreviewRow::Draft(i))
        }));
        rows.extend(matches.iter().filter_map(|&i| {
            let track = &catalog.music_tracks[i];
            track.can_find_file().then_some(PreviewRow::Result(track.id))
        }));
    }
    if matches.is_empty() {
        return panel.child(ui::copy(
            lang.tr(
                "No matching tracks",
                "Aucun morceau correspondant",
                "No hay temas que coincidan",
            ),
            kit,
        ));
    }
    let matches = Rc::new(matches);
    let keys = matches.clone();
    let selected: HashSet<_> = form.tracks.iter().copied().collect();
    let results = col()
        .key(result_key)
        .grow(1.0)
        .min_h(0.0)
        .w_full()
        .scroll(ScrollSpec::default())
        .child(
            col()
                .w_full()
                .growth(rune::GrowthSpec::default())
                .virtual_rows(
                    matches.len(),
                    SEARCH_HEIGHT,
                    move |app: &App, i| {
                        let (catalog, _) = app.catalog.as_ref().unwrap();
                        Cow::Owned(PreviewRow::Result(catalog.music_tracks[keys[i]].id).key())
                    },
                    move |app: &App, i| {
                        let kit = &app.dialog_kit();
                        let (catalog, _) = app.catalog.as_ref().unwrap();
                        let track = &catalog.music_tracks[matches[i]];
                        let id = track.id;
                        let added = selected.contains(&id);
                        let label = if added {
                            lang.tr("Added", "Ajouté", "Añadido")
                        } else {
                            lang.tr("Add", "Ajouter", "Añadir")
                        };
                        PreviewRow::actions()
                            .w_full()
                            .h(SEARCH_HEIGHT)
                            .center_y()
                            .gap(6.0)
                            .pr(4.0)
                            .child(PreviewRow::Result(id).selectable(track_text(app, kit, Some(track), false)))
                            .child(music_ui::track_details_button(
                                app,
                                kit,
                                format!("tanda-result-details-{id}"),
                                id,
                            ))
                            .children(crate::track_audio_ui::track_button(
                                app, id, "track-audio-settings-button", ControlSize::Regular,
                            ))
                            .child(track_preview_button(
                                app,
                                &app.kit,
                                id,
                                Some(track),
                                None,
                                ControlSize::Regular,
                             ).focus_on_press())
                            .child(
                                IconButton::new(if added { kit.glyph.check } else { &ADD_ICON })
                                    .control_size(ControlSize::Regular)
                                    .label(format!("{label} : {}", track_title(Some(track), lang)))
                                    .help(label)
                                    .disabled(added)
                                     .on_press(move |app: &mut App| add_to_draft(app, id))
                                    .build(kit)
                                    .key("add"),
                            )
                    },
                ),
        );
    panel.child(
        results
            .scroll_bar_styled(ScrollBarStyle::from_kit(kit).always_visible())
            .grow(1.0)
            .min_h(0.0),
    )
}

fn add_to_draft(app: &mut App, id: i64) {
    if let Some(form) = &app.music.tanda_form {
        if !form.tracks.contains(&id) {
            let mut tracks = form.tracks.clone();
            tracks.push(id);
            change_editor_tracks(app, tracks);
        }
    }
}

fn untitled(lang: Language) -> &'static str {
    lang.tr("Untitled", "Sans titre", "Sin título")
}

fn track_title(track: Option<&Track>, lang: Language) -> &str {
    track
        .map(|track| track.title.as_str())
        .filter(|title| !title.is_empty())
        .unwrap_or_else(|| untitled(lang))
}

#[derive(Clone, Copy)]
enum PreviewList {
    Saved(i64),
    Draft(Option<i64>),
}

pub(crate) fn palette_track_preview(
    app: &App,
    kit: &rune_kit::Kit,
    tanda: i64,
    id: i64,
    track: Option<&Track>,
) -> El {
    track_preview_button(app, kit, id, track, Some(PreviewList::Saved(tanda)), ControlSize::Small)
}

pub(crate) fn preview_saved_track(app: &mut App, tanda: i64, id: i64) {
    let preview = PreviewTrack { id, playlist_entry: None, as_cortina: false };
    preview_row(app, preview, PreviewSource::TandaTrack(Some(tanda), preview), Some(PreviewList::Saved(tanda)));
}

fn preview_row(app: &mut App, preview: PreviewTrack, source: PreviewSource, list: Option<PreviewList>) {
    let Ok((catalog, settings)) = &app.catalog else { return };
    let Some(track) = catalog.find_track(preview.id) else { return };
    if let Some(list) = list {
        let tanda = match list {
            PreviewList::Saved(id) => Some(id),
            PreviewList::Draft(_) => None,
        };
        let tracks = track_order(app, tanda).unwrap_or_default().iter()
            .map(|&id| PreviewTrack { id, ..preview }).collect::<Vec<_>>();
        app.audio.preview_list_track(settings, catalog, track, preview, source, tracks);
    } else {
        app.audio.search(settings, catalog, track, PlaybackMode::Preview, None);
    }
}

fn track_preview_button(
    app: &App,
    kit: &rune_kit::Kit,
    id: i64,
    track: Option<&Track>,
    list: Option<PreviewList>,
    size: ControlSize,
) -> El {
    let lang = app.language();
    let label = lang.tr("Preview", "Préécouter", "Preescuchar");
    let preview = PreviewTrack {
        id,
        playlist_entry: None,
        as_cortina: false,
    };
    let source = list.map_or(PreviewSource::Track(preview), |list| {
        let tanda = match list {
            PreviewList::Saved(id) => Some(id),
            PreviewList::Draft(original) => original,
        };
        PreviewSource::TandaTrack(tanda, preview)
    });
    let (glyph, label, _) = app.audio.preview_action(source, lang, label, label);
    IconButton::new(glyph)
        .control_size(size)
        .variant(IconButtonVariant::Neutral)
        .label(format!("{label} : {}", track_title(track, lang)))
        .help(label)
        .disabled(!track.is_some_and(Track::can_find_file))
        .on_press(move |app: &mut App| preview_row(app, preview, source, list))
        .build(kit)
        .key("preview")
}

fn track_text(app: &App, kit: &rune_kit::Kit, track: Option<&Track>, in_card: bool) -> El {
    let lang = app.language();
    let title = track.map(|t|t.display_title(lang)).unwrap_or_else(||track_title(track,lang).to_owned());
    let missing = track.is_some_and(Track::missing_file);
    let ink = if missing {
        kit.c.danger.fg
    } else {
        kit.c.text_base
    };
    let title = if missing {
        format!("{} — {title}", ui::missing_file_label(lang))
    } else {
        title.to_owned()
    };
    let editor_lines = track.filter(|_| !in_card).map(|t| ui::track_lines(t, lang, &title));
    let previewing = track.is_some_and(|track| app.music.is_previewing(track, None));
    if let Some(track) = track.filter(|_| in_card && matches!(app.music.tanda_columns, Some(1 | 2))) {
        let (heading, details) = ui::track_lines(track, lang, &title);
        let duration = crate::audio_ui::duration_label(app.audio.track_duration(track));
        return col()
            .grow(1.0).min_w(0.0).shrink().gap(3.0)
            .child(row().center_y().gap(6.0)
                .children(previewing.then(|| ui::track_preview_indicator(kit, lang)))
                .child(text(&heading).font(kit.ty.body).color(ink)
                    .spans(vec![rune::Span::new(0, title.len()).bold()])
                    .wrap().min_w(0.0).shrink().help(heading))
                .children(track_audio_ui::modified_label(app, kit, track.audio != catalog::TrackAudio::default())))
            .child(text(format!("{details}  {duration}")).font(kit.ty.ui)
                .color(if missing { ink } else { kit.c.text_muted }).wrap());
    }
    let title_text = text(&title)
        .font(kit.ty.body_medium)
        .color(ink)
        .max_lines(1)
        .help(&title);
    let heading = if let Some(track) = track.filter(|_| in_card) {
        let instrumental = track.is_instrumental();
        let singers = if instrumental {
            lang.tr("Instr.", "instru", "Instr.").to_owned()
        } else {
            track.singer_credit(lang)
        };
        let singers_text = text(format!(" · {singers}"))
            .font(kit.ty.body)
            .color(ink)
            .max_lines(1)
            .help(&singers);
        let singers_text = if instrumental {
            singers_text
        } else {
            singers_text.min_w(48.0).shrink()
        };
        row().center_y().child(title_text.shrink()).child(singers_text)
    } else if let Some((heading, _)) = &editor_lines {
        text(heading)
            .font(kit.ty.body)
            .color(ink)
            .spans(vec![rune::Span::new(0, title.len()).bold()])
            .max_lines(1)
            .help(heading)
    } else {
        title_text
    };
    let year = track.and_then(|track| track.year);
    let details = track.and_then(|track| {
        let details = if in_card {
            track.orchestra_names
                .iter()
                .map(String::as_str)
                .filter(|name| *name != track.primary)
                .collect::<Vec<_>>()
                .join(" · ")
        } else {
            editor_lines?.1
        };
        (!details.is_empty()).then(|| {
            text(&details)
                .font(if in_card { kit.ty.text_small } else { kit.ty.body })
                .color(if missing { kit.c.danger.fg } else { kit.c.text_muted })
                .max_lines(1)
                .help(details)
        })
    });
    let modified = track.and_then(|track| {
        crate::track_audio_ui::modified_label(app, kit, track.audio != catalog::TrackAudio::default())
    });
    let duration = track.map(|track| crate::audio_ui::duration_label(app.audio.track_duration(track)));
    let first_line = row()
        .center_y()
        .gap(6.0)
        .children(previewing.then(|| ui::track_preview_indicator(kit, lang)))
        .child(heading.grow(1.0).min_w(0.0).shrink());
    if in_card {
        let bpm = track.and_then(|track| ui::playback_bpm_label(track.bpm, track.audio.speed));
        col()
            .grow(1.0)
            .min_w(0.0)
            .shrink()
            .child(
                first_line
                    .w_full()
                    .children(details.map(|details| details.max_w(96.0).shrink()))
                    .children(year.map(|year| {
                        text(year.to_string())
                            .font(kit.ty.text_small)
                            .color(kit.c.text_muted)
                    }))
                    .children(modified.map(|label| label.max_lines(1).shrink()))
                    .children(
                        track.map(|track| music_ui::compact_rating_summary(app, kit, track.rating)),
                    ),
            )
            .child(
                row().center_y().gap(6.0)
                    .children(bpm.map(|bpm| text(bpm).font(kit.ty.text_small).color(kit.c.text_muted)))
                    .children(duration.map(|duration| {
                        text(duration).key("tanda-track-duration").font(kit.ty.text_small).color(kit.c.text_muted)
                    })),
            )
    } else {
        col()
            .grow(1.0)
            .shrink()
            .gap(2.0)
            .child(
                first_line
                    .children(modified)
                    .children(track.map(|track| music_ui::rating_summary(app, kit, track.rating))),
            )
            .child(row().center_y().gap(6.0)
                .children(details.map(|details| details.shrink().min_w(0.0)))
                .children(duration.map(|duration| {
                    text(duration).key("tanda-track-duration").font(kit.ty.body).color(kit.c.text_muted)
                })))
    }
}

fn ranked_orchestra_label(name: &str, rank: Option<i64>) -> String {
    match rank {
        Some(1) => format!("A · {name}"),
        Some(2) => format!("B · {name}"),
        Some(3) => format!("C · {name}"),
        Some(4) => format!("D · {name}"),
        _ => name.to_owned(),
    }
}

fn orchestra_select<'a>(
    app: &'a App,
    layers: &mut Vec<El>,
    tandas: impl Iterator<Item = &'a Tanda>,
) -> El {
    let lang = app.language();
    let selected = &app.music.tanda_filters.orchestra;
    let current = match selected {
        OrchestraFilter::Named(name) => app
            .music
            .tandas
            .iter()
            .find(|tanda| tanda.orchestra.as_ref() == Some(name)),
        _ => None,
    };
    let names: Vec<_> = tandas
        .chain(current)
        .filter_map(|tanda| {
            Some((
                tanda.orchestra_modern,
                tanda.orchestra_rank.unwrap_or(i64::MAX),
                tanda.orchestra.as_ref()?.to_ascii_lowercase(),
                tanda.orchestra.clone()?,
            ))
        })
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let all = lang.tr(
        "All orchestras",
        "Tous les orchestres",
        "Todas las orquestas",
    );
    let instrumental = lang.tr("Instrumental", "Instrumentales", "Instrumentales");
    let options = [instrumental.to_owned(), all.to_owned()]
        .into_iter()
        .chain(
            names
                .iter()
                .map(|(_, rank, _, name)| ranked_orchestra_label(name, Some(*rank))),
        )
        .collect();
    let selected = match selected {
        OrchestraFilter::Instrumental => 0,
        OrchestraFilter::All => 1,
        OrchestraFilter::Named(name) => {
            names.iter().position(|(_, _, _, n)| n == name).map_or(1, |i| i + 2)
        }
    };
    ui::search_select(
        app,
        "tandas-orchestra-filter",
        lang.tr("Orchestra", "Orchestre", "Orquesta"),
        options,
        Some(selected),
        all,
        move |app, index| {
            app.music.tanda_filters.orchestra = match index {
                0 => OrchestraFilter::Instrumental,
                1 => OrchestraFilter::All,
                _ => OrchestraFilter::Named(names[index - 2].3.clone()),
            };
        },
    )
    .width(220.0)
    .build(&app.kit, layers)
}

fn columns_control(app: &App, layers: &mut Vec<El>) -> El {
    let lang = app.language();
    let label = lang.tr("Tanda columns", "Nombre de colonnes", "Número de columnas");
    let auto = lang.tr("Auto columns", "Colonnes auto", "Columnas auto");
    let mut options = vec![auto.to_owned(), lang.tr("1 column", "1 colonne", "1 columna").to_owned()];
    options.extend((2..=6).map(|n| format!("{n} {}", lang.tr("columns", "colonnes", "columnas"))));
    ui::select_tx(
        app, "tandas-columns", label, options, Some(app.music.tanda_columns.unwrap_or(0)), auto,
        |app, index, tx| {
            let columns = (index != 0).then_some(index);
            if app.music.tanda_columns != columns {
                app.music.tanda_columns = columns;
                tx.scroll_to_instant(TANDAS_SCROLL, 0.0, 0.0);
            }
        },
    )
    .appearance(SelectAppearance::Field)
    .width(144.0)
    .build(&app.kit, layers)
    .help(label)
}

fn sort_control(app: &App, layers: &mut Vec<El>, in_folder: bool, selected: TandaSort) -> El {
    let lang = app.language();
    let label = lang.tr("Sort tandas", "Trier les tandas", "Ordenar las tandas");
    let options = if in_folder {
        &TandaSort::OPTIONS[..]
    } else {
        &TandaSort::OPTIONS[..TandaSort::FolderAddition as usize]
    };
    ui::select_tx(
        app,
        "tandas-sort",
        label,
        options
            .iter()
            .map(|sort| sort.label(lang).to_owned())
            .collect(),
        options.iter().position(|&sort| sort == selected),
        TandaSort::default().label(lang),
        move |app, index, tx| {
            let sort = options[index];
            if app.music.tanda_filters.sort != sort {
                app.music.tanda_filters.sort = sort;
                tx.scroll_to_instant(TANDAS_SCROLL, 0.0, 0.0);
            }
        },
    )
    .appearance(SelectAppearance::Field)
    .width(176.0)
    .build(&app.kit, layers)
    .help(label)
}

fn tanda_search_placeholder(lang: Language) -> &'static str {
    lang.tr(
        "Search by title, track, orchestra, singer, or tag",
        "Rechercher par titre, morceau, orchestre, chanteur ou tag",
        "Buscar por título, tema, orquesta, cantante o etiqueta",
    )
}

fn create_menu(app: &App, layers: &mut Vec<El>) -> El {
    let lang = app.language();
    let label = lang.tr("Add a tanda", "Ajouter une tanda", "Añadir una tanda");
    let open = app.music.tanda_create_menu;
    if open {
        Menu::new("tandas-create")
            .label(label)
            .open(true)
            .placement(Placement::BottomEnd)
            .on_close(|app: &mut App| app.music.tanda_create_menu = false)
            .item(
                MenuItem::new(create_label(lang))
                    .key("tandas-create-manual")
                    .shortcut(app.commands.label(ui::commands::Action::Create))
                    .on_select(new_empty),
            )
            .item(
                MenuItem::new(generation::label(lang))
                    .key("tandas-create-automatic")
                    .on_select(generation::open),
            )
            .build(&app.menu_kit(), layers);
    }
    ui::action(label)
        .icon(&ADD_ICON)
        .variant(ButtonVariant::Submit)
        .on_press(move |app: &mut App| {
            app.music.tanda_create_menu = !open;
            app.open_select = None;
        })
        .build(&app.kit)
        .key("tandas-create-trigger")
        .has_popup(HasPopup::Menu)
        .expanded(open)
}

fn search_controls<'a>(
    app: &'a App,
    layers: &mut Vec<El>,
    tandas: impl Iterator<Item = &'a Tanda> + Clone,
    searching: bool,
    compact: bool,
) -> El {
    let kit = &app.kit;
    let lang = app.language();
    let filters = &app.music.tanda_filters;
    let empty = app.music.tandas.is_empty();
    let search = (!empty).then(|| {
        ui::search_bar(
            app,
            "tandas-search",
            &filters.query,
            lang.tr("Tanda search", "Recherche de tandas", "Búsqueda de tandas"),
            if compact {
                lang.tr("Search tandas", "Rechercher des tandas", "Buscar tandas")
            } else {
                tanda_search_placeholder(lang)
            },
            |s| &mut s.music.tanda_filters.query,
        )
    });
    let (inline_search, stacked_search) = if compact {
        (None, search)
    } else {
        (search, None)
    };
    let toolbar = row()
        .w_full()
        .center_y()
        .gap(8.0)
        .children(inline_search.map(|search| search.w(0.0).grow(1.0).min_w(0.0)))
        .children((!empty).then(|| {
            ui::instrumentals_checkbox(kit, lang, filters.instrumentals, |s| {
                let filters = &mut s.music.tanda_filters;
                filters.instrumentals = !filters.instrumentals;
            })
            .key("tandas-instrumentals-filter")
        }))
        .children((!empty).then(|| {
            ui::advanced_search_button(app, filters.advanced, filters.is_constrained(), |s| {
                let filters = &mut s.music.tanda_filters;
                filters.advanced = !filters.advanced;
            })
            .key("tandas-advanced-search")
        }))
        .child(create_menu(app, layers));
    let toolbar = if let Some(search) = stacked_search {
        col()
            .w_full()
            .gap(8.0)
            .child(search.w_full())
            .child(toolbar.flex_wrap())
    } else {
        toolbar
    };
    if empty || !filters.advanced {
        return toolbar;
    }
    let types: BTreeSet<_> = tandas
        .clone()
        .map(|tanda| tanda.musical_type.clone())
        .collect();
    let tags: BTreeSet<_> = tandas
        .clone()
        .flat_map(|tanda| tanda.tags.iter().cloned())
        .collect();
    let ratings = searching.then(|| tandas.clone().map(|tanda| tanda.rating.unwrap_or(0)).collect());
    let type_label = lang.tr("Type", "Type", "Tipo");
    let (tag_label, all_tags) = ui::tag_labels(lang);
    let labeled = |label, control| ui::filter_field(kit, label, control);
    col()
        .w_full()
        .gap(8.0)
        .child(toolbar)
        .child(
            crate::motion::rise(row().key("tandas-filters-panel"), -5.)
                .w_full()
                .items_end()
                .flex_wrap()
                .gap(12.0)
                .child(labeled(
                    lang.tr("Orchestra", "Orchestre", "Orquesta"),
                    orchestra_select(app, layers, tandas),
                ))
                .child(labeled(
                    type_label,
                    ui::name_select(
                        app,
                        "tandas-type-filter",
                        (
                            type_label,
                            lang.tr("All types", "Tous les types", "Todos los tipos"),
                        ),
                        ui::type_names(types, &filters.musical_type),
                        &filters.musical_type,
                        |s, value| s.music.tanda_filters.musical_type = value,
                    )
                    .build(kit, layers),
                ))
                .child(labeled(
                    tag_label,
                    ui::name_select(
                        app,
                        "tandas-tag-filter",
                        (tag_label, all_tags),
                        tags,
                        &filters.tag,
                        |s, value| s.music.tanda_filters.tag = value,
                    )
                    .build(kit, layers),
                ))
                .child(labeled(
                    lang.tr("Rating", "Note", "Puntuación"),
                    ui::rating_select(
                        app,
                        "tandas-rating-filter",
                        SelectAppearance::Field,
                        filters.stars,
                        ratings.as_ref(),
                        |s, stars| s.music.tanda_filters.stars = stars,
                    )
                    .width(144.0)
                    .build(kit, layers),
                ))
                .child(
                    ui::reset_filters_button(app, |s| {
                        let filters = &mut s.music.tanda_filters;
                        filters.orchestra = OrchestraFilter::All;
                        filters.instrumentals = false;
                        filters.musical_type = None;
                        filters.tag = None;
                        filters.stars = None;
                    })
                    .key("tandas-reset-filters"),
                ),
        )
}

fn track_index(catalog: &Catalog) -> HashMap<i64, usize> {
    catalog.tracks.iter()
        .chain(&catalog.music_tracks)
        .enumerate()
        .map(|(index, track)| (track.id, index))
        .collect()
}

fn indexed_track<'a>(
    catalog: &'a Catalog,
    indices: &HashMap<i64, usize>,
    id: i64,
) -> Option<&'a Track> {
    let index = *indices.get(&id)?;
    match index.checked_sub(catalog.tracks.len()) {
        Some(index) => catalog.music_tracks.get(index),
        None => catalog.tracks.get(index),
    }
}

pub(crate) fn view(app: &App, cx: &Cx<App>, layers: &mut Vec<El>) -> El {
    let list = tanda_list(app, cx, layers);
    folders::overlays(app, layers);
    row()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .children(app.catalog.is_ok().then(|| folders::sidebar(app)))
        .child(list)
}

fn tanda_list(app: &App, cx: &Cx<App>, layers: &mut Vec<El>) -> El {
    let kit = &app.kit;
    let lang = app.language();
    let mut content = col()
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .px(24.0)
        .py(16.0)
        .gap(12.0);
    let Ok((catalog, _)) = &app.catalog else {
        return content;
    };
    let filters = &app.music.tanda_filters;
    let folders = &app.music.tanda_folders;
    let in_folder = folders.selected_folder().is_some();
    let sort = filters.sort.for_scope(in_folder);
    let words = catalog::search_words(&filters.query.text);
    let mut scoped = app
        .music
        .tandas
        .iter()
        .enumerate()
        .filter(|(_, tanda)| folders.includes(tanda.id) && app.music.smart.includes(Tab::Tandas, tanda.id))
        .peekable();
    let empty_scope = scoped.peek().is_none();
    let tracks = if empty_scope { HashMap::new() } else { track_index(catalog) };
    let track_by_id = |id| indexed_track(catalog, &tracks, id);
    let mut total = 0;
    let candidates: Vec<_> = scoped
        .inspect(|_| total += 1)
        .filter(|(_, tanda)| matches_query(tanda, &words, &track_by_id))
        .collect();
    content = content.child(search_controls(
        app,
        layers,
        candidates.iter().map(|&(_, tanda)| tanda),
        !words.is_empty(),
        cx.layout_size("app-page").is_some_and(|[width, _]| width < 840.0),
    ));
    content = content.child(
        row()
            .w_full()
            .center_y()
            .gap(8.0)
            .child(
                row()
                    .center_y()
                    .gap(8.0)
                    .grow(1.0)
                    .min_w(0.0)
                    .shrink()
                    .child(
                        text(app.music.smart.heading(Tab::Tandas, lang).unwrap_or_else(|| folders.title(lang).to_owned()))
                            .font(TextStyle::new(24.0, 670.0))
                            .color(app.main_title_color())
                            .min_w(0.0)
                            .shrink()
                            .truncate()
                            .key("tandas-list-title"),
                    )
                    .child(
                        text(format!("({total})"))
                            .font(TextStyle::new(18.0, 500.0))
                            .color(kit.c.text_muted)
                            .key("tandas-list-count"),
                    ),
            )
            .child(columns_control(app, layers))
            .child(if app.music.smart.selected(Tab::Tandas) {crate::music_ui::smart::edit_button(app)} else {sort_control(app, layers, in_folder, sort)}),
    );
    if empty_scope {
        music_ui::tanda_toolbar(app, layers, &[], &tracks);
        app.commands.tanda_grid.borrow_mut().0.clear();
        let message = if app.music.smart.selected(Tab::Tandas) {
            lang.tr("No tandas match these rules.", "Aucune tanda ne correspond à ces règles.", "Ninguna tanda coincide con estas reglas.")
        } else if in_folder {
            lang.tr("This folder is empty.", "Ce dossier est vide.", "Esta carpeta está vacía.")
        } else if app.music.tandas.is_empty() {
            lang.tr("No tandas yet.", "Aucune tanda pour le moment.", "Aún no hay tandas.")
        } else {
            lang.tr("No unfiled tandas.", "Aucune tanda sans dossier.", "No hay tandas sin carpeta.")
        };
        return content.child(ui::copy(message, kit));
    }
    let mut matches: Vec<_> = candidates
        .into_iter()
        .filter(|(_, tanda)| filters.matches_filters(tanda, &track_by_id))
        .map(|(index, _)| index)
        .collect();
    if app.music.smart.selected(Tab::Tandas) {
        matches.sort_by_key(|&i| app.music.smart.rank(app.music.tandas[i].id));
    } else {
        sort.sort(&mut matches, &app.music.tandas, folders);
    }
    let toolbar = music_ui::tanda_toolbar(app, layers, &matches, &tracks);
    if matches.is_empty() {
        app.commands.tanda_grid.borrow_mut().0.clear();
        return content.child(ui::copy(
            lang.tr(
                "No tandas match the search and filters.",
                "Aucune tanda ne correspond à la recherche et aux filtres.",
                "Ninguna tanda coincide con la búsqueda y los filtros.",
            ),
            kit,
        ));
    }
    let available = cx
        .layout_size(TANDAS_SCROLL)
        .map_or(1000.0, |[width, _]| width)
        .max(1.0);
    let gap = 12.0;
    let fixed = app.music.tanda_columns;
    let columns = fixed.unwrap_or_else(|| ((available + gap) / (340.0 + gap)).floor().max(1.0) as usize);
    *app.commands.tanda_grid.borrow_mut() = (
        matches.iter().map(|&i| app.music.tandas[i].id()).collect(),
        columns,
    );
    let width = ((available + gap) / columns as f32 - gap).floor();
    let width = match fixed {
        Some(1 | 2) => width.max(240.0),
        Some(_) => width.max(148.0),
        None => width,
    };
    let grid_width = (width + gap) * columns as f32 - gap;
    // Estimate before mounting cards so scrolling never changes their column.
    // Within each column Rune stacks the cards using their actual heights.
    let mut lanes = vec![Vec::new(); columns];
    let mut heights = vec![0; columns];
    let mut positions = Vec::with_capacity(matches.len());
    let stacked = width < if matches!(fixed, Some(1 | 2)) { 590.0 } else { 320.0 };
    for index in matches {
        let tanda = &app.music.tandas[index];
        let lane = (0..columns).min_by_key(|&i| heights[i]).unwrap();
        lanes[lane].push(index);
        positions.push(lane);
        heights[lane] += if width < 340.0 { 150 } else { 96 }
            + tanda.tracks.len() * if stacked { 70 } else { 42 }
            + usize::from(!tanda.tags.is_empty()) * 20
            + usize::from(app.music.expanded_tanda_details.contains(&tanda.id)) * 60;
    }
    *app.commands.tanda_column_by_index.borrow_mut() = positions;
    let tracks = Rc::new(tracks);
    let items = col()
        .w_full()
        .min_h(0.0)
        .grow(1.0)
        .child(
            row()
                .w(grid_width.max(available))
                .gap(gap)
                .items_start()
                .children(lanes.into_iter().filter(|lane| !lane.is_empty()).map(|lane| {
                    let first = app.music.tandas[lane[0]].id;
                    let lane = Rc::new(lane);
                    let keys = lane.clone();
                    let tracks = tracks.clone();
                    col()
                        .key(format!("tanda-column-{columns}-{first}"))
                        .w(width)
                        .gap(gap)
                        .growth(GrowthSpec::default())
                        .virtual_rows(
                            lane.len(),
                            CARD_ROW_ESTIMATE,
                            move |app: &App, row| {
                                Cow::Owned(format!("tanda-row-{}", app.music.tandas[keys[row]].id))
                            },
                            move |app: &App, index| {
                                let (catalog, _) = app.catalog.as_ref().unwrap();
                                let track_by_id = |id| indexed_track(catalog, &tracks, id);
                                let tanda = &app.music.tandas[lane[index]];
                                col().w(width).child(card(app, tanda, &track_by_id, width))
                            },
                        )
                        .virtual_overscan(0.75, 0.5)
                })),
        );
    // Keep pointer capture when the source card scrolls out of the virtual list.
    let items = app.music.tanda_viewport.bind(items).on_drag(drag_card);
    let items = app.tab_scroll_for(Tab::Tandas, TANDAS_SCROLL, items);
    let items = if grid_width > available { items.scroll_xy() } else { items };
    content.children(toolbar)
        .child(kit.scroll_bar(items).grow(1.0).min_h(0.0))
}

fn card_type<'a>(declared: &'a str, tracks: impl Iterator<Item = (&'a str, bool)>) -> &'a str {
    let declared = declared.trim();
    if !declared.is_empty()
        && !declared.eq_ignore_ascii_case(crate::library::OTHER_TYPE)
        && !declared.eq_ignore_ascii_case("Unknown")
    {
        return declared;
    }
    track_color::most_common(tracks.map(|(name, cortina)| {
        if cortina { "Cortina" } else { name.trim() }
    }))
    .unwrap_or(declared)
}

fn card<'a>(
    app: &App,
    tanda: &Tanda,
    track_by_id: &impl Fn(i64) -> Option<&'a Track>,
    width: f32,
) -> El {
    let lang = app.language();
    let tracks: Vec<_> = tanda
        .tracks
        .iter()
        .map(|&id| {
            let track = track_by_id(id);
            let color = track.and_then(|track| {
                app.track_color(track.color, &track.track_type, track.is_cortina)
            });
            (id, track, color)
        })
        .collect();
    let musical_type = card_type(
        &tanda.musical_type,
        tracks.iter().filter_map(|&(_, track, _)| {
            track.map(|track| (track.track_type.as_str(), track.is_cortina))
        }),
    );
    let color = app.track_color(None, musical_type, musical_type.eq_ignore_ascii_case("Cortina"));
    let kit = &color.map_or_else(|| app.panel_kit(Role::Cards), |color| app.surface_kit(color));
    let id = tanda.id;
    let moving = app.music.tanda_folders.is_dragging(id);
    let receiving = app.music.tanda_insertion().is_some_and(|target| target.tanda == id)
        || app.music.tanda_drag.as_ref().is_some_and(|drag| {
            drag.tanda != id && drag.target.as_ref().is_some_and(|target| target.tanda == id)
        });
    let selected = app.commands.tanda == Some(id);
    let border = if receiving || selected {
        kit.c.border_focus
    } else if color.is_some() {
        kit.c.text_accent
    } else {
        kit.c.bg_accent
    };
    let orchestra = tanda.orchestra.as_deref();
    let heading_label = tanda
        .title
        .as_deref()
        .or(orchestra)
        .unwrap_or_else(|| untitled(lang));
    let duration = crate::audio_ui::duration_label(
        app.audio.tanda_duration(tracks.iter().map(|&(_, track, _)| track)),
    );
    let orchestra_in_title = orchestra == Some(heading_label);
    let title_style = TextStyle::new(20.0, 670.0);
    let title_text = text(heading_label)
        .key("tanda-title")
        .font(title_style)
        .color(kit.c.text_base)
        .wrap()
        .min_w(0.0);
    let title_text = if orchestra_in_title {
        row().center_y().min_w(0.0).gap(4.0)
            .child(title_text.shrink())
            .child(text(format!("- {duration}")).key("tanda-duration").font(title_style).color(kit.c.text_base))
    } else {
        title_text
    };
    let expanded = app.music.expanded_tanda_details.contains(&id);
    let heading = if tanda.created_at.is_some() || tanda.comment.is_some() {
        let (glyph, action) = if expanded {
            (
                kit.glyph.triangle_down,
                lang.tr("Hide details", "Masquer les détails", "Ocultar detalles"),
            )
        } else {
            (
                kit.glyph.triangle_right,
                lang.tr("Show details", "Afficher les détails", "Mostrar detalles"),
            )
        };
        row()
            .key("tanda-details")
            .min_h(28.0)
            .center_y()
            .gap(4.0)
            .cursor(Cursor::Pointer)
            .focusable(true)
            .focus_ring(2.0, 2.0, kit.c.border_focus)
            .label(format!("{action} : {heading_label}"))
            .help(action)
            .expanded(expanded)
            .on_drag(drag_card)
            .on_press(move |app: &mut App| toggle_details(app, id))
            .child(icon(glyph, 14.0).color(kit.c.text_muted).a11y_hidden())
            .child(title_text.shrink().a11y_hidden())
    } else {
        title_text
    };
    let preview_tanda_label = lang.tr(
        "Preview the tanda",
        "Préécouter la tanda",
        "Preescuchar la tanda",
    );
    let (preview_glyph, preview_tanda_label, _) = app.audio.preview_action(
        PreviewSource::Tanda(id),
        lang,
        preview_tanda_label,
        preview_tanda_label,
    );
    let broadcast_tanda_label = lang.tr(
        "Add the tanda to Broadcast",
        "Ajouter la tanda à la diffusion",
        "Añadir la tanda a la difusión",
    );
    let duplicate_label =
        lang.tr("Duplicate the tanda", "Dupliquer la tanda", "Duplicar la tanda");
    let actions = row()
        .center_y()
        .gap(if width < 190.0 { 2.0 } else { 8.0 })
        .child(
            IconButton::new(preview_glyph)
                .label(preview_tanda_label)
                .shortcut(app.commands.label(ui::commands::Action::Preview))
                .help(preview_tanda_label)
                .disabled(tanda.tracks.is_empty())
                .on_press(move |app| preview_tanda(app, id))
                .build(kit)
                .key("tanda-preview"),
        )
        .child(
            IconButton::new(&EDIT_ICON)
                .label(edit_label(lang))
                .shortcut(app.commands.label(ui::commands::Action::Info))
                .help(edit_label(lang))
                .on_press(move |app| open_edit(app, id))
                .build(kit)
                .key("edit"),
        )
        .child(
            IconButton::new(&DUPLICATE_ICON)
                .label(duplicate_label)
                .shortcut(app.commands.label(ui::commands::Action::Duplicate))
                .help(duplicate_label)
                .on_press(move |app| duplicate(app, id))
                .build(kit)
                .key("duplicate"),
        )
        .child(
            IconButton::new(&TRASH_ICON)
                .label(delete_label(lang))
                .help(delete_label(lang))
                .on_press(move |app| request_card_delete(app, id))
                .build(kit)
                .no_press_on_return()
                .key("delete"),
        )
        .child(
            crate::motion::add_button(
                IconButton::new(&ui::BROADCAST_TAB_ICON)
                    .variant(IconButtonVariant::Submit)
                    .label(broadcast_tanda_label)
                    .shortcut(app.commands.label(ui::commands::Action::Add))
                    .help(broadcast_tanda_label),
                kit,
                move |app| add_to_broadcast(app, id),
            ).key("broadcast"),
        );
    let drop_name = heading_label.to_owned();
    col()
        .key(format!("tanda-{id}"))
        .on_drop_files(move |app: &mut App, paths, _| {
            crate::track_import::drop_into(app, paths, crate::track_import::DropTarget::Tanda(id, drop_name.clone()));
        })
        .accepts_files(crate::track_import::accepts)
        .reflow_motion(crate::motion::ease(0.2))
        .transition(rune::Transition::asymmetric(rune::Transition::identity(), rune::Transition::opacity()))
        .transition_motion(rune::Anim::INSTANT, crate::motion::ease(0.17))
        .hit()
        .data(TandaCardHit(id))
        .cursor(if moving { Cursor::Grabbing } else { Cursor::Grab })
        .opacity(if moving { 0.53 } else { 1.0 })
        .w(width)
        .padding(if width < 190.0 { 6.0 } else { 12.0 })
        .gap(6.0)
        .radius(8.0)
        .border(if selected { 3.0 } else { 1.0 }, border)
        .fill(color.unwrap_or(kit.c.layer_01))
        .child(
            (if width < 340.0 { col() } else { row() })
                .w_full()
                .items_start()
                .gap(8.0)
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .shrink()
                        .gap(2.0)
                        .child(heading)
                        .children((!orchestra_in_title).then(|| {
                            row().center_y().min_w(0.0).gap(4.0)
                                .children(orchestra.map(|name| {
                                    text(name).font(kit.ty.body).color(kit.c.text_base)
                                        .min_w(0.0).shrink().max_lines(1).help(name)
                                }))
                                .child(text(if orchestra.is_some() { format!("- {duration}") } else { duration })
                                    .key("tanda-duration").font(kit.ty.body).color(kit.c.text_base))
                        })),
                )
                .child(
                    col().items_end().gap(2.0).child(actions).child(
                        row()
                            .center_y()
                            .gap(4.0)
                            .child(folders::folder_actions(app, kit, id))
                            .child(music_ui::rating_stars(app, kit, tanda.rating, move |app, rating| {
                                rate_tanda(app, id, rating);
                            })),
                    ),
                ),
        )
        .children((!tanda.tags.is_empty()).then(|| {
            row().w_full().justify_end().child(
                text(tanda.tags.join(" · "))
                    .key("tanda-tags")
                    .font(kit.ty.ui_medium)
                    .color(kit.c.text_accent)
                    .align(Align::End)
                    .wrap()
                    .max_w(width * 0.45)
                    .shrink(),
            )
        }))
        .children(expanded.then(|| crate::motion::rise(card_details(lang, kit, tanda), -4.)))
        .child(card_tracks(app, kit, id, heading_label, &tracks, width))
}

fn card_tracks(
    app: &App,
    card_kit: &rune_kit::Kit,
    id: i64,
    heading: &str,
    tracks: &[(i64, Option<&Track>, Option<Color>)],
    width: f32,
) -> El {
    let lang = app.language();
    let detailed = matches!(app.music.tanda_columns, Some(1 | 2));
    let stacked = width < if detailed { 590.0 } else { 320.0 };
    let count = tracks.len();
    let remove = remove_track_label(lang);
    let drag = app.music.tanda_drag.as_ref();
    let help = if count > 1 {
        lang.tr(
            "Drag to move to another tanda, or use ↑ and ↓ to reorder",
            "Faire glisser vers une autre tanda ou utiliser ↑ et ↓ pour réordonner",
            "Arrastra a otra tanda o usa ↑ y ↓ para reordenar",
        )
    } else {
        lang.tr(
            "A tanda must keep at least one track",
            "Une tanda doit garder au moins un morceau",
            "Una tanda debe conservar al menos un tema",
        )
    };
    col()
        .w_full()
        .py(4.0)
        .growth(crate::motion::growth())
        .children(tracks.iter().enumerate().map(|(index, &(track_id, track, color))| {
            let color = if track.is_some_and(|track| app.track_scheduled(track)) {
                Some(ui::scheduled_background(color.unwrap_or(card_kit.c.layer_01)))
            } else {
                color
            };
            let row_kit = color.map(|color| app.surface_kit(color));
            let kit = row_kit.as_ref().unwrap_or(card_kit);
            let is_source = drag.is_some_and(|drag| drag.tanda == id && drag.from == index);
            let target = drag
                .and_then(|drag| drag.target.as_ref())
                .or_else(|| app.music.tanda_insertion())
                .filter(|target| target.tanda == id && target.anchor == index);
            let number = text(format!("{}", index + 1))
                .font(kit.ty.body)
                .color(kit.c.text_muted)
                .min_w(18.0);
            let number = if count > 1 {
                number
                    .key(card_track_focus_key(id, index))
                    .focusable(true)
                    .no_focus_ring()
                    .label(format!("{help} : {}", track_title(track, lang)))
                    .on_key(move |app: &mut App, event, tx| {
                        if event.mods != rune::Mods::default() && !ui::commands::reorder_shortcut(event) {
                            return false;
                        }
                        let destination = match event.key {
                            Key::Up => index.checked_sub(1),
                            Key::Down => Some(index + 1).filter(|&next| next < count),
                            _ => return false,
                        };
                        if let Some(to) = destination.filter(|_| app.music.tanda_drag.is_none()) {
                            if reorder_tanda(app, id, index, to) {
                                tx.focus(card_track_focus_key(id, to), true);
                            }
                        }
                        true
                    })
            } else {
                number
            };
            let title = if let Some(t) = track.filter(|_| width < 260.0 && !detailed) {
                let title = t.display_title(lang);
                let mut details = vec![t.singer_credit(lang)];
                details.extend(t.year.map(|year| year.to_string()));
                details.extend(ui::playback_bpm_label(t.bpm, t.audio.speed));
                details.push(crate::audio_ui::duration_label(app.audio.track_duration(t)));
                col().grow(1.0).min_w(0.0).shrink()
                    .child(text(&title).font(kit.ty.body_medium)
                        .color(if t.missing_file() { kit.c.danger.fg } else { kit.c.text_base })
                        .wrap().help(title))
                    .child(text(details.join(" · ")).font(kit.ty.text_small).color(kit.c.text_muted).wrap())
                    .child(music_ui::compact_rating_summary(app, kit, t.rating))
            } else {
                track_text(app, kit, track, true)
            }
                .key(card_track_description_key(id, index))
                .help(help);
            let title = if count > 1 {
                title
                    .hit()
                    .data(CardTrackHandle { index, track: track_id })
                    .cursor(if is_source {
                        Cursor::Grabbing
                    } else {
                        Cursor::Grab
                    })
            } else {
                title
            };
            let description = (if stacked { row().w_full() } else { row().grow(1.0) })
                .min_w(0.0)
                .min_h(34.0)
                .center_y()
                .gap(4.0)
                .pl(4.0)
                .focus_within_ring(2.0, 0.0, kit.c.border_focus)
                // A separate keyboard stop keeps arrow browsing independent of
                // the reorder handle and leaves the title available for dragging.
                .child(el().key(format!("tanda-browse-{id}-{index}"))
                    .absolute(0., 0.).w(1.).h_full()
                    .focusable(true).tab_index(-1).no_focus_ring()
                    .label(track_title(track, lang)))
                .children(track.filter(|t| t.is_local).map(|t| {
                    let key = (id, track_id);
                    let select = lang.tr("Select track", "Sélectionner le morceau", "Seleccionar tema");
                    Checkbox::new(app.music.tanda_selection.borrow().contains(&key))
                        .on_toggle(move |app: &mut App| {
                            app.commands.track_range = None;
                            let selected = app.music.tanda_selection.get_mut();
                            if !selected.remove(&key) {
                                selected.insert(key);
                            }
                        })
                        .build(kit)
                        .label(format!("{select} : {}", t.display_title(lang)))
                        .key(format!("tanda-select-{id}-{index}"))
                }))
                .child(number)
                .child(title);
            let description = if track.is_some_and(|track| track.is_local) {
                music_ui::tanda_track_context(description.into(), id, index, track_id)
            } else {
                description.into()
            };
            let rect = Live::new([0.0; 4]);
            let controls = row().center_y().gap(4.0)
                .children(track.filter(|_| detailed).map(|track| {
                    if track.is_local {
                        music_ui::rating_stars(app, kit, track.rating, move |app, rating| {
                            music_ui::rate_track(app, track_id, rating)
                        })
                    } else {
                        music_ui::rating_summary(app, kit, track.rating)
                    }
                }))
                .children((detailed && track.is_some()).then(|| {
                    music_ui::track_details_button(app, kit, format!("tanda-track-info-{id}-{index}"), track_id)
                }))
                .children(crate::track_audio_ui::track_button_in_list(
                    app,
                    track_id,
                    "track-audio-settings-button",
                    ControlSize::Small,
                    Some(track_edit::TrackList::Tanda { tanda: id, row: index }),
                ))
                .child(track_preview_button(
                    app,
                    kit,
                    track_id,
                    track,
                    Some(PreviewList::Saved(id)),
                    ControlSize::Small,
                ))
                .child(
                    IconButton::new(kit.glyph.close)
                        .control_size(ControlSize::Small)
                        .variant(IconButtonVariant::Ghost)
                        .label(format!("{remove} : {}", track_title(track, lang)))
                        .help(if count > 1 { remove } else { help })
                        .disabled(count <= 1)
                        .on_press(move |app| request_card_track_removal(app, id, index, track_id))
                        .build(kit)
                        .no_press_on_return()
                        .key("remove")
                        .has_popup(HasPopup::Dialog),
                );
            let layout = if stacked { col().items_end() } else { row().center_y() };
            let track_row = crate::motion::lift(layout, is_source)
                .key(format!("tanda-track-{index}"))
                .motion(kit.motion.control)
                .transition(rune::Transition::opacity())
                .transition_motion(crate::motion::ease(0.15), crate::motion::ease(0.15))
                .hit()
                .drawn_rect_into(&rect)
                .data(CardTrackHit { index, rect })
                .py(1.0)
                .w_full()
                .gap(4.0)
                .min_h(34.0)
                .radius(4.0)
                .fill(color.unwrap_or(Color::TRANSPARENT))
                .opacity(if is_source { 0.55 } else { 1.0 })
                .child(description)
                .child(controls)
                .children(target.map(|target| {
                    let after = target.after;
                    el().key("tanda-drop-indicator")
                        .pin(
                            Some(0.0),
                            (!after).then_some(0.0),
                            Some(0.0),
                            after.then_some(0.0),
                        )
                        .h(2.0)
                        .fill(kit.c.text_accent)
                        .a11y_hidden()
                }));
            crate::track_import::drop_row(
                app, track_row, crate::track_import::DropTarget::Tanda(id, heading.to_owned()), track_id,
            )
        }))
}

fn card_track_description_key(id: i64, index: usize) -> String {
    format!("tanda-track-description-{id}-{index}")
}

fn card_track_focus_key(id: i64, index: usize) -> String {
    format!("tanda-track-focus-{id}-{index}")
}

fn drag_card(app: &mut App, drag: &mut Drag, tx: &mut Tx) {
    let [x, y] = drag.window_point();
    if drag.phase == Phase::Down {
        tx.element_at_in_with(
            TANDAS_SCROLL,
            x,
            y,
            Pick::new().interactive(true),
            |app: &mut App, hit, tx| {
                folders::start_drag(
                    app,
                    hit.as_ref()
                        .and_then(|hit| hit.data::<TandaCardHit>())
                        .map(|hit| hit.0),
                );
                app.music.tanda_drag = hit.and_then(|hit| {
                    let &TandaCardHit(tanda) = hit.data::<TandaCardHit>()?;
                    let &CardTrackHandle { index, track } = hit.data::<CardTrackHandle>()?;
                    tx.focus(card_track_focus_key(tanda, index), false);
                    Some(CardTrackDrag {
                        tanda,
                        from: index,
                        track,
                        target: None,
                    })
                });
            },
        );
        return;
    }
    // Dropping on a folder files the whole tanda, even when the drag started on a track.
    if folders::drag(app, drag, tx) {
        if drag.phase == Phase::Up {
            app.music.tanda_drag = None;
        } else if let Some(track_drag) = &mut app.music.tanda_drag {
            track_drag.target = None;
        }
        return;
    }
    let Some(state) = &mut app.music.tanda_drag else {
        return;
    };
    let dropping = drag.phase == Phase::Up;
    if drag.cancelled() || (dropping && drag.dx.hypot(drag.dy) <= 4.0) {
        app.music.tanda_drag = None;
        return;
    }
    if drag.dx.hypot(drag.dy) <= 4.0 {
        state.target = None;
        return;
    }
    drag_over_cards(app, [x, y], dropping, tx);
}

pub(crate) fn drag_over_cards(app: &mut App, [x, y]: [f32; 2], dropping: bool, tx: &mut Tx) {
    if !dropping {
        app.music.tanda_viewport.scroll_near_edge(TANDAS_SCROLL, [x, y], tx);
    }
    tx.element_at_in_with(
        TANDAS_SCROLL,
        x,
        y,
        Pick::new().interactive(true),
        move |app: &mut App, hit, _| {
            let source = app.music.tanda_drag.as_ref().map(|s| (s.tanda, s.from, s.track));
            let target = hit.and_then(|hit| {
                let &TandaCardHit(tanda) = hit.data::<TandaCardHit>()?;
                let destination = app.music.tandas.iter().find(|item| item.id == tanda)?;
                let row = hit.data::<CardTrackHit>();
                let (anchor, after) = match row {
                    Some(row) => {
                        let [_, top, _, height] = row.rect.get();
                        (row.index, y >= top + height / 2.0)
                    }
                    None if source.is_none_or(|(id, _, _)| tanda != id) => {
                        (destination.tracks.len().checked_sub(1)?, true)
                    }
                    None => return None,
                };
                if let Some((id, from, track)) = source {
                    if tanda == id {
                        if anchor == from || reordered_index(from, anchor, after) == from {
                            return None;
                        }
                    } else if destination.tracks.contains(&track) {
                        return None;
                    }
                } else if !app.music.dragged_track_ids().any(|id| !destination.tracks.contains(&id)) {
                    return None;
                }
                Some(CardTrackTarget {
                    tanda,
                    anchor,
                    after,
                })
            });
            let Some((id, from, _)) = source else {
                if let Some(target) = target.as_ref().filter(|_| dropping) {
                    let destination = app.music.tandas.iter().find(|t| t.id == target.tanda).unwrap();
                    let insert = target.anchor + usize::from(target.after);
                    let tracks = insert_unique(&destination.tracks, insert, app.music.dragged_track_ids());
                    update_card_tracks(app, target.tanda, tracks);
                }
                app.music.set_tanda_target(target, dropping);
                return;
            };
            if dropping {
                if let (Some(state), Some(target)) = (app.music.tanda_drag.take(), target) {
                    if target.tanda == id {
                        reorder_tanda(
                            app,
                            id,
                            from,
                            reordered_index(from, target.anchor, target.after),
                        );
                    } else {
                        move_card_track(app, state, target);
                    }
                }
            } else if let Some(state) = &mut app.music.tanda_drag {
                state.target = target;
            }
        },
    );
}

fn reordered_index(from: usize, anchor: usize, after: bool) -> usize {
    anchor - usize::from(from < anchor) + usize::from(after)
}

fn card_details(lang: Language, kit: &rune_kit::Kit, tanda: &Tanda) -> El {
    let created = tanda.created_at.as_ref().map(|date| {
        let date = match (lang, date.split('-').collect::<Vec<_>>().as_slice()) {
            (Language::French | Language::Spanish, [year, month, day]) => {
                format!("{day}/{month}/{year}")
            }
            _ => date.clone(),
        };
        let label = lang.tr("Created on", "Créée le", "Creada el");
        ui::copy(format!("{label} {date}"), kit)
    });
    col().w_full().gap(2.0).children(created).children(
        tanda
            .comment
            .as_ref()
            .map(|comment| ui::copy(comment, kit)),
    )
}

pub(crate) fn preview_tanda(app: &mut App, id: i64) {
    let (Some(tanda), Ok((catalog, settings))) = (
        app.music.tandas.iter().find(|tanda| tanda.id == id),
        &app.catalog,
    ) else {
        return;
    };
    app.audio.preview_sequence(
        PreviewSource::Tanda(id),
        catalog,
        settings,
        tanda.tracks.iter().map(|&id| PreviewTrack {
            id,
            playlist_entry: None,
            as_cortina: false,
        }),
    );
}

pub(crate) fn has_details(app: &App, id: i64) -> bool {
    app.music.tandas.iter().any(|t| t.id == id && (t.created_at.is_some() || t.comment.is_some()))
}

pub(crate) fn toggle_details(app: &mut App, id: i64) {
    if !has_details(app, id) { return; }
    let expanded = &mut app.music.expanded_tanda_details;
    if !expanded.remove(&id) {
        expanded.insert(id);
    }
}

pub(crate) fn request_card_delete(app: &mut App, id: i64) {
    app.music.tanda_deletion = Some(CardDeletion {
        tanda: id,
        folder: app.music.tanda_folders.selected_folder(),
    });
}

fn add_to_broadcast(app: &mut App, id: i64) {
    enqueue_tanda(app, id, QueueTarget::End);
}

pub(crate) fn enqueue_tanda(app: &mut App, id: i64, target: QueueTarget) {
    let lang = app.language();
    let Ok((catalog, settings)) = &app.catalog else {
        return;
    };
    let result = (|| {
        let tanda = read(&settings.db, Some(id))
            .map_err(|error| error.to_string())?
            .pop()
            .ok_or_else(|| {
                lang.tr(
                    "Tanda unavailable",
                    "Tanda introuvable",
                    "Tanda no disponible",
                )
                .to_string()
            })?;
        let mut missing = Vec::new();
        let mut files = Vec::new();
        for (index, track_id) in tanda.tracks.into_iter().enumerate() {
            let track = catalog.find_track(track_id);
            match track
                .filter(|t|!t.missing_file())
                .and_then(Track::playback_path)
            {
                Some(path) => files.push((track_id, path)),
                None => missing.push(format!("{}. {}", index + 1, track_title(track, lang))),
            }
        }
        if !missing.is_empty() {
            let label = lang.tr(
                "Audio files unavailable:",
                "Fichiers audio indisponibles :",
                "Archivos de audio no disponibles:",
            );
            return Err(format!("{label}\n{}", missing.join("\n")));
        }
        let duplicates = if target == QueueTarget::End {
            app.audio.broadcast.add_tanda(settings, &files, tanda.equalizer)?
        } else {
            app.audio.broadcast.enqueue_tracks(settings, &files, true, tanda.equalizer, target)?
        };
        Ok((files.len(), duplicates))
    })();
    match result {
        Ok((count, duplicates)) => app.audio.notify_broadcast_added(settings, count, &duplicates),
        Err(error) => app.error = Some((
            lang.tr(
                "Could not add the tanda to Broadcast",
                "Impossible d’ajouter la tanda à la diffusion",
                "No se pudo añadir la tanda a la difusión",
            ),
            error,
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Env, Key, KeyEvent, Mods, Runtime};

    #[test]
    fn french_editor_shows_both_sections_and_leads_with_the_track_title() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("editor.sqlite");
        catalog::seed_user_tracks(&path, &[1, 2]).unwrap();
        let (_, mut settings) = catalog::open(&path).unwrap();
        settings.set_language(Language::French).unwrap();
        settings.db.execute("UPDATE tracks SET is_local = 1 WHERE id IN (1, 2)", []).unwrap();
        let mut runtime = rune::App::new(ui::spec())
            .init(move || App::new(catalog::open(&path)))
            .headless_runtime((640.0, 520.0), Env::default());
        open_create(&mut runtime.state, Vec::new(), CreateSource::Menu);
        add_to_draft(&mut runtime.state, 1);
        let title = runtime.state.catalog.as_ref().unwrap().0.find_track(1).unwrap()
            .display_title(Language::French);
        for size in [(640.0, 520.0), (1200.0, 800.0)] {
            runtime.set_viewport(size, 1.0);
            runtime.frame(0.3);
            let elements = runtime.elements();
            let top = |prefix: &str| elements.iter().find(|e| {
                e.text.as_deref().is_some_and(|s| s.starts_with(prefix))
                    && e.visible[2] > 0.0 && e.visible[3] > 0.0
            }).unwrap_or_else(|| panic!("missing {prefix}")).visible[1];
            let prefix = format!("{title} · ");
            let track_y = elements.iter().find(|e| {
                e.path.contains("/tanda-draft-0/")
                    && e.text.as_deref().is_some_and(|s| s.starts_with(&prefix))
                    && e.visible[2] > 0.0 && e.visible[3] > 0.0
            }).unwrap().visible[1];
            assert!(top("Morceaux de la tanda") < track_y);
            assert!(track_y < top("Ajouter dans la tanda"));
            assert!(top("Ajouter dans la tanda") < runtime.find("tanda-search").unwrap().1);
        }
    }

    #[test]
    fn suggestions_follow_the_tanda_and_keep_added_tracks_last() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("suggestions.sqlite");
        catalog::seed_user_tracks(&path, &[1, 2, 3, 4, 5, 6, 7, 8]).unwrap();
        let (_, settings) = catalog::open(&path).unwrap();
        settings.db.execute("UPDATE tracks SET is_local = 1 WHERE id BETWEEN 1 AND 8", []).unwrap();
        let (mut catalog, _) = catalog::open(&path).unwrap();
        let tracks = &mut catalog.music_tracks;
        for track in &mut tracks[..8] {
            track.track_type = "Tango".into();
            track.primary = "Canaro".into();
            track.primary_orchestra_id = 1;
            track.instrumental = false;
            track.singers = vec!["Tagle".into()];
            track.year = Some(1938);
        }
        tracks[1].track_type = "Vals".into();
        tracks[2].primary_orchestra_id = 2;
        tracks[3].instrumental = true;
        tracks[3].singers.clear();
        tracks[4].singers = vec!["Mariano".into()];
        tracks[5].year = Some(1944);
        tracks[6].year = Some(1939);
        tracks[7].year = None;
        let mut results = (0..8).collect::<Vec<_>>();
        rank_matches(tracks, &mut results, &[]);
        assert_eq!(results, (0..8).collect::<Vec<_>>());
        rank_matches(tracks, &mut results, &[&tracks[0]]);
        assert_eq!(results, [6, 5, 7, 4, 3, 2, 1, 0]);
        tracks[6].instrumental = true;
        tracks[6].singers.clear();
        rank_matches(tracks, &mut results, &[&tracks[3], &tracks[6], &tracks[0]]);
        assert_eq!(&results[..3], &[5, 7, 4]);
        rank_matches(tracks, &mut results, &[&tracks[3]]);
        assert_eq!(results[0], 6);
    }

    #[test]
    fn warns_before_creating_a_similar_tanda_and_keeps_the_draft_on_cancel() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("tandas.sqlite");
        crate::catalog::seed_user_tracks(&path, &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10]).unwrap();
        let (_, mut settings) = catalog::open(&path).unwrap();
        settings.set_language(Language::French).unwrap();
        let db = &settings.db;
        db.execute_batch(
            "BEGIN;
             UPDATE tracks SET is_local = 1 WHERE id BETWEEN 1 AND 10;
             UPDATE tracks SET is_cortina = 1 WHERE id BETWEEN 6 AND 8;
             INSERT INTO tandas (id, title, musical_type_id) VALUES (10, 'Bal de minuit', 1);
             INSERT INTO tanda_tracks (tanda_id, position, track_id)
             VALUES (10, 1, 1), (10, 2, 2), (10, 3, 3), (10, 4, 4);
             COMMIT;",
        )
        .unwrap();
        let mut existing = read(db, None).unwrap();
        for (saved, draft, musical_type, common) in [
            (&[1, 2, 3, 4][..], &[5, 3, 1, 2][..], 1, Some(3)),
            (&[1, 2, 3, 4], &[1, 1, 2, 5], 1, None),
            (&[1, 2, 3], &[4, 2, 1], 2, Some(2)),
            (&[6, 7, 9], &[7, 6, 8], 1, Some(2)),
            (&[1, 2, 3], &[1, 2, 4], 3, None),
            (&[1, 2, 3, 4, 5], &[4, 3, 2, 1, 10], 3, Some(4)),
            (&[1, 2, 3, 4, 5], &[3, 2, 1, 9, 10], 3, None),
        ] {
            existing[0].tracks = saved.to_vec();
            let matched = similar_tanda(db, &existing, draft, musical_type).unwrap();
            assert_eq!(matched.map(|tanda| tanda.common), common);
        }

        let tracks = vec![5, 3, 1, 2];
        let mut runtime = rune::App::new(ui::spec())
            .init(move || App::new(catalog::open(&path)))
            .headless_runtime((640.0, 480.0), Env::default());
        open(&mut runtime.state, tracks.clone());
        runtime.frame(0.0);
        let click = |runtime: &mut Runtime<App>, key: &str| {
            let (x, y) = runtime.find(key).unwrap_or_else(|| panic!("missing {key}"));
            runtime.pointer_move(x, y);
            runtime.pointer_down(x, y);
            runtime.pointer_up(x, y);
            runtime.frame(0.3);
        };
        runtime.key(KeyEvent { key: Key::Enter, mods: Mods::default() });
        runtime.frame(0.3);
        assert_eq!(read(db, None).unwrap().len(), 1);
        assert!(runtime.elements().iter().any(|element| {
            element.text.as_deref() == Some("« Bal de minuit » a déjà 3 morceaux en commun.")
        }));
        click(&mut runtime, "tanda-similarity-cancel");
        assert_eq!(runtime.state.music.tanda_form.as_ref().unwrap().tracks, tracks);
        assert_eq!(read(db, None).unwrap().len(), 1);
        click(&mut runtime, "tanda-create");
        click(&mut runtime, "tanda-similarity-confirm");
        assert!(runtime.state.music.tanda_form.is_none());
        let saved = read(db, None).unwrap();
        assert_eq!(saved.len(), 2);
        assert_eq!(saved[0].tracks, tracks);
    }

    #[test]
    fn duplicates_a_legacy_tanda_from_its_card() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("tandas.sqlite");
        catalog::seed_user_tracks(&path, &[]).unwrap();
        let (_, settings) = catalog::open(&path).unwrap();
        let db = &settings.db;
        // Existing tandas can have no orchestra and reference tracks that are not local.
        db.execute_batch(
            "BEGIN;
             INSERT INTO tandas (title, musical_type_id, description, created_at, rating, modern)
             SELECT 'Example tanda', min(id), 'Play late', '2020-01-01', 4, 1 FROM musical_types;
             INSERT INTO tanda_tracks (tanda_id, position, track_id)
             SELECT id, 1, 2 FROM tandas WHERE title = 'Example tanda'
             UNION ALL
             SELECT id, 2, 1 FROM tandas WHERE title = 'Example tanda';
             INSERT INTO tanda_tags (tanda_id, tag_id)
             SELECT id, 10 FROM tandas WHERE title = 'Example tanda';
             COMMIT;",
        )
        .unwrap();
        let original_id = db
            .query_row("SELECT id FROM tandas WHERE title = 'Example tanda'", [], |row| {
                row.get::<_, i64>(0)
            })
            .unwrap();
        write_equalizer(db, original_id, Some([4, -2, 1])).unwrap();
        let original = read(db, Some(original_id)).unwrap().pop().unwrap();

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
        click(&mut runtime, "t-tandas");
        let edit = runtime.find(&format!("tanda-{original_id}/edit")).unwrap();
        let action = format!("tanda-{original_id}/duplicate");
        let duplicate = runtime.find(&action).unwrap();
        assert!(edit.0 < duplicate.0);
        assert_eq!(edit.1, duplicate.1);
        click(&mut runtime, &action);
        assert!(runtime.find("tanda-similarity-confirm").is_none());

        let mut copy = read(db, None).unwrap().remove(0);
        assert_ne!(copy.id, original_id);
        assert!(runtime.find(&format!("tanda-{}/edit", copy.id)).is_some());
        assert_eq!(
            db.query_row("SELECT modern FROM tandas WHERE id = ?1", [copy.id], |row| {
                row.get::<_, i64>(0)
            })
            .unwrap(),
            1
        );
        assert_ne!(copy.created_at, original.created_at);
        copy.created_at = original.created_at.clone();
        copy.id = original_id;
        assert!(copy == original);
        assert!(read(db, Some(original_id)).unwrap()[0] == original);
    }

    #[test]
    fn creates_and_appends_tandas_from_track_menus() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("tandas.sqlite");
        crate::catalog::seed_user_tracks(&path, &[1, 2, 176]).unwrap();
        let (_, mut settings) = catalog::open(&path).unwrap();
        settings.set_language(Language::French).unwrap();
        let db = &settings.db;
        db.execute_batch(
            "BEGIN;
             UPDATE tracks SET is_local = 1, is_cortina = (id = 2)
             WHERE id IN (1, 2, 176);
             UPDATE tracks SET title = 'Morceau à classer' WHERE id = 1;
             UPDATE tracks SET title = 'Bal de minuit' WHERE id = 176;
             INSERT INTO tandas (id, title, primary_orchestra_id, musical_type_id)
             VALUES (10, 'Soirée instrumentale', 1, 1);
             INSERT INTO tanda_tracks (tanda_id, position, track_id) VALUES (10, 1, 3), (10, 4, 176);
             COMMIT;",
        )
        .unwrap();
        let mut runtime = rune::App::new(ui::spec())
            .init(move || App::new(catalog::open(&path)))
            .headless_runtime((640.0, 480.0), Env::default());
        runtime.frame(0.0);
        let click = |runtime: &mut Runtime<App>, key: &str| {
            let (x, y) = runtime.find(key).unwrap_or_else(|| panic!("missing {key}"));
            runtime.pointer_move(x, y);
            runtime.pointer_down(x, y);
            runtime.pointer_up(x, y);
            runtime.frame(0.3);
        };
        let type_key = |runtime: &mut Runtime<App>, key| {
            runtime.key(KeyEvent { key, mods: Mods::default() });
            runtime.frame(0.3);
        };
        let actions = "music-track-actions-0-trigger";

        click(&mut runtime, "t-cortinas");
        music_ui::right_click_track(&mut runtime, actions);
        assert!(runtime.find("music-menu-create-tanda").is_none());
        click(&mut runtime, "music-menu-add-tanda");
        click(&mut runtime, "tanda-add-choice-10");
        click(&mut runtime, "tanda-add-submit");
        assert_eq!(read(db, Some(10)).unwrap()[0].tracks, [3, 176, 2]);

        click(&mut runtime, "t-music");
        click(&mut runtime, "music-search");
        type_key(&mut runtime, Key::Text("Morceau à classer".into()));

        music_ui::right_click_track(&mut runtime, actions);
        click(&mut runtime, "music-menu-add-tanda");
        let label = "Tango - Soirée instrumentale - José BASSO";
        assert!(runtime.elements().iter().any(|element| element.text.as_deref() == Some(label)));
        click(&mut runtime, "tanda-add-search");
        type_key(&mut runtime, Key::Text("soiree instrumentale".into()));
        assert!(runtime.find("tanda-add-choice-10").is_some());
        type_key(&mut runtime, Key::Escape);

        music_ui::right_click_track(&mut runtime, actions);
        click(&mut runtime, "music-menu-add-tanda");
        click(&mut runtime, "tanda-add-search");
        type_key(&mut runtime, Key::Text("aucun résultat".into()));
        assert!(runtime.find("tanda-add-empty").is_some());
        type_key(&mut runtime, Key::Escape);

        music_ui::right_click_track(&mut runtime, actions);
        click(&mut runtime, "music-menu-create-tanda");
        let form = runtime.state.music.tanda_form.as_ref().unwrap();
        assert_eq!(form.tracks, [1]);
        assert_eq!(form.name.text, "Tango · Rodolfo BIAGI · 1960");
        assert_eq!(form.orchestras[form.orchestra.unwrap()].1, "Rodolfo BIAGI");
        assert_eq!(form.types[form.musical_type.unwrap()].1, "Tango");
        click(&mut runtime, "tanda-name");
        type_key(&mut runtime, Key::End);
        type_key(&mut runtime, Key::Text(" (bis)".into()));
        type_key(&mut runtime, Key::Enter);
        let created = read(db, None).unwrap().remove(0);
        assert_eq!(created.title.as_deref(), Some("Tango · Rodolfo BIAGI · 1960 (bis)"));
        assert_eq!(created.tracks, [1]);

        music_ui::right_click_track(&mut runtime, actions);
        click(&mut runtime, "music-menu-add-tanda");
        click(&mut runtime, &format!("tanda-add-choice-{}", created.id));
        assert!(runtime.state.music.add_to_tanda.as_ref().unwrap().selected.is_none());
        click(&mut runtime, "tanda-add-search");
        type_key(&mut runtime, Key::Text("bal de minuit".into()));
        assert!(runtime.find(&format!("tanda-add-choice-{}", created.id)).is_none());
        click(&mut runtime, "tanda-add-choice-10");
        assert_eq!(read(db, Some(10)).unwrap()[0].tracks, [3, 176, 2]);
        click(&mut runtime, "tanda-add-submit");
        assert_eq!(read(db, Some(10)).unwrap()[0].tracks, [3, 176, 2, 1]);
        assert!(runtime.state.music.add_to_tanda.is_none());

        music_ui::right_click_track(&mut runtime, actions);
        click(&mut runtime, "music-menu-add-tanda");
        let elements = runtime.elements();
        let choice = elements.iter().find(|el| el.path.ends_with("/tanda-add-choice-10")).unwrap();
        assert_eq!(choice.label.as_deref(), Some("Tango - Soirée instrumentale - José BASSO · Déjà ajouté"));
        click(&mut runtime, "tanda-add-choice-10");
        assert!(runtime.state.music.add_to_tanda.as_ref().unwrap().selected.is_none());
        type_key(&mut runtime, Key::Escape);

        click(&mut runtime, "t-tandas");
        click(&mut runtime, "tandas-search");
        type_key(&mut runtime, Key::Text("Soirée instrumentale".into()));
        music_ui::right_click_track(&mut runtime, "tanda-track-actions-10-2-trigger");
        click(&mut runtime, "music-menu-add-tanda");
        click(&mut runtime, "tanda-add-choice-10");
        assert!(runtime.state.music.add_to_tanda.as_ref().unwrap().selected.is_none());
        click(&mut runtime, &format!("tanda-add-choice-{}", created.id));
        click(&mut runtime, "tanda-add-submit");
        assert_eq!(read(db, Some(created.id)).unwrap()[0].tracks, [1, 2]);
        assert_eq!(read(db, Some(10)).unwrap()[0].tracks, [3, 176, 2, 1]);
    }

    #[test]
    fn selects_tracks_across_tanda_cards_for_shared_actions() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("selection.sqlite");
        catalog::seed_user_tracks(&path, &[1, 2]).unwrap();
        let (_, settings) = catalog::open(&path).unwrap();
        settings.db.execute_batch(
            "BEGIN;
             UPDATE tracks SET is_local = 1 WHERE id IN (1, 2);
             INSERT INTO tandas (id, title, musical_type_id) VALUES (10, 'Primera', 1), (20, 'Segunda', 1);
             INSERT INTO tanda_tracks (tanda_id, position, track_id)
              VALUES (10, 1, 2), (10, 2, 1), (20, 1, 1);
              COMMIT;"
        ).unwrap();
        let mut rt = rune::App::new(ui::spec())
            .on_key_capture(ui::commands::capture)
            .init(move || App::new(catalog::open(&path)))
            .headless_runtime((900., 800.), Env::default());
        rt.frame(0.);
        let click = |rt: &mut Runtime<App>, key: &str| {
            assert!(rt.find(key).is_some(), "missing {key}");
            rt.click(key);
            rt.frame(0.3);
        };
        let trigger = "music-selection-actions-trigger";
        click(&mut rt, "t-tandas");
        assert!(rt.find(trigger).is_none());
        click(&mut rt, "tanda-select-10-0");
        for (key, order) in [(Key::Down, [1, 2]), (Key::Up, [2, 1])] {
            rt.key(KeyEvent { key, mods: Mods { cmd: true, ..Default::default() } });
            rt.frame(0.3);
            assert_eq!(track_order(&rt.state, Some(10)).unwrap(), order);
        }
        click(&mut rt, "tanda-select-10-0");
        click(&mut rt, "tanda-select-20-0");
        let toolbar_y = rt.find(trigger).unwrap().1;
        assert!(rt.find("tandas-list-title").unwrap().1 < toolbar_y);
        assert!(toolbar_y < rt.find("tanda-select-20-0").unwrap().1);
        click(&mut rt, "tanda-select-10-1");
        assert_eq!(music_ui::action_ids(&rt.state), [1]);
        click(&mut rt, "tanda-select-10-0");
        rt.update(|app, _| app.music.tanda_filters.query = TextEdit::new("Segunda"));
        rt.frame(0.3);
        assert_eq!(music_ui::action_ids(&rt.state), [1]);
        rt.update(|app, _| app.music.tanda_filters.query.clear());
        rt.frame(0.3);
        assert_eq!(music_ui::action_ids(&rt.state), [1]);
        click(&mut rt, "music-selection-clear-button");
        assert!(rt.find(trigger).is_none());
        click(&mut rt, "tanda-select-20-0");
        click(&mut rt, "tanda-select-10-0");
        rt.key(KeyEvent { key: Key::Escape, mods: Mods::default() });
        rt.frame(0.3);
        assert!(music_ui::action_ids(&rt.state).is_empty());
        assert!(rt.find(trigger).is_none());
        click(&mut rt, "tanda-select-10-1");
        click(&mut rt, "tanda-select-10-0");
        click(&mut rt, trigger);
        assert!(rt.find("music-selection-remove").is_none());
        click(&mut rt, "music-selection-tanda");
        assert_eq!(rt.state.music.tanda_form.as_ref().unwrap().tracks, [2, 1]);
    }

    #[test]
    fn appends_selection_in_order_skipping_existing_tracks() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("selection.sqlite");
        catalog::seed_user_tracks(&path, &[1, 2, 176]).unwrap();
        let (_, settings) = catalog::open(&path).unwrap();
        let db = &settings.db;
        db.execute_batch(
            "BEGIN;
             UPDATE tracks SET is_local = 1 WHERE id IN (1, 2, 176);
             INSERT INTO tandas (id, title, primary_orchestra_id, musical_type_id)
             VALUES (10, 'Soirée', 1, 1);
             INSERT INTO tanda_tracks (tanda_id, position, track_id) VALUES (10, 1, 2);
             COMMIT;",
        ).unwrap();
        let mut rt = rune::App::new(ui::spec())
            .init(move || App::new(catalog::open(&path)))
            .headless_runtime((900., 800.), Env::default());
        rt.frame(0.);
        for key in ["t-music", "music-select-all", "music-selection-actions-trigger"] {
            rt.click(key);
            rt.frame(0.3);
        }
        let ids = rt.state.music.selected_ids();
        assert_eq!(ids.len(), 3);
        let mut expected = vec![2];
        expected.extend(ids.into_iter().filter(|&id| id != 2));
        assert!(rt.find("music-selection-tanda").unwrap().1 < rt.find("music-selection-add-tanda").unwrap().1);
        for key in ["music-selection-add-tanda", "tanda-add-choice-10", "tanda-add-submit"] {
            rt.click(key);
            rt.frame(0.3);
        }
        assert_eq!(read(db, Some(10)).unwrap()[0].tracks, expected);
    }

    #[test]
    fn creates_a_tanda_from_the_empty_tab_with_live_suggestions() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("tandas.sqlite");
        crate::catalog::seed_user_tracks(&path, &[1, 176]).unwrap();
        let (_, settings) = catalog::open(&path).unwrap();
        let db = &settings.db;
        db.execute_batch(
            "UPDATE tracks SET is_local = 1 WHERE id IN (1, 176);
             UPDATE tracks SET instrumental=1 WHERE id=1;
             INSERT INTO tags (name) VALUES ('Test tanda');
             INSERT INTO track_tags (track_id, tag_id) VALUES (1, last_insert_rowid());",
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
        let fields = |runtime: &Runtime<App>| {
            let form = runtime.state.music.tanda_form.as_ref().unwrap();
            (
                form.name.text.clone(),
                form.musical_type.map(|index| form.types[index].1.clone()),
                form.orchestra.map(|index| form.orchestras[index].1.clone()),
            )
        };

        click(&mut runtime, "t-tandas");
        click(&mut runtime, "tandas-create-trigger");
        click(&mut runtime, "tandas-create-manual");
        let (_, search_y) = runtime.find("tanda-search").unwrap();
        let choose_filter = |runtime: &mut Runtime<App>, key: &str, value: &str| {
            click(runtime, key);
            if key == "tanda-search-orchestra-trigger" {
                runtime.paste(value);
                runtime.frame(0.3);
            }
            let option = runtime
                .elements()
                .into_iter()
                .find(|el| el.role == "option" && el.label.as_deref() == Some(value) && !el.exiting)
                .unwrap_or_else(|| panic!("missing option {value}"));
            click(runtime, &option.path);
        };
        let type_key = "tanda-search-type-trigger";
        let orchestra_key = "tanda-search-orchestra-trigger";
        let tag_key = "tanda-search-tag-trigger";
        for key in [type_key, orchestra_key, tag_key] {
            let (x, y) = runtime.find(key).unwrap();
            assert!((search_y - y).abs() < 1.0);
            assert!(x < 640.0);
        }
        assert!(runtime.find("tanda-delete-request").is_none());
        click(&mut runtime, "tanda-create");
        assert!(read(db, None).unwrap().is_empty());

        click(&mut runtime, "tanda-search-instrumentals");
        assert!(runtime.find("tanda-result-1/add").is_some());
        assert!(runtime.find("tanda-result-176/add").is_none());
        click(&mut runtime, "tanda-search-instrumentals");
        click(&mut runtime, "tanda-search");
        runtime.paste("instrumental");
        runtime.frame(0.3);
        assert!(runtime.find("tanda-result-1/add").is_some());
        assert!(runtime.find("tanda-result-176/add").is_none());
        runtime.update(|app, _| {
            let editor = app
                .music
                .tanda_form
                .as_mut()
                .unwrap()
                .editor
                .as_mut()
                .unwrap();
            editor.query = TextEdit::default();
        });
        runtime.frame(0.3);

        choose_filter(&mut runtime, tag_key, "Test tanda");
        choose_filter(&mut runtime, type_key, "Milonga");
        assert!(runtime.find("tanda-result-1/add").is_none());
        assert!(runtime.find("tanda-result-176/add").is_none());
        choose_filter(&mut runtime, type_key, "Tango");
        choose_filter(&mut runtime, orchestra_key, "Miguel CALÓ");
        assert!(runtime.find("tanda-result-1/add").is_none());
        choose_filter(&mut runtime, orchestra_key, "Rodolfo BIAGI");
        click(&mut runtime, "tanda-result-1/add");
        for key in [tag_key, type_key] {
            click(&mut runtime, key);
            click(&mut runtime, "option0");
        }
        click(&mut runtime, orchestra_key);
        click(&mut runtime, "tanda-search-orchestra-option-0");
        assert_eq!(
            fields(&runtime),
            (
                "Tango · Rodolfo BIAGI · 1960".into(),
                Some("Tango".into()),
                Some("Rodolfo BIAGI".into()),
            )
        );
        assert!(runtime.find("tanda-draft-title").is_some());
        click(&mut runtime, "tanda-result-176/add");
        assert_eq!(fields(&runtime).0, "Tango · Rodolfo BIAGI · 1944–1960");
        click(&mut runtime, "tanda-draft-0/remove");
        assert_eq!(
            fields(&runtime),
            (
                "Milonga · Miguel CALÓ · 1944".into(),
                Some("Milonga".into()),
                Some("Miguel CALÓ".into()),
            )
        );

        click(&mut runtime, "tanda-tab-information");
        click(&mut runtime, "tanda-name");
        for key in [Key::End, Key::Text(" (finale)".into())] {
            runtime.key(KeyEvent {
                key,
                mods: Mods::default(),
            });
        }
        runtime.frame(0.3);
        let title = fields(&runtime).0;
        assert!(title.ends_with(" (finale)"));
        click(&mut runtime, "tanda-tab-tracks");
        click(&mut runtime, "tanda-draft-0/remove");
        assert_eq!(fields(&runtime), (title.clone(), None, None));
        click(&mut runtime, "tanda-result-1/add");
        assert_eq!(
            fields(&runtime),
            (title.clone(), Some("Tango".into()), Some("Rodolfo BIAGI".into()))
        );
        click(&mut runtime, "tanda-tab-information");
        let notes = "Première ligne\nDeuxième ligne\nTroisième ligne\nQuatrième ligne\nDernière ligne";
        runtime.update(|app, tx| {
            app.music.tanda_form.as_mut().unwrap().comment = TextEdit::new(notes);
            tx.scroll_to_instant("tanda-information-scroll", 0.0, 1000.0);
        });
        runtime.frame(0.3);
        let elements = runtime.elements();
        let notes_input = elements
            .iter()
            .find(|el| el.path.ends_with("/tanda-comment/scroll/input"))
            .unwrap();
        let notes_viewport = elements
            .iter()
            .find(|el| el.path.ends_with("/tanda-comment/scroll"))
            .unwrap();
        assert_eq!(notes_input.text.as_deref(), Some(notes));
        assert!(notes_viewport.rect[3] >= notes_input.text_size.unwrap()[1]);
        click(&mut runtime, "tanda-comment/scroll/input");
        runtime.key(KeyEvent {
            key: Key::Text("!".into()),
            mods: Mods::default(),
        });
        runtime.frame(0.3);
        click(&mut runtime, "tanda-create");
        assert!(runtime.state.music.tanda_form.is_none());
        let saved = read(db, None).unwrap().pop().unwrap();
        assert_eq!(saved.tracks, [1]);
        assert_eq!(saved.title, Some(title));
        assert_eq!(saved.musical_type, "Tango");
        assert_eq!(saved.orchestra.as_deref(), Some("Rodolfo BIAGI"));
        let saved_notes = saved.comment.unwrap();
        assert!(saved_notes.contains('!'));
        assert_eq!(saved_notes.replace('!', ""), notes);
        assert!(runtime.find(&format!("tanda-{}/edit", saved.id)).is_some());
    }

    #[test]
    fn builds_tanda_cards_only_near_the_scroll_viewport() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("tandas.sqlite");
        catalog::seed_user_tracks(&path, &[]).unwrap();
        let (_, settings) = catalog::open(&path).unwrap();
        settings
            .db
            .execute_batch(
                "BEGIN;
                 WITH RECURSIVE ids(id) AS (
                     VALUES (101) UNION ALL SELECT id + 1 FROM ids WHERE id < 201
                 )
                 INSERT INTO tandas (id, musical_type_id)
                 SELECT id, (SELECT min(id) FROM musical_types) FROM ids;
                 INSERT INTO tanda_tracks (tanda_id, position, track_id)
                 SELECT id, 1, 1 FROM tandas WHERE id BETWEEN 101 AND 201;
                 COMMIT;",
            )
            .unwrap();
        let mut runtime = rune::App::new(ui::spec())
            .init(move || App::new(catalog::open(&path)))
            .headless_runtime((1080.0, 740.0), Env::default());
        runtime.frame(0.0);
        let (x, y) = runtime.find("t-tandas").unwrap();
        runtime.pointer_move(x, y);
        runtime.pointer_down(x, y);
        runtime.pointer_up(x, y);
        runtime.frame(0.3);
        assert!(runtime.find("tanda-201/edit").is_some());
        assert!(runtime.find("tanda-101/edit").is_none());

        runtime.update(|_, tx| tx.scroll_to_instant(TANDAS_SCROLL, 0.0, 100_000.0));
        runtime.frame(0.3);
        assert!(runtime.find("tanda-101/edit").is_some());
        assert!(runtime.find("tanda-201/edit").is_none());

        for key in ["t-music", "t-tandas"] {
            let (x, y) = runtime.find(key).unwrap();
            runtime.pointer_move(x, y);
            runtime.pointer_down(x, y);
            runtime.pointer_up(x, y);
            runtime.frame(0.3);
        }
        assert!(runtime.find("tanda-101/edit").is_some());
        assert!(runtime.find("tanda-201/edit").is_none());
    }

    #[test]
    fn chooses_tanda_columns_and_shows_full_track_info_in_one_and_two() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("columns.sqlite");
        catalog::seed_user_tracks(&path, &[]).unwrap();
        let (_, settings) = catalog::open(&path).unwrap();
        settings.db.execute_batch(
            "BEGIN;
             WITH RECURSIVE ids(id) AS (VALUES (101) UNION ALL SELECT id+1 FROM ids WHERE id<107)
             INSERT INTO tandas (id, musical_type_id)
             SELECT id, (SELECT min(id) FROM musical_types) FROM ids;
             INSERT INTO tanda_tracks (tanda_id, position, track_id)
             SELECT id, 1, 1 FROM tandas WHERE id BETWEEN 101 AND 107;
             COMMIT;",
        ).unwrap();
        let mut rt = rune::App::new(ui::spec())
            .init(move || App::new(catalog::open(&path)))
            .headless_runtime((1200.0, 800.0), Env::default());
        rt.frame(0.0);
        let click = |rt: &mut Runtime<App>, key: &str| {
            let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
            rt.pointer_move(x, y);
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.3);
        };
        click(&mut rt, "t-tandas");
        let automatic = rt.state.commands.tanda_grid.borrow().1;
        for n in [1, 2, 3, 4, 5, 6, 0] {
            click(&mut rt, "tandas-columns-trigger");
            click(&mut rt, &format!("option{n}"));
            rt.frame(0.3);
            let columns = if n == 0 { automatic } else { n };
            assert_eq!(rt.state.commands.tanda_grid.borrow().1, columns);
            assert_eq!(rt.find("tanda-track-info-107-0").is_some(), matches!(n, 1 | 2));
            let elements = rt.elements();
            let card_y = |id| {
                let key = format!("tanda-{id}");
                elements.iter().find(|e| !e.exiting && e.key.as_ref() == Some(&key)).unwrap().rect[1]
            };
            assert_eq!(card_y(107), card_y(108 - columns));
            assert!(card_y(107 - columns) > card_y(107));
            if matches!(n, 1 | 2) {
                assert!(elements.iter().any(|e| !e.exiting && e.text.as_deref()
                    .is_some_and(|s| s.contains("Fixture 1") && s.contains("Hugo Duval"))));
                assert!(elements.iter().any(|e| !e.exiting && e.text.as_deref()
                    .is_some_and(|s| s.contains("Tango - 1960"))));
            }
        }
    }

    #[test]
    fn short_tandas_stack_on_both_sides_of_a_long_tanda() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("stack.sqlite");
        catalog::seed_user_tracks(&path, &[1, 2, 3, 4, 5]).unwrap();
        let (_, settings) = catalog::open(&path).unwrap();
        settings.db.execute_batch(
            "BEGIN;
             WITH RECURSIVE ids(id) AS (VALUES (101) UNION ALL SELECT id+1 FROM ids WHERE id<105)
             INSERT INTO tandas (id, musical_type_id)
             SELECT id, (SELECT min(id) FROM musical_types) FROM ids;
             INSERT INTO tanda_tracks (tanda_id, position, track_id)
             VALUES (105,1,1),(104,1,1),(104,2,2),(104,3,3),(104,4,4),(104,5,5),
                    (103,1,1),(102,1,1),(101,1,1);
             COMMIT;"
        ).unwrap();
        let mut rt = rune::App::new(ui::spec())
            .init(move || App::new(catalog::open(&path)))
            .headless_runtime((1600.0, 900.0), Env::default());
        rt.frame(0.0);
        rt.update(|app, _| {
            app.music.tanda_columns = Some(3);
            app.select_tab(Tab::Tandas);
        });
        rt.frame(0.3);
        rt.frame(0.3);
        let elements = rt.elements();
        let rect = |id| {
            let key = format!("tanda-{id}");
            elements.iter().find(|e| !e.exiting && e.key.as_ref() == Some(&key)).unwrap().rect
        };
        let [_, top, _, height] = rect(104);
        for (above, below) in [(105, 102), (103, 101)] {
            let [x, y, _, h] = rect(above);
            let [left, next, _, _] = rect(below);
            assert_eq!(left, x);
            assert!((next - y - h - 12.0).abs() < 1.0);
            assert!(next < top + height);
        }
    }

    #[test]
    fn sorts_tandas_by_creation_date_orchestra_and_folder_addition_order() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("tandas.sqlite");
        catalog::seed_user_tracks(&path, &[]).unwrap();
        let (_, settings) = catalog::open(&path).unwrap();
        settings
            .db
            .execute_batch(
                "BEGIN;
                 INSERT INTO tandas (id, primary_orchestra_id, musical_type_id, created_at)
                 SELECT 40, 1, min(id), '2026-02-01' FROM musical_types
                 UNION ALL SELECT 41, 1, min(id), '2025-11-01' FROM musical_types
                 UNION ALL SELECT 42, 1, min(id), NULL FROM musical_types;
                 INSERT INTO tanda_tracks (tanda_id, position, track_id)
                 VALUES (40, 1, 1), (41, 1, 1), (42, 1, 1);
                 INSERT INTO tanda_folders (id, name) VALUES (10, 'Archives'), (20, 'Favoris');
                 DROP TABLE tanda_folder_tandas;
                 CREATE TABLE tanda_folder_tandas (
                     tanda_id INTEGER NOT NULL REFERENCES tandas (id) ON DELETE CASCADE,
                     folder_id INTEGER NOT NULL REFERENCES tanda_folders (id) ON DELETE CASCADE,
                     PRIMARY KEY (tanda_id, folder_id)
                 ) STRICT;
                 INSERT INTO tanda_folder_tandas (tanda_id, folder_id)
                 VALUES (42, 10), (40, 10), (41, 10), (41, 20), (42, 20), (40, 20);
                 COMMIT;",
            )
            .unwrap();
        let mut runtime = rune::App::new(ui::spec())
            .init(move || App::new(catalog::open(&path)))
            .headless_runtime((1200.0, 740.0), Env::default());
        runtime.frame(0.0);
        let click = |runtime: &mut Runtime<App>, key: &str| {
            let (x, y) = runtime.find(key).unwrap_or_else(|| panic!("missing {key}"));
            runtime.pointer_down(x, y);
            runtime.pointer_up(x, y);
            runtime.frame(0.3);
        };
        let assert_order = |runtime: &Runtime<App>, ids: [i64; 3]| {
            let positions = ids.map(|id| {
                let element = runtime
                    .elements()
                    .into_iter()
                    .find(|element| element.path.ends_with(&format!("/tanda-{id}")))
                    .unwrap();
                let [x, y, _, _] = element.visible;
                (y, x)
            });
            assert!(
                positions[0] < positions[1] && positions[1] < positions[2],
                "expected order {ids:?}: {positions:?}",
            );
        };

        click(&mut runtime, "t-tandas");
        assert_order(&runtime, [40, 41, 42]);
        click(&mut runtime, "tandas-sort-trigger");
        click(&mut runtime, "option1");
        assert_order(&runtime, [41, 40, 42]);
        click(&mut runtime, "tandas-sort-trigger");
        click(&mut runtime, "option2");
        assert_order(&runtime, [42, 41, 40]);

        click(&mut runtime, "tanda-folder-10");
        click(&mut runtime, "tandas-sort-trigger");
        click(&mut runtime, "option3");
        assert_order(&runtime, [42, 40, 41]);
        click(&mut runtime, "tanda-folder-20");
        assert_order(&runtime, [41, 42, 40]);
        click(&mut runtime, "tanda-folder-all");
        assert_order(&runtime, [40, 41, 42]);
        click(&mut runtime, "tandas-sort-trigger");
        assert!(runtime.find("option3").is_none());
        runtime.key(KeyEvent {
            key: Key::Escape,
            mods: Mods::default(),
        });
        runtime.frame(0.3);
        click(&mut runtime, "tanda-folder-10");
        assert_order(&runtime, [42, 40, 41]);

        runtime.update(|app, _| {
            let db = &app.catalog.as_ref().unwrap().1.db;
            folders::add_to_folder(db, 42, 10).unwrap();
            folders::load(app);
        });
        runtime.frame(0.3);
        assert_order(&runtime, [42, 40, 41]);

        runtime.update(|app, _| {
            let db = &app.catalog.as_ref().unwrap().1.db;
            db.execute(
                "DELETE FROM tanda_folder_tandas WHERE tanda_id = 42 AND folder_id = 10",
                [],
            )
            .unwrap();
            folders::add_to_folder(db, 42, 10).unwrap();
            folders::load(app);
        });
        runtime.frame(0.3);
        assert_order(&runtime, [40, 41, 42]);
    }

    #[test]
    fn filters_instrumental_tandas_from_the_orchestra_menu() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("tandas.sqlite");
        catalog::seed_user_tracks(&path, &[]).unwrap();
        let (_, settings) = catalog::open(&path).unwrap();
        settings
            .db
            .execute_batch(
                "BEGIN;
                 UPDATE builtin_tracks SET instrumental=1 WHERE id IN (1, 2);
                 INSERT INTO track_singers (track_id, singer_id) VALUES (2, 1);
                 INSERT INTO tandas (id, title, primary_orchestra_id, musical_type_id)
                 SELECT 40, 'Sans chanteur', 1, min(id) FROM musical_types
                 UNION ALL SELECT 41, 'Tanda mixte', 1, min(id) FROM musical_types
                 UNION ALL SELECT 42, 'Tanda étiquetée', 2, min(id) FROM musical_types;
                 INSERT INTO tanda_tracks (tanda_id, position, track_id)
                 VALUES (40, 1, 1), (41, 1, 1), (41, 2, 2), (42, 1, 2);
                 INSERT INTO tags (name) VALUES ('INSTRUMENTALE');
                 INSERT INTO tanda_tags (tanda_id, tag_id) VALUES (42, last_insert_rowid());
                 COMMIT;",
            )
            .unwrap();

        let mut runtime = rune::App::new(ui::spec())
            .init(move || App::new(catalog::open(&path)))
            .headless_runtime((1080.0, 740.0), Env::default());
        runtime.frame(0.0);
        let click = |runtime: &mut Runtime<App>, key: &str| {
            let (x, y) = runtime.find(key).unwrap_or_else(|| panic!("missing {key}"));
            runtime.pointer_move(x, y);
            runtime.pointer_down(x, y);
            runtime.pointer_up(x, y);
            runtime.frame(0.3);
        };
        let trigger = "tandas-orchestra-filter-trigger";
        click(&mut runtime, "t-tandas");
        assert!(runtime.find("tanda-41/edit").is_some());
        assert!(runtime.find(trigger).is_none());

        click(&mut runtime, "tandas-advanced-search");
        click(&mut runtime, trigger);
        click(&mut runtime, "tandas-orchestra-filter-option-0");
        assert!(runtime.find("tanda-40/edit").is_some());
        assert!(runtime.find("tanda-41/edit").is_none());
        assert!(runtime.find("tanda-42/edit").is_some());

        click(&mut runtime, "tandas-advanced-search");
        assert!(runtime.find(trigger).is_none());
        assert!(runtime.find("tanda-41/edit").is_none());
        click(&mut runtime, "tandas-advanced-search");
        click(&mut runtime, trigger);
        click(&mut runtime, "tandas-orchestra-filter-option-2");
        assert!(runtime.find("tanda-42/edit").is_some());
        assert!(runtime.find("tanda-41/edit").is_none());

        click(&mut runtime, trigger);
        click(&mut runtime, "tandas-orchestra-filter-option-3");
        assert!(runtime.find("tanda-41/edit").is_some());
        assert!(runtime.find("tanda-42/edit").is_none());

        click(&mut runtime, "tandas-reset-filters");
        assert!(runtime.find("tanda-42/edit").is_some());
        click(&mut runtime, "tandas-advanced-search");
        click(&mut runtime, "tandas-instrumentals-filter");
        assert!(runtime.find("tanda-40/edit").is_some());
        assert!(runtime.find("tanda-41/edit").is_none());
        assert!(runtime.find("tanda-42/edit").is_none());
        click(&mut runtime, "tandas-advanced-search");
        click(&mut runtime, "tandas-reset-filters");
        assert!(runtime.find("tanda-41/edit").is_some());
        click(&mut runtime, "tandas-search");
        runtime.paste("instrumental");
        runtime.frame(0.3);
        assert!(runtime.find("tanda-40/edit").is_some());
        assert!(runtime.find("tanda-41/edit").is_none());
        assert!(runtime.find("tanda-42/edit").is_none());

        runtime.set_viewport((640.0, 480.0), 1.0);
        runtime.frame(0.3);
        let bounds = |key: &str| {
            runtime
                .elements()
                .iter()
                .find(|element| !element.exiting && element.key.as_deref() == Some(key))
                .unwrap_or_else(|| panic!("missing {key}"))
                .rect
        };
        let [advanced_x, toolbar_y, _, toolbar_height] = bounds("tandas-advanced-search");
        let [search_x, search_y, search_width, search_height] = bounds("tandas-search");
        let [checkbox_x, checkbox_y, checkbox_width, checkbox_height] =
            bounds("tandas-instrumentals-filter");
        assert!(search_width >= 300.0);
        assert!(checkbox_x >= search_x && checkbox_x + checkbox_width <= advanced_x);
        assert!(checkbox_y >= search_y + search_height);
        assert!((checkbox_y + checkbox_height / 2.0 - toolbar_y - toolbar_height / 2.0).abs() <= 1.0);
        let [_, title_y, _, title_height] = bounds("tandas-list-title");
        let [sort_x, sort_y, sort_width, sort_height] = bounds("tandas-sort-trigger");
        assert!((title_y + title_height / 2.0 - sort_y - sort_height / 2.0).abs() <= 1.0);
        assert!((sort_x + sort_width - 616.0).abs() <= 1.0);
        for key in [
            trigger,
            "tandas-type-filter-trigger",
            "tandas-tag-filter-trigger",
            "tandas-rating-filter-trigger",
            "tandas-reset-filters",
        ] {
            let [x, y, width, height] = bounds(key);
            assert!(x >= search_x && x + width <= 616.0, "{key} exceeds the toolbar");
            assert!(y >= toolbar_y + toolbar_height && y + height <= sort_y, "{key} overlaps another row");
        }
    }

    #[test]
    fn card_type_prefers_the_tanda_then_counts_tracks_in_order() {
        let cortinas = [("Other", true); 3];
        assert_eq!(card_type("Vals", cortinas.into_iter()), "Vals");
        assert_eq!(card_type("Other", cortinas.into_iter()), "Cortina");
        let mixed = [("Tango", false), ("Milonga", false), ("Milonga", false)];
        assert_eq!(card_type("Other", mixed.into_iter()), "Milonga");
        assert_eq!(card_type("", mixed.into_iter().take(2)), "Tango");
    }

    #[test]
    fn tanda_card_uses_its_type_and_preserves_track_and_broadcast_colors() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("colors.sqlite");
        crate::catalog::seed_user_tracks(&path, &[1, 2, 3]).unwrap();
        let (_, mut settings) = catalog::open(&path).unwrap();
        settings.set_show_track_colors(true).unwrap();
        let file = directory.path().join("track.wav");
        std::fs::write(&file, []).unwrap();
        settings
            .db
            .execute(
                "UPDATE tracks SET is_local = 1, is_cortina = 0, file_path = ?1,
                    musical_type_id = 1, display_color = CASE WHEN id = 1 THEN 'turquoise' END
                 WHERE id IN (1, 2, 3)",
                [file.to_str().unwrap()],
            )
            .unwrap();
        settings
            .db
            .execute_batch(
                "BEGIN;
                 INSERT INTO tandas (id, title, musical_type_id) VALUES (41, 'Example tanda', 3);
                 INSERT INTO tanda_tracks (tanda_id, position, track_id)
                 VALUES (41, 1, 1), (41, 2, 2), (41, 3, 3);
                 COMMIT;",
            )
            .unwrap();
        let mut runtime = rune::App::new(ui::spec())
            .init(move || App::new(catalog::open(&path)))
            .headless_runtime((1080.0, 740.0), Env::default());
        runtime.frame(0.0);
        let click = |runtime: &mut Runtime<App>, key| {
            let (x, y) = runtime.find(key).unwrap_or_else(|| panic!("missing {key}"));
            runtime.pointer_down(x, y);
            runtime.pointer_up(x, y);
            runtime.frame(0.3);
        };
        let default = runtime.state.track_color(None, "Tango", false).unwrap();
        let assigned = TrackColor::from_id(Some("turquoise")).unwrap().color();
        let neutral = runtime.state.panel_kit(Role::Cards).c.layer_01;
        let fills = |runtime: &Runtime<App>, matches: &dyn Fn(&str) -> bool, color| {
            runtime
                .elements()
                .iter()
                .any(|element| matches(&element.path) && element.fill == color)
        };
        let tanda = |path: &str| path.ends_with("/tanda-41");
        let tanda_first_track = |path: &str| path.ends_with("/tanda-track-0");
        let tanda_second_track = |path: &str| path.ends_with("/tanda-track-1");
        click(&mut runtime, "t-tandas");
        let milonga = runtime.state.track_color(None, "Milonga", false).unwrap();
        assert!(fills(&runtime, &tanda, milonga));
        assert!(fills(&runtime, &tanda_first_track, assigned));
        assert!(fills(&runtime, &tanda_second_track, default));

        click(&mut runtime, "tanda-41/broadcast");
        click(&mut runtime, "t-broadcast");
        let id = runtime.state.audio.broadcast.entries[0].id;
        let second_id = runtime.state.audio.broadcast.entries[1].id;
        let broadcast_card = format!("/broadcast-tanda-{id}/");
        let broadcast_first = format!("/broadcast-track-{id}/");
        let broadcast_second = format!("/broadcast-track-{second_id}/");
        let graph_tanda =
            |path: &str| path.contains(&broadcast_card) && !path.contains("/broadcast-track-");
        let graph_first_track = |path: &str| path.contains(&broadcast_first);
        let graph_second_track = |path: &str| path.contains(&broadcast_second);
        assert!(fills(&runtime, &graph_tanda, default));
        assert!(fills(&runtime, &graph_first_track, assigned));
        assert!(fills(&runtime, &graph_second_track, default));
        runtime.update(|app, tx| {
            let (_, settings) = app.catalog.as_mut().unwrap();
            settings.set_show_track_colors(false).unwrap();
            app.appearance_changed(tx);
        });
        runtime.frame(0.3);
        assert!(fills(&runtime, &graph_tanda, neutral));
        assert!(!fills(&runtime, &graph_first_track, assigned));
        assert!(!fills(&runtime, &graph_second_track, default));
        click(&mut runtime, "t-tandas");
        assert!(fills(&runtime, &tanda, neutral));
        assert!(!fills(&runtime, &tanda_first_track, assigned));
        assert!(!fills(&runtime, &tanda_second_track, default));
    }

    #[test]
    fn deletes_a_tanda_from_the_current_playlist_or_everywhere() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("tandas.sqlite");
        catalog::seed_user_tracks(&path, &[]).unwrap();
        let (_, settings) = catalog::open(&path).unwrap();
        let db = &settings.db;
        db.execute_batch(
            "BEGIN;
             INSERT INTO tandas (id, title, musical_type_id)
             SELECT 41, 'Example tanda', min(id) FROM musical_types;
             INSERT INTO tanda_tracks (tanda_id, position, track_id) VALUES (41, 1, 1);
             INSERT INTO tanda_folders (id, name) VALUES (10, 'Archives'), (20, 'Favoris');
             INSERT INTO tanda_folder_tandas (tanda_id, folder_id) VALUES (41, 10), (41, 20);
             COMMIT;",
        )
        .unwrap();
        let mut runtime = rune::App::new(ui::spec())
            .init(move || App::new(catalog::open(&path)))
            .headless_runtime((640.0, 480.0), Env::default());
        runtime.frame(0.0);
        let click = |runtime: &mut Runtime<App>, key| {
            let (x, y) = runtime.find(key).unwrap_or_else(|| panic!("missing {key}"));
            runtime.pointer_move(x, y);
            runtime.pointer_down(x, y);
            runtime.pointer_up(x, y);
            runtime.frame(0.3);
        };
        let delete = "tanda-41/delete";
        let remove = "tanda-remove-from-playlist";
        let memberships = || {
            db.prepare("SELECT folder_id FROM tanda_folder_tandas WHERE tanda_id = 41 ORDER BY folder_id")
                .unwrap()
                .query_map([], |row| row.get::<_, i64>(0))
                .unwrap()
                .collect::<rusqlite::Result<Vec<_>>>()
                .unwrap()
        };

        click(&mut runtime, "t-tandas");
        let (duplicate_x, _) = runtime.find("tanda-41/duplicate").unwrap();
        let (delete_x, _) = runtime.find(delete).unwrap();
        let (broadcast_x, _) = runtime.find("tanda-41/broadcast").unwrap();
        assert!(duplicate_x < delete_x && delete_x < broadcast_x);
        click(&mut runtime, delete);
        assert!(runtime.find(remove).is_none());
        click(&mut runtime, "tanda-keep");

        click(&mut runtime, "tanda-folder-10");
        click(&mut runtime, delete);
        assert_eq!(memberships(), [10, 20]);
        click(&mut runtime, remove);
        assert_eq!(memberships(), [20]);
        assert_eq!(read(db, Some(41)).unwrap()[0].tracks, [1]);
        assert!(runtime.find(delete).is_none());

        click(&mut runtime, "tanda-folder-20");
        click(&mut runtime, delete);
        click(&mut runtime, "tanda-delete-confirm");
        assert!(read(db, Some(41)).unwrap().is_empty());
        assert!(memberships().is_empty());
        assert!(runtime.find(delete).is_none());
        let history_key = |rt: &mut Runtime<App>, shift| {
            rt.key(rune::KeyEvent {
                key: Key::Command('z'),
                mods: rune::Mods { cmd: true, shift, ..Default::default() },
            });
            rt.frame(0.3);
        };
        history_key(&mut runtime, false);
        assert_eq!(memberships(), [20]);
        assert_eq!(read(db, Some(41)).unwrap()[0].tracks, [1]);
        assert!(runtime.find(delete).is_some());
        history_key(&mut runtime, false);
        assert_eq!(memberships(), [10, 20]);
        click(&mut runtime, "tandas-search");
        runtime.key(rune::KeyEvent {
            key: Key::Text("x".into()),
            mods: Default::default(),
        });
        runtime.frame(0.3);
        assert_eq!(runtime.state.music.tanda_filters.query.text, "x");
        history_key(&mut runtime, false);
        assert!(runtime.state.music.tanda_filters.query.text.is_empty());
        assert_eq!(memberships(), [10, 20]);
        runtime.update(|_, tx| tx.blur());
        runtime.frame(0.3);
        history_key(&mut runtime, true);
        assert_eq!(memberships(), [20]);
        history_key(&mut runtime, true);
        assert!(read(db, Some(41)).unwrap().is_empty());
        db.query_row("SELECT id FROM builtin_tracks WHERE id = 1", [], |_| Ok(()))
            .unwrap();
    }

    #[test]
    fn removes_a_card_track_only_after_confirmation() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("tandas.sqlite");
        catalog::seed_user_tracks(&path, &[]).unwrap();
        let (_, settings) = catalog::open(&path).unwrap();
        let db = &settings.db;
        db.execute_batch(
            "BEGIN;
             INSERT INTO tandas (id, title, musical_type_id)
             SELECT 41, 'Example tanda', min(id) FROM musical_types;
             INSERT INTO tanda_tracks (tanda_id, position, track_id)
             VALUES (41, 1, 1), (41, 3, 2);
             COMMIT;",
        )
        .unwrap();
        let mut runtime = rune::App::new(ui::spec())
            .init(move || App::new(catalog::open(&path)))
            .headless_runtime((1080.0, 740.0), Env::default());
        runtime.frame(0.0);
        let click = |runtime: &mut Runtime<App>, key| {
            let (x, y) = runtime.find(key).unwrap_or_else(|| panic!("missing {key}"));
            runtime.pointer_move(x, y);
            runtime.pointer_down(x, y);
            runtime.pointer_up(x, y);
            runtime.frame(0.3);
        };
        let remove = "tanda-41/tanda-track-0/remove";
        let stored_tracks = || read(db, Some(41)).unwrap().remove(0).tracks;
        click(&mut runtime, "t-tandas");
        let (preview, _) = runtime.find("tanda-41/tanda-track-0/preview").unwrap();
        let (cross, _) = runtime.find(remove).unwrap();
        assert!(preview < cross);
        assert!(runtime.find("tanda-41/tanda-track-0/broadcast").is_none());

        click(&mut runtime, remove);
        assert_eq!(stored_tracks(), [1, 2]);
        click(&mut runtime, "tanda-track-removal-cancel");
        assert_eq!(stored_tracks(), [1, 2]);

        click(&mut runtime, remove);
        click(&mut runtime, "tanda-track-removal-confirm");
        assert_eq!(stored_tracks(), [2]);
        assert_eq!(
            db.query_row("SELECT id FROM builtin_tracks WHERE id = 1", [], |row| row.get::<_, i64>(0))
                .unwrap(),
            1,
        );
        assert!(runtime.find("tanda-41/tanda-track-1/preview").is_none());
        click(&mut runtime, remove);
        assert!(runtime.state.music.tanda_track_removal.is_none());
        assert_eq!(stored_tracks(), [2]);
    }

    #[test]
    fn cross_tab_drag_inserts_into_an_existing_tanda_then_broadcasts_it() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("drag.sqlite");
        catalog::seed_user_tracks(&path, &[1, 2]).unwrap();
        let file = directory.path().join("track.flac");
        std::fs::write(&file, []).unwrap();
        let (_, settings) = catalog::open(&path).unwrap();
        settings.db.execute(
            "UPDATE tracks SET is_local=1, is_cortina=0, file_path=?1 WHERE id IN (1, 2)",
            [file.to_str().unwrap()],
        ).unwrap();
        let mut app = App::new(catalog::open(&path));
        app.audio.broadcast.add_tracks(&settings, &[(3, &file)]).unwrap();
        let head = app.audio.broadcast.entries[0].id;
        let mut rt = rune::App::new(ui::spec())
            .init(move || app)
            .headless_runtime((1200.0, 1000.0), Env::default());
        rt.frame(0.0);
        rt.click("t-music");
        rt.frame(0.3);
        let start = |rt: &mut Runtime<App>, source: &str, tab: &str| {
            let (x, y) = rt.find(source).unwrap_or_else(|| panic!("missing {source}"));
            let (u, v) = rt.find(tab).unwrap();
            rt.pointer_move(x, y);
            rt.pointer_down(x, y);
            rt.pointer_move(u, v);
            rt.frame(0.05);
            (u, v)
        };
        let (u, v) = start(&mut rt, "track-description", "t-tandas");
        rt.pointer_up(u, v);
        rt.frame(0.05);
        assert!(rt.state.music.tanda_form.is_none());
        assert!(!rt.state.music.dragging_tracks());
        assert!(read(&settings.db, None).unwrap().is_empty());
        rt.click("t-music");
        rt.frame(0.3);
        settings.db.execute_batch(
            "BEGIN;
             INSERT INTO tandas (id, title, musical_type_id, description) VALUES (40, 'Destination', 1, 'Test');
             INSERT INTO tanda_tracks (tanda_id, position, track_id) VALUES (40, 1, 2);
             COMMIT;"
        ).unwrap();
        for key in ["music-select-track-1", "music-select-track-0"] {
            rt.click(key);
            rt.frame(0.3);
        }
        start(&mut rt, "track-description", "t-tandas");
        rt.frame(0.4);
        assert!(rt.state.active_tab == Tab::Tandas);
        assert!(rt.state.music.dragging_tracks());
        let (x, y) = rt.find("tanda-track-description-40-0").unwrap();
        rt.pointer_move(x, y - 6.);
        rt.frame(0.1);
        assert!(rt.find("tanda-drop-indicator").is_some());
        rt.pointer_up(x, y - 6.);
        rt.frame(0.4);
        assert!(!rt.state.music.dragging_tracks());
        assert!(rt.state.music.tanda_form.is_none());
        let tracks = vec![1, 2];
        assert_eq!(read(&settings.db, None).unwrap().len(), 1);
        assert_eq!(read(&settings.db, Some(40)).unwrap()[0].tracks, tracks);
        let id = read(&settings.db, None).unwrap()[0].id;
        let source = format!("tanda-{id}/tanda-details");
        start(&mut rt, &source, "t-broadcast");
        assert!(rt.state.active_tab == Tab::Tandas);
        rt.frame(0.4);
        assert!(rt.state.active_tab == Tab::Broadcast);
        assert!(rt.state.music.tanda_folders.dragging_card(), "lost drag on tab switch");
        let ([x, y, w, _], _) = rt.presented(&format!("broadcast-row-{head}")).unwrap();
        let (x, y) = (x + w / 2.0, y + 12.0);
        rt.pointer_move(x, y);
        rt.frame(0.1);
        assert_eq!(rt.state.music.tanda_folders.insertion(), Some(QueueTarget::Before(head)));
        assert!(rt.find("broadcast-tanda-insertion").is_some());
        rt.pointer_up(x, y);
        rt.frame(0.4);
        let order = |rt: &Runtime<App>| rt.state.audio.broadcast.entries.iter()
            .map(|entry| entry.track).collect::<Vec<_>>();
        assert_eq!(order(&rt), [tracks[0], tracks[1], 3]);
        rt.click("t-tandas");
        rt.frame(0.4);
        let (u, v) = start(&mut rt, &source, "t-broadcast");
        rt.pointer_up(u, v);
        rt.frame(0.4);
        assert_eq!(order(&rt), [tracks[0], tracks[1], 3, tracks[0], tracks[1]]);

        rt.click("t-tandas");
        rt.frame(0.4);
        let track = format!("tanda-track-description-{id}-0");
        start(&mut rt, &track, "t-broadcast");
        rt.frame(0.4);
        assert!(rt.state.active_tab == Tab::Broadcast);
        let (x, y) = rt.find(&format!("broadcast-before-{head}")).unwrap();
        rt.pointer_move(x, y);
        rt.frame(0.1);
        assert_eq!(rt.state.music.tanda_folders.insertion(), Some(QueueTarget::Before(head)));
        rt.key(KeyEvent { key: Key::Escape, mods: Mods::default() });
        rt.frame(0.1);
        assert!(!rt.state.music.tanda_folders.dragging_card());
        rt.pointer_up(x, y);
        rt.frame(0.4);
        assert_eq!(order(&rt), [tracks[0], tracks[1], 3, tracks[0], tracks[1]]);
        assert_eq!(read(&settings.db, Some(id)).unwrap()[0].tracks, tracks);
    }

    #[test]
    fn drags_tracks_between_tanda_cards() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("tandas.sqlite");
        catalog::seed_user_tracks(&path, &[]).unwrap();
        let (_, settings) = catalog::open(&path).unwrap();
        let db = &settings.db;
        db.execute_batch(
            "BEGIN;
             INSERT INTO tandas (id, title, musical_type_id)
             SELECT 40, 'Destination', min(id) FROM musical_types;
             INSERT INTO tandas (id, title, musical_type_id)
             SELECT 41, 'Source', min(id) FROM musical_types;
             INSERT INTO tanda_tracks (tanda_id, position, track_id)
             VALUES (40, 1, 1), (41, 1, 1), (41, 4, 2);
             WITH RECURSIVE ids(id) AS (
                 SELECT 30 UNION ALL SELECT id + 1 FROM ids WHERE id < 39
             )
             INSERT INTO tandas (id, title, musical_type_id)
             SELECT ids.id, 'Tanda ' || ids.id, (SELECT min(id) FROM musical_types) FROM ids;
             INSERT INTO tanda_tracks (tanda_id, position, track_id)
             SELECT id, 1, 1 FROM tandas WHERE id BETWEEN 30 AND 39;
             COMMIT;",
        )
        .unwrap();
        let mut runtime = rune::App::new(ui::spec())
            .init(move || App::new(catalog::open(&path)))
            .headless_runtime((1080.0, 740.0), Env::default());
        runtime.frame(0.0);
        let (x, y) = runtime.find("t-tandas").unwrap();
        runtime.pointer_move(x, y);
        runtime.pointer_down(x, y);
        runtime.pointer_up(x, y);
        runtime.frame(0.3);
        let stored_tracks = |id| read(db, Some(id)).unwrap().remove(0).tracks;
        let (x, y) = runtime.find("tanda-track-description-40-0").unwrap();
        let target = (x, y - 6.0);
        let drag_to = |runtime: &mut Runtime<App>, source: &str, (x, y)| {
            let (start_x, start_y) = runtime.find(source).unwrap();
            runtime.pointer_move(start_x, start_y);
            runtime.pointer_down(start_x, start_y);
            runtime.pointer_move(x, y);
            runtime.frame(0.1);
        };
        let drop_at = |runtime: &mut Runtime<App>, (x, y)| {
            runtime.pointer_up(x, y);
            runtime.frame(0.3);
        };

        drag_to(&mut runtime, "tanda-track-description-41-0", target);
        assert!(runtime.find("tanda-drop-indicator").is_none());
        drop_at(&mut runtime, target);
        assert_eq!(stored_tracks(41), [1, 2]);
        assert_eq!(stored_tracks(40), [1]);

        drag_to(&mut runtime, "tanda-track-description-41-1", target);
        assert!(runtime.find("tanda-40/tanda-track-0/tanda-drop-indicator").is_some());
        assert_eq!(stored_tracks(41), [1, 2]);
        drop_at(&mut runtime, target);
        assert_eq!(stored_tracks(41), [1]);
        assert_eq!(stored_tracks(40), [2, 1]);
        assert!(runtime.find("tanda-track-description-41-1").is_none());
        assert!(runtime.find("tanda-track-description-40-1").is_some());

        let target = runtime.find("tanda-track-description-40-0").unwrap();
        drag_to(&mut runtime, "tanda-track-description-41-0", target);
        assert!(runtime.state.music.tanda_drag.is_none());
        drop_at(&mut runtime, target);
        assert_eq!(stored_tracks(41), [1]);
        assert_eq!(stored_tracks(40), [2, 1]);

        let heading = runtime
            .elements()
            .into_iter()
            .find(|element| element.text.as_deref() == Some("Source"))
            .unwrap();
        let [x, y, w, h] = heading.visible;
        let target = (x + w / 2.0, y + h / 2.0);
        drag_to(&mut runtime, "tanda-track-description-40-0", target);
        assert!(runtime.find("tanda-41/tanda-track-0/tanda-drop-indicator").is_some());
        drop_at(&mut runtime, target);
        assert_eq!(stored_tracks(41), [1, 2]);
        assert_eq!(stored_tracks(40), [1]);

        runtime.set_viewport((640.0, 480.0), 1.0);
        runtime.frame(0.3);
        assert!(runtime.find("tanda-track-description-30-0").is_none());
        let (x, _) = runtime.find("tanda-track-description-41-1").unwrap();
        let [_, top, _, height] = runtime.state.music.tanda_viewport.rect.get();
        drag_to(
            &mut runtime,
            "tanda-track-description-41-1",
            (x, top + height - 1.0),
        );
        for _ in 0..300 {
            runtime.frame(1.0 / 60.0);
            let scroll = runtime.state.music.tanda_viewport.scroll.get();
            if scroll.offset[1] == scroll.max[1] {
                break;
            }
        }
        let target = runtime.find("tanda-track-description-30-0").unwrap();
        runtime.pointer_move(target.0, target.1);
        runtime.frame(0.1);
        assert!(runtime.find("tanda-30/tanda-track-0/tanda-drop-indicator").is_some());
        drop_at(&mut runtime, target);
        assert_eq!(stored_tracks(41), [1]);
        assert_eq!(stored_tracks(30), [1, 2]);
    }

    #[test]
    fn edits_a_tanda_and_queues_its_tracks_as_one_ordered_batch() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("tandas.sqlite");
        crate::catalog::seed_user_tracks(&path, &[1, 2, 3]).unwrap();
        let (_, mut settings) = catalog::open(&path).unwrap();
        settings.set_show_track_colors(true).unwrap();
        let db = &settings.db;
        for (id, title) in [
            (1, "First song"),
            (2, "Second song"),
            (3, "Unique search hit"),
        ] {
            let file = directory.path().join(format!("{id}.wav"));
            std::fs::write(&file, []).unwrap();
            db.execute(
                "UPDATE tracks SET is_local = 1, title = ?2, file_path = ?3 WHERE id = ?1",
                params![id, title, file.to_str().unwrap()],
            ).unwrap();
        }
        db.execute_batch(
            "BEGIN;
             INSERT INTO tandas (id, title, musical_type_id)
             SELECT 40, 'Older tanda', min(id) FROM musical_types;
             INSERT INTO tandas (id, title, musical_type_id, created_at, description)
             SELECT 41, 'Example tanda', min(id), '2026-11-29', 'Play late in the evening'
             FROM musical_types;
             INSERT INTO tanda_tracks (tanda_id, position, track_id)
             VALUES (40, 1, 1), (41, 1, 1), (41, 2, 2);
             INSERT INTO tanda_tags (tanda_id, tag_id) VALUES (41, 10);
             COMMIT;",
        )
        .unwrap();

        let mut runtime = rune::App::new(ui::spec())
            .init(move || App::new(catalog::open(&path)))
            .headless_runtime((1080.0, 740.0), Env::default());
        runtime.frame(0.0);
        let click = |runtime: &mut Runtime<App>, key: &str| {
            runtime.click(key);
            runtime.frame(0.3);
        };
        let positions = |runtime: &mut Runtime<App>| {
            runtime.frame(0.3);
            (
                runtime.find("tanda-41/edit").unwrap(),
                runtime.find("tanda-40/edit").unwrap(),
            )
        };
        let queued = |runtime: &Runtime<App>| {
            runtime
                .state
                .audio
                .broadcast
                .entries
                .iter()
                .map(|entry| entry.track)
                .collect::<Vec<_>>()
        };

        click(&mut runtime, "t-tandas");
        let has_text = |runtime: &Runtime<App>, value: &str| {
            runtime
                .elements()
                .iter()
                .any(|item| item.text.as_deref() == Some(value))
        };
        assert!(runtime.find("tanda-40/tanda-details").is_none());
        assert!(!has_text(&runtime, "Created on 2026-11-29"));
        assert!(!has_text(&runtime, "Play late in the evening"));
        click(&mut runtime, "tanda-41/tanda-details");
        assert!(has_text(&runtime, "Created on 2026-11-29"));
        assert!(has_text(&runtime, "Play late in the evening"));
        click(&mut runtime, "tanda-41/tanda-details");
        assert!(!has_text(&runtime, "Created on 2026-11-29"));
        assert!(!has_text(&runtime, "Play late in the evening"));
        assert!(runtime.find("clear-search").is_none());
        click(&mut runtime, "tandas-search");
        for character in "example second".chars() {
            runtime.key(KeyEvent {
                key: Key::Text(character.to_string()),
                mods: Mods::default(),
            });
        }
        runtime.frame(0.3);
        assert!(runtime.find("tanda-41/edit").is_some());
        assert!(runtime.find("tanda-40/edit").is_none());
        click(&mut runtime, "tandas-advanced-search");
        click(&mut runtime, "tandas-rating-filter-trigger");
        assert!(runtime.find("option1").is_some());
        assert!(runtime.find("option2").is_none());
        click(&mut runtime, "option0");
        click(&mut runtime, "tandas-advanced-search");
        click(&mut runtime, "clear-search");
        assert!(runtime.find("clear-search").is_none());
        assert!(runtime.find("tanda-40/edit").is_some());
        click(&mut runtime, "tandas-advanced-search");
        click(&mut runtime, "tandas-tag-filter-trigger");
        click(&mut runtime, "option1");
        assert!(runtime.find("tanda-41/edit").is_some());
        assert!(runtime.find("tanda-40/edit").is_none());
        click(&mut runtime, "tandas-rating-filter-trigger");
        let elements = runtime.elements();
        let menu = elements
            .iter()
            .find(|item| item.role == "listbox" && item.label.as_deref() == Some("Rating"))
            .unwrap();
        for stars in 1..=4 {
            let label = format!("{}  {stars}/5", "★".repeat(stars));
            let option = elements
                .iter()
                .find(|item| item.text.as_deref() == Some(&label))
                .unwrap();
            assert!(option.visible[2] > 0.0 && option.visible[3] > 0.0);
            assert!(crate::appearance::contrast(option.text_color.unwrap(), menu.fill) >= 4.5);
        }
        click(&mut runtime, "option1");
        assert!(runtime.find("tanda-41/edit").is_some());
        click(&mut runtime, "tandas-rating-filter-trigger");
        click(&mut runtime, "option5");
        assert!(runtime.find("tanda-41/edit").is_none());
        click(&mut runtime, "tandas-reset-filters");
        click(&mut runtime, "tandas-advanced-search");
        let (first, second) = positions(&mut runtime);
        assert!(first.0 < second.0);
        runtime.set_viewport((640.0, 480.0), 1.0);
        let (first, second) = positions(&mut runtime);
        assert!(first.1 < second.1);
        assert!(runtime.find("tanda-41/tanda-preview").is_some());
        assert!(runtime.find("tanda-41/tanda-track-0/preview").is_some());
        runtime.set_viewport((640.0, 520.0), 1.0);
        runtime.frame(0.3);
        let (x, from) = runtime.find("tanda-track-description-41-0").unwrap();
        let (_, second) = runtime.find("tanda-track-description-41-1").unwrap();
        let target = second + 4.0;
        runtime.pointer_move(x, from);
        runtime.pointer_down(x, from);
        runtime.pointer_move(x, target);
        runtime.frame(0.1);
        assert!(runtime.find("tanda-drop-indicator").is_some());
        assert_eq!(read(db, Some(41)).unwrap()[0].tracks, [1, 2]);
        runtime.pointer_up(x, target);
        runtime.frame(0.3);
        let reordered = read(db, Some(41)).unwrap().pop().unwrap();
        assert_eq!(reordered.tracks, [2, 1]);
        assert_eq!(reordered.tags, ["complex"]);
        assert_eq!(
            reordered.comment.as_deref(),
            Some("Play late in the evening")
        );
        assert_eq!(read(db, Some(40)).unwrap()[0].tracks, [1]);
        assert!(runtime.state.music.tanda_form.is_none());

        runtime.pointer_move(x, from);
        runtime.pointer_down(x, from);
        runtime.pointer_move(x, target);
        runtime.frame(0.1);
        runtime.pointer_move(4.0, target);
        runtime.pointer_up(4.0, target);
        runtime.frame(0.3);
        assert_eq!(read(db, Some(41)).unwrap()[0].tracks, [2, 1]);
        assert!(runtime.find("tanda-drop-indicator").is_none());

        click(&mut runtime, "tanda-track-description-41-1");
        runtime.key(KeyEvent {
            key: Key::Up,
            mods: Mods::default(),
        });
        runtime.frame(0.3);
        assert_eq!(read(db, Some(41)).unwrap()[0].tracks, [1, 2]);
        click(&mut runtime, "tanda-41/edit");
        assert!(runtime.find("tanda-name").is_none());
        assert!(runtime.find("tanda-save").is_none());
        runtime.update(|_, tx| tx.focus_when_shown_in("tanda-draft-0", "preview", true));
        runtime.frame(0.3);
        for (key, end) in [(Key::Down, 1), (Key::Up, 0)] {
            runtime.key(KeyEvent { key, mods: Mods { shift: true, ..Default::default() } });
            runtime.frame(0.3);
            let editor = runtime.state.music.tanda_form.as_ref().unwrap().editor.as_ref().unwrap();
            assert_eq!(editor.draft_range, Some((0, end)));
        }
        for (key, order) in [(Key::Down, [2, 1]), (Key::Up, [1, 2])] {
            runtime.key(KeyEvent { key, mods: Mods { cmd: true, ..Default::default() } });
            runtime.frame(0.3);
            assert_eq!(read(db, Some(41)).unwrap()[0].tracks, order);
        }
        let (_, track_y) = runtime.find("tanda-draft-0/preview").unwrap();
        let (_, search_y) = runtime.find("tanda-search").unwrap();
        assert!(track_y < search_y);
        click(&mut runtime, "tanda-draft-0/track-audio-settings-button");
        click(&mut runtime, "track-tab-playback");
        assert!(runtime.find("track-audio-playback-start").is_some());
        click(&mut runtime, "music-track-cancel");
        assert_eq!(runtime.state.music.tanda_form.as_ref().unwrap().tracks, [1, 2]);
        let (x, y) = runtime.find("tanda-draft-details-0").unwrap();
        runtime.pointer_move(x, y);
        runtime.frame(0.3);
        assert!(runtime.find("track-details-panel").is_some());
        runtime.pointer_move(0.0, 0.0);
        runtime.frame(0.3);
        runtime.frame(0.3);
        assert!(runtime.find("track-details-panel").is_none());
        click(&mut runtime, "tanda-draft-0/preview");
        // The empty test file fails decoding before an audio device is opened.
        assert!(runtime.find("audio-notice-dialog/header/close").is_some());
        click(&mut runtime, "audio-notice-dialog/header/close");
        click(&mut runtime, "tanda-search");
        for character in "unique search".chars() {
            runtime.key(KeyEvent {
                key: Key::Text(character.to_string()),
                mods: Mods::default(),
            });
        }
        runtime.frame(0.3);
        assert!(runtime.find("tanda-result-1/add").is_none());
        click(&mut runtime, "tanda-result-3/track-audio-settings-button");
        assert!(runtime.find("music-track-title").is_some());
        click(&mut runtime, "music-track-cancel");
        click(&mut runtime, "tanda-result-3/preview");
        assert!(runtime.find("audio-notice-dialog/header/close").is_some());
        click(&mut runtime, "audio-notice-dialog/header/close");
        click(&mut runtime, "tanda-result-3/add");
        assert_eq!(read(db, Some(41)).unwrap()[0].tracks, [1, 2, 3]);
        click(&mut runtime, "tanda-result-3/add");
        assert_eq!(
            runtime.state.music.tanda_form.as_ref().unwrap().tracks,
            [1, 2, 3]
        );

        let form = runtime.state.music.tanda_form.as_ref().unwrap();
        let [_, top, _, height] = form.editor.as_ref().unwrap().viewport.rect.get();
        let (x, from) = runtime
            .find("tanda-draft-0/tanda-draft-track-description")
            .unwrap();
        let target = top + TRACK_HEIGHT * 1.6;
        assert!(target < top + height);
        runtime.pointer_move(x, from);
        runtime.pointer_down(x, from);
        runtime.pointer_move(x, target);
        runtime.frame(0.1);
        runtime.pointer_up(x, target);
        runtime.frame(0.3);
        assert_eq!(
            runtime.state.music.tanda_form.as_ref().unwrap().tracks,
            [2, 1, 3]
        );
        assert_eq!(read(db, Some(41)).unwrap()[0].tracks, [2, 1, 3]);
        for (shift, tracks) in [(false, [1, 2, 3]), (true, [2, 1, 3])] {
            runtime.key(KeyEvent {
                key: Key::Command('z'),
                mods: Mods { cmd: true, shift, ..Default::default() },
            });
            runtime.frame(0.3);
            assert_eq!(runtime.state.music.tanda_form.as_ref().unwrap().tracks, tracks);
            assert_eq!(read(db, Some(41)).unwrap()[0].tracks, tracks);
        }
        click(&mut runtime, "tanda-tab-information");
        click(&mut runtime, "tanda-rating/rating-stars/star-4");
        click(&mut runtime, "tanda-tab-tracks");
        click(&mut runtime, "tanda-draft-0/remove");
        let saved = read(db, Some(41)).unwrap().pop().unwrap();
        assert_eq!(saved.tracks, [1, 3]);
        assert_eq!(saved.rating, None);
        assert!(runtime.find("tanda-save").is_some());
        click(&mut runtime, "tanda-cancel");
        click(&mut runtime, "tanda-41/edit");
        let reopened = runtime.state.music.tanda_form.as_ref().unwrap();
        assert_eq!(reopened.tracks, [1, 3]);
        assert_eq!(reopened.rating, None);
        assert!(runtime.find("tanda-save").is_none());
        click(&mut runtime, "tanda-tab-information");
        click(&mut runtime, "tanda-rating/rating-stars/star-4");
        let (x, y) = runtime.find("tanda-information-scroll").unwrap();
        runtime.wheel(x, y, -300.0);
        runtime.frame(0.3);
        click(&mut runtime, "tanda-tags-trigger");
        click(&mut runtime, "option1");
        let summary = runtime
            .elements()
            .into_iter()
            .find(|item| item.text.as_deref() == Some("complex, dramatic"))
            .unwrap();
        assert!(summary.visible[2] >= summary.text_size.unwrap()[0]);
        assert!(summary.visible[3] >= summary.text_size.unwrap()[1]);
        click(&mut runtime, "tanda-remove-tag-trigger");
        click(&mut runtime, "option0");
        click(&mut runtime, "tanda-tags-trigger");
        click(&mut runtime, "option0");
        click(&mut runtime, "tanda-tags-new");
        for character in "Fin de soirée".chars() {
            runtime.key(KeyEvent {
                key: Key::Text(character.to_string()),
                mods: Mods::default(),
            });
        }
        runtime.frame(0.3);
        click(&mut runtime, "tanda-save");
        let saved = read(db, Some(41)).unwrap().pop().unwrap();
        assert_eq!(saved.rating, Some(4));
        assert_eq!(saved.tracks, [1, 3]);
        assert_eq!(saved.tags, ["dramatic", "Fin de soirée"]);
        assert_eq!(saved.created_at.as_deref(), Some("2026-11-29"));
        assert!(read(db, Some(40)).unwrap()[0].created_at.is_none());

        runtime.set_viewport((1080.0, 740.0), 1.0);
        runtime.frame(0.3);
        for star in 1..=5 {
            assert!(runtime.find(&format!("tanda-41/rating-stars/star-{star}")).is_some());
        }
        click(&mut runtime, "tanda-41/rating-stars/star-5");
        assert_eq!(read(db, Some(41)).unwrap()[0].rating, Some(5));
        assert!(runtime.state.music.tanda_form.is_none());
        click(&mut runtime, "tandas-advanced-search");
        click(&mut runtime, "tandas-rating-filter-trigger");
        click(&mut runtime, "option6");
        assert!(runtime.find("tanda-41/edit").is_some());
        assert!(runtime.find("tanda-40/edit").is_none());
        click(&mut runtime, "tanda-41/rating-stars/star-5");
        assert_eq!(read(db, Some(41)).unwrap()[0].rating, None);
        assert!(runtime.find("tanda-41/edit").is_none());
        click(&mut runtime, "tandas-reset-filters");
        let edit = runtime.find("tanda-41/edit").unwrap();
        let broadcast = runtime.find("tanda-41/broadcast").unwrap();
        assert!(broadcast.0 > edit.0);
        assert_eq!(broadcast.1, edit.1);
        db.execute(
            "UPDATE tracks SET eq_bass = 4, playback_speed = 107, playback_gain_db = 3,
                               playback_start_ms = 250, playback_end_ms = 22000 WHERE id = 1",
            [],
        ).unwrap();
        click(&mut runtime, "tanda-41/broadcast");
        write_equalizer(db, 41, Some([0; 3])).unwrap();
        click(&mut runtime, "tanda-41/broadcast");
        write_equalizer(db, 41, Some([-2, 1, 4])).unwrap();
        assert_eq!(queued(&runtime), [1, 3, 1, 3]);
        let entries = crate::broadcast::read_entries(db).unwrap();
        assert_eq!(
            entries.iter().map(|entry| entry.equalizer).collect::<Vec<_>>(),
            [None, None, Some([0; 3]), Some([0; 3])]
        );
        let individual = entries[0].playback(&settings).unwrap();
        let tanda = entries[2].playback(&settings).unwrap();
        assert_eq!(individual.audio.gains, [4, 0, 0]);
        assert_eq!(tanda.audio.gains, [0; 3]);
        assert_eq!(tanda.audio.speed, 107);
        assert_eq!(tanda.audio.gain_db, 3);
        assert_eq!((tanda.start_ms, tanda.end_ms), (250, Some(22000)));
        click(&mut runtime, "tanda-41/edit");
        click(&mut runtime, "tanda-tab-information");
        click(&mut runtime, "tanda-track-color-trigger");
        click(&mut runtime, "tanda-track-color-palette/turquoise");
        click(&mut runtime, "tanda-edit-dialog/header/close");
        assert!(runtime
            .state
            .audio
            .broadcast
            .entries
            .iter()
            .all(|entry| entry.color.is_none()));
        click(&mut runtime, "tanda-41/edit");
        click(&mut runtime, "tanda-tab-information");
        click(&mut runtime, "tanda-track-color-trigger");
        click(&mut runtime, "tanda-track-color-palette/turquoise");
        click(&mut runtime, "tanda-tab-tracks");
        click(&mut runtime, "tanda-save");
        assert!(runtime
            .state
            .audio
            .broadcast
            .entries
            .iter()
            .all(|entry| entry.color.is_some_and(|color| color.id == "turquoise")));
        click(&mut runtime, "t-broadcast");
        assert!(runtime.elements().iter().any(|element| {
            element.path.contains("/broadcast-track-")
                && element.fill == TrackColor::from_id(Some("turquoise")).unwrap().color()
        }));
        click(&mut runtime, "t-tandas");
        click(&mut runtime, "tanda-41/edit");
        click(&mut runtime, "tanda-tab-information");
        assert!(has_text(&runtime, "Turquoise"));
        click(&mut runtime, "tanda-track-color-trigger");
        runtime.frame(1.0);
        click(&mut runtime, "tanda-track-color-palette/default");
        assert!(matches!(
            runtime.state.music.tanda_form.as_ref().unwrap().editor.as_ref().unwrap().track_color,
            Some(None)
        ));
        runtime.frame(1.0);
        click(&mut runtime, "tanda-save");
        assert!(runtime
            .state
            .audio
            .broadcast
            .entries
            .iter()
            .all(|entry| entry.color.is_none()));
        let groups: Vec<_> = crate::broadcast::graph_tandas(&runtime.state.audio.broadcast.entries)
            .map(|group| group.iter().map(|entry| entry.track).collect::<Vec<_>>())
            .collect();
        assert_eq!(groups, [vec![1, 3], vec![1, 3]]);
        std::fs::remove_file(directory.path().join("3.wav")).unwrap();
        click(&mut runtime, "tanda-41/broadcast");
        assert_eq!(queued(&runtime), [1, 3, 1, 3]);
        assert!(runtime
            .state
            .error
            .as_ref()
            .unwrap()
            .1
            .contains("Unique search hit"));
        click(&mut runtime, "app-error-dialog/header/close");

        click(&mut runtime, "tanda-41/edit");
        click(&mut runtime, "tanda-delete-request");
        runtime.update(|_, tx| tx.focus("tanda-delete-confirm", true));
        runtime.frame(0.3);
        runtime.key(KeyEvent { key: Key::Enter, mods: Mods::default() });
        runtime.frame(0.3);
        assert!(runtime.find("tanda-delete-confirm").is_some());
        assert_eq!(read(db, Some(41)).unwrap()[0].tracks, [1, 3]);
        click(&mut runtime, "tanda-keep");
        assert_eq!(read(db, Some(41)).unwrap()[0].tracks, [1, 3]);
        click(&mut runtime, "tanda-draft-0/remove");
        assert_eq!(read(db, Some(41)).unwrap()[0].tracks, [3]);
        click(&mut runtime, "tanda-draft-0/remove");
        click(&mut runtime, "tanda-keep");
        assert_eq!(read(db, Some(41)).unwrap()[0].tracks, [3]);
        click(&mut runtime, "tanda-draft-0/remove");
        click(&mut runtime, "tanda-delete-confirm");
        assert!(read(db, Some(41)).unwrap().is_empty());
        assert!(runtime.find("tanda-41/edit").is_none());

        click(&mut runtime, "tanda-40/edit");
        click(&mut runtime, "tanda-delete-request");
        click(&mut runtime, "tanda-delete-confirm");
        assert!(read(db, Some(40)).unwrap().is_empty());
        assert!(directory.path().join("1.wav").is_file());
    }
}
