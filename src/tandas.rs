use crate::{
    audio,
    audio_ui::{PreviewSource, PreviewTrack},
    broadcast::{BroadcastTanda, Entry},
    catalog::{self, instrumental_label, Catalog, PlaybackMode, Settings, Tab, Track},
    i18n::Language,
    music_ui::{self, ADD_ICON, EDIT_ICON, INFO_ICON},
    playlist_import, playlists,
    track_audio_ui,
    track_color::{self, TrackColor},
    track_edit::{self, Names},
    ui::{self, App},
};
use rune::{
    col, el, icon, row, text, Align, Color, Cursor, Cx, Drag, El, GrowthSpec, HasPopup, Icon, Key, Live,
    Phase, ScrollSpec, TextEdit, TextStyle, Tx,
};
use rune_kit::{
    ButtonVariant, ControlSize, Dialog, IconButtonVariant, Menu, MenuItem, Placement, ScrollBar,
    ScrollBarStyle, SelectAppearance, State, TextArea, TextInput,
};
use crate::appearance::{Button, IconButton, Role};
use rusqlite::{params, Connection, TransactionBehavior};
use std::{
    borrow::Cow,
    cmp::Reverse,
    collections::{BTreeSet, HashMap, HashSet},
    error::Error,
    rc::Rc,
};

mod generation;
pub(crate) use generation::{dialog as generation_dialog, GenerationForm};

const EDIT_TRACKS: &str = "tanda-edit-tracks";
const SEARCH_RESULTS: &str = "tanda-search-results";
const TANDAS_SCROLL: &str = "tandas-scroll";
const TRACK_HEIGHT: f32 = 52.0;
const SEARCH_HEIGHT: f32 = 52.0;
const GRIP_WIDTH: f32 = 26.0;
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
    title: Option<String>,
    orchestra: Option<String>,
    orchestra_id: Option<i64>,
    orchestra_rank: Option<i64>,
    musical_type: String,
    type_id: i64,
    comment: Option<String>,
    created_at: Option<String>,
    rating: Option<u8>,
    tags: Vec<String>,
    tracks: Vec<i64>,
}

impl Tanda {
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
}

impl TandaSort {
    const OPTIONS: [Self; 3] = [Self::NewestFirst, Self::OldestFirst, Self::Orchestra];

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
        }
    }

    fn sort(self, matches: &mut [usize], tandas: &[Tanda]) {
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

    fn matches<'a>(
        &self,
        tanda: &Tanda,
        words: &[String],
        track_by_id: &impl Fn(i64) -> Option<&'a Track>,
    ) -> bool {
        let orchestra_matches = match &self.orchestra {
            OrchestraFilter::Instrumental => tanda.is_instrumental(track_by_id),
            OrchestraFilter::All => true,
            OrchestraFilter::Named(name) => tanda.orchestra.as_ref() == Some(name),
        };
        let instrumentals =
            self.instrumentals || words.iter().any(|word| catalog::instrumental_search_word(word));
        let in_scope = orchestra_matches
            && self
                .musical_type
                .as_ref()
                .is_none_or(|ty| ty == &tanda.musical_type)
            && self.tag.as_ref().is_none_or(|tag| tanda.tags.contains(tag))
            && self
                .stars
                .is_none_or(|stars| stars == tanda.rating.unwrap_or(0))
            && (!instrumentals || tanda.has_only_instrumental_tracks(track_by_id));
        if !in_scope || words.is_empty() {
            return in_scope;
        }
        let metadata = tanda
            .title
            .iter()
            .chain(&tanda.orchestra)
            .chain([&tanda.musical_type])
            .chain(&tanda.comment)
            .chain(&tanda.tags)
            .map(|value| catalog::key(value))
            .collect::<Vec<_>>();
        words.iter().all(|word| {
            catalog::instrumental_search_word(word)
                || metadata.iter().any(|value| value.contains(word))
                || tanda
                    .tracks
                    .iter()
                    .filter_map(|&id| track_by_id(id))
                    .any(|track| track.search.contains(word))
        })
    }
}

pub(crate) struct TandaForm {
    tracks: Vec<i64>,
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
}

pub(crate) struct AddTrackForm {
    track: i64,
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
    viewport: ui::DragViewport,
    drag: Option<TrackDrag>,
    custom_title: bool,
    custom_type: bool,
    custom_orchestra: bool,
    confirm_delete: bool,
    track_color: Option<Option<TrackColor>>,
    gains: Option<[i8; 3]>,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum EditTab {
    #[default]
    Tracks,
    Details,
    Equalizer,
}

impl EditTab {
    fn label(self, lang: Language) -> &'static str {
        match self {
            Self::Tracks => lang.tr("Tracks", "Morceaux", "Temas"),
            Self::Details => lang.tr("Information", "Informations", "Información"),
            Self::Equalizer => lang.tr("Equalizer", "Égaliseur", "Ecualizador"),
        }
    }
}

pub(crate) struct TrackDrag {
    from: usize,
    target: Option<(usize, bool)>,
}

impl TrackDrag {
    fn destination(&self, anchor: usize, after: bool) -> usize {
        anchor - usize::from(self.from < anchor) + usize::from(after)
    }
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

fn choices(db: &Connection, table: &str) -> rusqlite::Result<Vec<(i64, String)>> {
    db.prepare(&format!(
        "SELECT id, name FROM {table} ORDER BY name COLLATE NOCASE, id"
    ))?
    .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
    .collect()
}

pub(crate) fn open(app: &mut App, tracks: Vec<i64>) {
    if !tracks.is_empty() {
        open_create(app, tracks, None);
    }
}

pub(crate) fn open_add_track(app: &mut App, track: i64) {
    load(app);
    app.music.add_to_tanda = Some(AddTrackForm {
        track,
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
        Some(tanda),
    );
}

fn open_create(app: &mut App, tracks: Vec<i64>, broadcast: Option<BroadcastTanda>) {
    let Ok((catalog, settings)) = &app.catalog else {
        return;
    };
    match TandaForm::new(&settings.db, tracks, None) {
        Ok(mut form) => {
            if let Some(tanda) = broadcast {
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
        let orchestras = choices(db, "orchestras")?;
        let types = choices(db, "musical_types")?;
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
            editor: original.as_ref().map(|_| TandaEditor::default()),
            original,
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

pub(crate) struct ImportTanda {
    pub title: String,
    pub tracks: Vec<i64>,
    orchestra: i64,
    musical_type: i64,
}

pub(crate) struct ImportTandaGroup {
    pub playlist: String,
    pub tandas: Vec<ImportTanda>,
}

pub(crate) fn suggest_from_import<'a>(
    db: &Connection,
    catalog: &Catalog,
    playlists: impl Iterator<Item = (&'a playlists::Playlist, &'a playlist_import::Import)>,
) -> rusqlite::Result<Vec<ImportTandaGroup>> {
    let tracks_by_id: HashMap<_, _> = catalog
        .music_tracks
        .iter()
        .map(|track| (track.id, track))
        .collect();
    let mut durations = HashMap::new();
    let mut groups = Vec::new();
    let types = choices(db, "musical_types")?;
    let type_ids = type_ids(&types);
    for (playlist, import) in playlists.filter(|(playlist, _)| !playlist.is_cortina) {
        let entries: Vec<_> = playlist
            .tracks
            .iter()
            .zip(&import.tracks)
            .map(|(entry, source)| (source.position, entry.track))
            .collect();
        let tandas: Vec<_> = playlist_import::detect_tandas(&entries, |id| {
            *durations.entry(id).or_insert_with(|| {
                audio::track_duration(tracks_by_id.get(&id)?.file_path.as_deref()?)
            })
        })
        .into_iter()
        .filter_map(|tracks| {
            let suggestion = suggest(
                tracks.iter().filter_map(|id| tracks_by_id.get(id).copied()),
                &type_ids,
            );
            Some(ImportTanda {
                title: suggestion.title,
                orchestra: suggestion.orchestra?,
                musical_type: suggestion.musical_type?,
                tracks,
            })
        })
        .collect();
        if !tandas.is_empty() {
            groups.push(ImportTandaGroup {
                playlist: playlist.name.clone(),
                tandas,
            });
        }
    }
    Ok(groups)
}

pub(crate) fn save_import<'a>(
    settings: &mut Settings,
    drafts: impl Iterator<Item = &'a ImportTanda>,
) -> rusqlite::Result<()> {
    let tx = settings
        .db
        .transaction_with_behavior(TransactionBehavior::Immediate)?;
    for draft in drafts {
        create(
            &tx,
            &draft.title,
            draft.orchestra,
            draft.musical_type,
            "",
            None,
            &draft.tracks,
        )?;
    }
    tx.commit()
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

fn insert(settings: &mut Settings, form: &TandaForm) -> Result<Option<Vec<Track>>, Box<dyn Error>> {
    let (Some(orchestra), Some(musical_type)) = (form.orchestra, form.musical_type) else {
        return Err(rusqlite::Error::QueryReturnedNoRows.into());
    };
    let lang = settings.language();
    let tx = settings
        .db
        .transaction_with_behavior(TransactionBehavior::Immediate)?;
    let tracks = if let Some(entries) = &form.broadcast_entries {
        broadcast_tracks(&tx, &mut playlists::music_files(&tx)?, entries, lang)?
    } else {
        form.tracks.clone()
    };
    let id = create(
        &tx,
        form.name.text.trim(),
        form.orchestras[orchestra].0,
        form.types[musical_type].0,
        form.comment.text.trim(),
        form.rating,
        &tracks,
    )?;
    form.tags.write(&tx, id, "tags", "tanda_tags", "tanda_id", "tag_id")?;
    let library = form
        .broadcast_entries
        .as_ref()
        .map(|_| catalog::read_tracks(&tx, true))
        .transpose()?;
    tx.commit()?;
    Ok(library)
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

fn insert_broadcast_batch(
    settings: &mut Settings,
    drafts: &[BroadcastTanda],
) -> Result<(usize, Vec<Track>), Box<dyn Error>> {
    let lang = settings.language();
    let tx = settings.db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let mut existing: HashSet<_> = read(&tx, None)?.into_iter().map(|tanda| tanda.tracks).collect();
    let mut files = playlists::music_files(&tx)?;
    let mut saved = 0;
    for draft in drafts {
        let tracks = broadcast_tracks(&tx, &mut files, &draft.entries, lang)?;
        if existing.insert(tracks.clone()) {
            create(&tx, &draft.title, draft.orchestra, draft.musical_type, "", None, &tracks)?;
            saved += 1;
        }
    }
    let library = catalog::read_tracks(&tx, true)?;
    tx.commit()?;
    Ok((saved, library))
}

pub(crate) fn save_broadcast_batch(app: &mut App) {
    let drafts = std::mem::take(&mut app.audio.broadcast.pending_tandas);
    if drafts.is_empty() {
        return;
    }
    let lang = app.language();
    let Ok((catalog, settings)) = &mut app.catalog else {
        return;
    };
    match insert_broadcast_batch(settings, &drafts) {
        Ok((saved, library)) => {
            catalog.music_tracks = library;
            app.music.invalidate();
            load(app);
            let skipped = drafts.len() - saved;
            app.audio.broadcast.tanda_notice = Some(match lang {
                Language::English => format!("Saved: {saved} · Duplicates skipped: {skipped}"),
                Language::French => format!("Enregistrées : {saved} · Doublons ignorés : {skipped}"),
                Language::Spanish => format!("Guardadas: {saved} · Duplicados omitidos: {skipped}"),
            });
        }
        Err(error) => app.error = Some((
            lang.tr(
                "Could not save the tandas",
                "Impossible d’enregistrer les tandas",
                "No se pudieron guardar las tandas",
            ),
            error.to_string(),
        )),
    }
}

fn write_tracks(
    db: &Connection,
    id: i64,
    tracks: &[i64],
    original: &[i64],
) -> rusqlite::Result<()> {
    let mut link = db.prepare(
        "INSERT INTO tanda_tracks (tanda_id, position, track_id)
         SELECT ?1, ?2, id FROM tracks WHERE id = ?3 AND (?4 OR (is_user_track = 1 AND is_local = 1))",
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

fn submit_add_track(app: &mut App) {
    let (Some(form), Ok((_, settings))) = (&app.music.add_to_tanda, &app.catalog) else {
        return;
    };
    let Some(tanda) = form.selected else { return };
    let track = form.track;
    let result = settings.db.execute(
        "INSERT INTO tanda_tracks (tanda_id, position, track_id)
         SELECT ?1,
                (SELECT COALESCE(MAX(position), 0) + 1 FROM tanda_tracks WHERE tanda_id = ?1),
                id
         FROM tracks
         WHERE id = ?2 AND is_user_track = 1 AND is_local = 1 AND is_cortina = 0
           AND NOT EXISTS (SELECT 1 FROM tanda_tracks WHERE tanda_id = ?1 AND track_id = ?2)",
        params![tanda, track],
    );
    let error = match result {
        Ok(0) => {
            load(app);
            if let Some(form) = &mut app.music.add_to_tanda {
                form.selected = None;
            }
            if app.music.tandas.iter().any(|t| t.id == tanda && t.tracks.contains(&track)) {
                return;
            }
            app.language().tr(
                "The track is no longer available in Tangos.",
                "Le morceau n’est plus disponible dans Tangos.",
                "El tema ya no está disponible en Tangos.",
            ).to_owned()
        }
        Ok(_) => {
            close_add_track(app);
            load(app);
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
    if let Some(form) = &app.music.tanda_form {
        if form.original.is_some() {
            if form.tracks.is_empty() {
                request_delete(app);
            } else {
                save_edit(app, false);
            }
            return;
        }
    }
    let (Some(form), Ok((catalog, settings))) = (&app.music.tanda_form, &mut app.catalog) else {
        return;
    };
    if !form.can_create() {
        return;
    }
    match insert(settings, form) {
        Ok(library) => {
            if let Some(library) = library {
                catalog.music_tracks = library;
                app.music.invalidate();
            } else if form.editor.is_none() {
                app.music.clear_selection();
            }
            close(app);
            load(app);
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

fn open_edit(app: &mut App, id: i64) {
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
    match settings.db.execute(
        "UPDATE tandas SET rating = ?2 WHERE id = ?1",
        params![id, rating],
    ) {
        Ok(1) => tanda.rating = rating,
        Ok(_) => load(app),
        Err(error) => app.error = Some((edit_error(app.language()), error.to_string())),
    }
}

fn reorder_tanda(app: &mut App, id: i64, from: usize, to: usize) -> bool {
    let lang = app.language();
    let (Some(tanda), Ok((_, settings))) = (
        app.music.tandas.iter_mut().find(|tanda| tanda.id == id),
        &mut app.catalog,
    ) else {
        return false;
    };
    if from == to || from >= tanda.tracks.len() || to >= tanda.tracks.len() {
        return false;
    }
    let mut tracks = tanda.tracks.clone();
    let track = tracks.remove(from);
    tracks.insert(to, track);
    if tracks == tanda.tracks {
        return true;
    }
    let result = (|| {
        let tx = settings
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if !read(&tx, Some(id))?
            .first()
            .is_some_and(|saved| saved.tracks == tanda.tracks)
        {
            return Ok(false);
        }
        replace_tracks(&tx, id, &tracks, &tanda.tracks)?;
        tx.commit()?;
        Ok::<_, rusqlite::Error>(true)
    })();
    match result {
        Ok(true) => {
            tanda.tracks = tracks;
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
            let color = editor.track_color.filter(|_| !delete);
            let gains = editor.gains.filter(|_| !delete);
            if color.is_some() || gains.is_some() {
                let ids: HashSet<_> = form.tracks.iter().copied().collect();
                for track in catalog
                    .music_tracks
                    .iter_mut()
                    .chain(&mut catalog.tracks)
                    .filter(|track| ids.contains(&track.id))
                {
                    if let Some(color) = color {
                        track.color = color;
                    }
                    if let Some(gains) = gains {
                        track.audio.gains = gains;
                    }
                }
                app.music.revision += 1;
                if let Some(gains) = gains {
                    for &id in &ids {
                        app.audio.apply_preview_track_audio(id, Some(gains), None, None, lang);
                    }
                    app.audio
                        .broadcast
                        .sync_track_audio(settings, &form.tracks, Some(gains), None, false);
                } else {
                    app.audio.broadcast.refresh(settings);
                }
            }
            close(app);
            load(app);
        }
        Ok(false) => {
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
        Err(error) => app.error = Some((edit_error(lang), error.to_string())),
    }
}

fn update(
    settings: &mut Settings,
    form: &TandaForm,
    original: &Tanda,
    delete: bool,
) -> rusqlite::Result<bool> {
    let tx = settings
        .db
        .transaction_with_behavior(TransactionBehavior::Immediate)?;
    let id = original.id;
    if read(&tx, Some(id))?.first() != Some(original) {
        return Ok(false);
    }
    if delete {
        tx.execute("DELETE FROM tandas WHERE id = ?1", [id])?;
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
        replace_tracks(&tx, id, &form.tracks, &original.tracks)?;
        if let Some(color) = form.editor.as_ref().and_then(|edit| edit.track_color) {
            tx.execute(
                "UPDATE tracks SET display_color = ?2
                 WHERE id IN (SELECT track_id FROM tanda_tracks WHERE tanda_id = ?1)",
                params![id, color.map(|color| color.id)],
            )?;
        }
        if let Some([bass, mid, treble]) = form.editor.as_ref().and_then(|edit| edit.gains) {
            tx.execute(
                "UPDATE tracks SET eq_bass = ?2, eq_mid = ?3, eq_treble = ?4
                 WHERE id IN (SELECT track_id FROM tanda_tracks WHERE tanda_id = ?1)",
                params![id, bass, mid, treble],
            )?;
        }
        form.tags
            .write(&tx, id, "tags", "tanda_tags", "tanda_id", "tag_id")?;
    }
    tx.commit()?;
    Ok(true)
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

pub(crate) fn add_track_dialog(app: &App, form: &AddTrackForm, layers: &mut Vec<El>) {
    let Ok((catalog, _)) = &app.catalog else { return };
    let kit = &app.dialog_kit();
    let lang = app.language();
    let scroll = "tanda-add-results";
    let filters = TandaFilters::default();
    let words = catalog::search_words(&form.query.text);
    let tracks = (!words.is_empty()).then(|| track_index(catalog));
    let track_by_id = |id| indexed_track(catalog, tracks.as_ref()?, id);
    let tandas = &app.music.tandas;
    let mut matches: Vec<_> = tandas
        .iter()
        .enumerate()
        .filter(|(_, tanda)| filters.matches(tanda, &words, &track_by_id))
        .map(|(index, _)| index)
        .collect();
    filters.sort.sort(&mut matches, tandas);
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
            let added = tanda.tracks.contains(&form.track);
            let selected = form.selected == Some(id);
            let name = tanda.title.as_deref().unwrap_or_else(|| untitled(lang));
            let label = [Some(name), tanda.orchestra.as_deref(), Some(&tanda.musical_type)]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" · ");
            let status = lang.tr("Already added", "Déjà ajouté", "Ya añadido");
            let accessible = if added { format!("{label} · {status}") } else { label.clone() };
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
    Dialog::new("music-add-tanda", add_track_label(lang))
        .description(track_title(catalog.find_track(form.track), lang))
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
                        .child(ui::action(lang.cancel()).on_press(close_add_track).build(kit))
                        .child(
                            ui::action(lang.tr("Add", "Ajouter", "Añadir"))
                                .variant(ButtonVariant::Submit)
                                .disabled(form.selected.is_none())
                                .on_press(submit_add_track)
                                .build(kit)
                                .key("tanda-add-submit"),
                        ),
                ),
        )
        .build(kit, layers);
}

pub(crate) fn dialog(app: &App, form: &TandaForm, layers: &mut Vec<El>) {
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
        form.tracks.is_empty()
            || ((!form.name.text.trim().is_empty() || untitled) && form.musical_type.is_some())
    } else {
        form.can_create()
    };
    let content = match &form.editor {
        Some(edit) => {
            let panel = match edit.tab {
                EditTab::Tracks => editor_tracks(app, form, edit, &mut popups),
                EditTab::Details => col()
                    .key("tanda-information-scroll")
                    .w_full()
                    .grow(1.0)
                    .min_h(0.0)
                    .scroll(ScrollSpec::default())
                    .child(col().w_full().pr(16.0).child(details_fields(app, form, kit, &mut popups)))
                    .scroll_bar_styled(ScrollBarStyle::from_kit(kit).always_visible()),
                EditTab::Equalizer => kit.scroll_bar(
                    col()
                        .key("tanda-equalizer-scroll")
                        .w_full()
                        .grow(1.0)
                        .min_h(0.0)
                        .scroll(ScrollSpec::default())
                        .child(editor_equalizer(app, form, edit)),
                ),
            };
            col()
                .w_full()
                .h(EDIT_HEIGHT)
                .shrink()
                .min_h(0.0)
                .gap(12.0)
                .child(editor_tabs(app, edit.tab, heading, editing))
                .child(
                    col()
                        .key("tanda-edit-panel")
                        .role("tabpanel")
                        .label(edit.tab.label(lang))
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
                .child(details_fields(app, form, kit, &mut popups)),
        )
        .shrink()
        .min_h(0.0),
    };
    Dialog::new(key, heading)
        .open(true)
        .width(if has_editor { EDIT_WIDTH } else { 600.0 })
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
                .child(
                    row()
                        .flex_wrap()
                        .justify_end()
                        .center_y()
                        .gap(8.0)
                        .children(
                            has_editor
                                .then(|| app.audio.preview_transport(app, ControlSize::Regular))
                                .flatten()
                                .map(|control| control.key("tanda-preview-transport")),
                        )
                        .children(editing.then(|| {
                            ui::action(delete_label(lang))
                                .variant(ButtonVariant::Danger)
                                .on_press(request_delete)
                                .build(kit)
                                .key("tanda-delete-request")
                        }))
                        .child(
                            ui::action(lang.cancel())
                                .on_press(close)
                                .build(kit)
                                .key("tanda-cancel"),
                        )
                        .child(
                            ui::action(button)
                                .variant(ButtonVariant::Submit)
                                .disabled(!can_submit)
                                .on_press(submit)
                                .build(kit)
                                .key(button_key),
                        ),
                ),
        )
        .build(kit, layers);
    layers.extend(popups);
}

fn editor_tabs(app: &App, active: EditTab, heading: &str, editing: bool) -> El {
    let kit = &app.dialog_kit();
    let lang = app.language();
    row()
        .key("tanda-edit-tabs")
        .role("tablist")
        .label(heading)
        .focus_group()
        .flex_wrap()
        .gap(4.0)
        .children(
            [
                (EditTab::Tracks, "tanda-tab-tracks", &TRACKS_ICON),
                (EditTab::Details, "tanda-tab-information", &INFO_ICON),
                (EditTab::Equalizer, "tanda-tab-equalizer", &track_audio_ui::EQUALIZER_ICON),
            ]
            .into_iter()
            .filter(|(tab, _, _)| editing || *tab != EditTab::Equalizer)
            .map(|(tab, key, icon)| {
                let selected = active == tab;
                let button = Button::new(tab.label(lang))
                    .icon(icon)
                    .variant(ButtonVariant::Ghost)
                    .state(if selected { State::Pressed } else { State::Rest })
                    .on_press(move |app: &mut App| {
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
                    })
                    .build(kit)
                    .key(key)
                    .role("tab")
                    .focus_selected(selected);
                if selected {
                    button.outline(1.0, -1.0, kit.c.border_base)
                } else {
                    button
                }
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
    let orchestra_select = ui::select(
        app,
        "tanda-orchestra",
        orchestra,
        orchestras,
        orchestra_index,
        choose,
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
    .appearance(SelectAppearance::Field)
    .fill()
    .menu_width(field_width)
    .build(kit, popups)
    .max_w(field_width);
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
    .build(kit, popups)
    .max_w(field_width);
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
        })
        .build(&field_kit)
        .key("tanda-name");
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
            .child(col().gap(4.0).child(ui::copy(name, kit)).child(name_input))
            .child(orchestra_field)
            .child(type_field)
            .children(color_field)
            .child(rating_field)
            .child(tags)
            .child(notes_field)
    } else {
        fields
            .child(row().items_start().gap(10.0)
                .child(col().w(0.0).grow(1.0).min_w(0.0).child(name_input))
                .child(rating_field))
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

fn confirm_delete(app: &App, layers: &mut Vec<El>) {
    let lang = app.language();
    let kit = &app.dialog_kit();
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
    let label = delete_label(lang);
    Dialog::new("tanda-delete", label)
        .open(true)
        .fit()
        .close_label(lang.close())
        .on_close(cancel)
        .child(
            col()
                .padding(12.0)
                .gap(12.0)
                .child(ui::copy(
                    lang.tr(
                        "Delete this tanda? Its tracks will stay in your library.",
                        "Supprimer cette tanda ? Ses morceaux resteront dans votre bibliothèque.",
                        "¿Eliminar esta tanda? Sus temas permanecerán en tu biblioteca.",
                    ),
                    kit,
                ))
                .child(
                    row()
                        .justify_end()
                        .gap(8.0)
                        .child(
                            ui::action(lang.cancel())
                                .on_press(cancel)
                                .build(kit)
                                .key("tanda-keep"),
                        )
                        .child(
                            ui::action(label)
                                .variant(ButtonVariant::Danger)
                                .on_press(|app| save_edit(app, true))
                                .build(kit)
                                .key("tanda-delete-confirm"),
                        ),
                ),
        )
        .build(kit, layers);
}

fn read(db: &Connection, id: Option<i64>) -> rusqlite::Result<Vec<Tanda>> {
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
                o.ranking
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
                musical_type: row.get(4)?,
                type_id: row.get(5)?,
                comment: row.get(6)?,
                created_at: row.get(7)?,
                rating: row.get(8)?,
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

fn editor_tracks(app: &App, form: &TandaForm, edit: &TandaEditor, popups: &mut Vec<El>) -> El {
    let kit = &app.dialog_kit();
    let lang = app.language();
    let Ok((catalog, _)) = &app.catalog else {
        return el();
    };
    let count = form.tracks.len();
    let remove = lang.tr(
        "Remove from tanda",
        "Retirer de la tanda",
        "Quitar de la tanda",
    );
    let reorder = lang.tr(
        "Drag to reorder",
        "Faire glisser pour changer l’ordre",
        "Arrastra para cambiar el orden",
    );
    let viewport = edit.viewport.bind(
        col()
            .key(EDIT_TRACKS)
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .scroll(ScrollSpec::default())
            .children(form.tracks.iter().enumerate().map(|(index, &id)| {
                let track = catalog.find_track(id);
                let color = edit.track_color.unwrap_or_else(|| track.and_then(|track| track.color));
                let target = edit
                    .drag
                    .as_ref()
                    .and_then(|drag| drag.target)
                    .filter(|&(anchor, _)| anchor == index);
                row()
                    .key(format!("tanda-draft-{index}"))
                    .w_full()
                    .h(TRACK_HEIGHT)
                    .center_y()
                    .gap(6.0)
                    .pr(4.0)
                    .opacity(
                        if edit.drag.as_ref().is_some_and(|drag| drag.from == index) {
                            0.55
                        } else {
                            1.0
                        },
                    )
                    .child(
                        row()
                            .w(GRIP_WIDTH)
                            .min_w(GRIP_WIDTH)
                            .center()
                            .a11y_hidden()
                            .children(
                                (count > 1)
                                    .then(|| icon(&ui::GRIP_ICON, 16.0).color(kit.c.text_accent)),
                            ),
                    )
                    .children(color.map(|color| track_color::swatch(color, kit.c.text_base)))
                    .child(track_text(app, kit, track, false))
                    .child(music_ui::track_details_button(
                        app,
                        kit,
                        format!("tanda-draft-details-{index}"),
                        id,
                    ))
                    .children(crate::track_audio_ui::track_button(
                        app, id, "track-audio-settings-button", ControlSize::Regular,
                    ))
                    .child(track_audio_button(
                        app,
                        &app.kit,
                        id,
                        track,
                        PlaybackMode::Preview,
                        ControlSize::Regular,
                    ))
                    .child(
                        IconButton::new(kit.glyph.close)
                            .label(remove)
                            .help(remove)
                            .variant(IconButtonVariant::Ghost)
                            .on_press(move |app: &mut App| {
                                 if let Some(form) = &mut app.music.tanda_form {
                                     form.tracks.remove(index);
                                     refresh_draft_suggestion(app);
                                 }
                            })
                            .build(kit)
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
    let current = col()
        .w_full()
        .h(26.0 + count.clamp(1, 4) as f32 * TRACK_HEIGHT)
        .shrink()
        .min_h(0.0)
        .gap(6.0)
        .child(
            row()
                .w_full()
                .center_y()
                .gap(12.0)
                .child(
                    text(format!("{tracks_label} ({count})"))
                        .font(kit.ty.body_medium)
                        .color(kit.c.text_base),
                )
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
            col()
                .grow(1.0)
                .min_h(0.0)
                .child(
                    viewport
                        .scroll_bar_styled(ScrollBarStyle::from_kit(kit).always_visible())
                        .grow(1.0)
                        .min_h(0.0),
                )
                .children((count > 1).then(|| {
                    el().key("tanda-drag-lane")
                        .pin(Some(0.0), Some(0.0), None, Some(0.0))
                        .w(GRIP_WIDTH)
                        .max_h(count as f32 * TRACK_HEIGHT)
                        .wheel_scrolls(EDIT_TRACKS)
                        .cursor(if edit.drag.is_some() {
                            Cursor::Grabbing
                        } else {
                            Cursor::Grab
                        })
                        .help(reorder)
                        .on_drag(drag_track)
                }))
        });
    col()
        .w_full()
        .gap(12.0)
        .child(current)
        .child(el().w_full().h(1.0).fill(kit.c.border_base).a11y_hidden())
        .child(search(app, catalog, form, edit, popups))
}

fn editor_equalizer(app: &App, form: &TandaForm, edit: &TandaEditor) -> El {
    let kit = &app.dialog_kit();
    let lang = app.language();
    let panel = col().w_full().max_w(640.0).gap(16.0);
    let Ok((catalog, _)) = &app.catalog else {
        return panel;
    };
    let mut values = form
        .tracks
        .iter()
        .filter_map(|&id| catalog.find_track(id).map(|track| track.audio.gains));
    let Some(mut baseline) = values.next() else {
        return panel.child(ui::copy(lang.tr(
            "Add tracks to adjust the tanda equalizer.",
            "Ajoutez des morceaux pour régler l’égaliseur de la tanda.",
            "Añade temas para ajustar el ecualizador de la tanda.",
        ), kit).wrap());
    };
    let mut mixed = false;
    for gains in values {
        for (reference, gain) in baseline.iter_mut().zip(gains) {
            if *reference != gain {
                mixed = true;
                *reference = 0;
            }
        }
    }
    let gains = edit.gains.unwrap_or(baseline);
    panel
        .child(ui::copy(lang.tr(
            "When you save an equalizer adjustment, it applies to every track in this tanda, wherever it is played.",
            "À l’enregistrement, les réglages de l’égaliseur s’appliquent à chaque morceau de la tanda, partout où il est joué.",
            "Al guardar, los ajustes del ecualizador se aplican a cada tema de la tanda, dondequiera que se reproduzca.",
        ), kit).wrap())
        .children(mixed.then(|| ui::copy(lang.tr(
            "The tracks currently have different equalizer settings.",
            "Les morceaux ont actuellement des réglages différents.",
            "Los temas tienen ajustes distintos.",
        ), kit).wrap()))
        .child(track_audio_ui::equalizer_sliders(
            app,
            ["track-eq-bass", "track-eq-mid", "track-eq-treble"],
            gains,
            320.0,
            move |app, band, gain, _| {
                if let Some(edit) = app.music.tanda_form.as_mut().and_then(|form| form.editor.as_mut()) {
                    edit.gains.get_or_insert(gains)[band] = gain;
                }
            },
        ))
        .child(row().child(
            ui::action(lang.tr("Reset", "Réinitialiser", "Restablecer"))
                .variant(ButtonVariant::Outline)
                .disabled(gains == [0; 3] && (!mixed || edit.gains.is_some()))
                .on_press(|app: &mut App| {
                    if let Some(edit) = app.music.tanda_form.as_mut().and_then(|form| form.editor.as_mut()) {
                        edit.gains = Some([0; 3]);
                    }
                })
                .build(kit)
                .key("tanda-equalizer-reset"),
        ))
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
                if let Some((anchor, after)) =
                    target.filter(|&(index, _)| moved && !drag.cancelled() && index != state.from)
                {
                    let track = form.tracks.remove(state.from);
                    form.tracks.insert(state.destination(anchor, after), track);
                    refresh_draft_suggestion(app);
                }
            }
        }
    }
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
    let mut filter = |key,
                      labels,
                      names: BTreeSet<&String>,
                      current,
                      width,
                      field: fn(&mut TandaEditor) -> &mut Option<String>| {
        ui::name_select(
            app,
            key,
            labels,
            names.into_iter().cloned(),
            current,
            move |app, choice| {
                if let Some(editor) = app.music.tanda_form.as_mut().and_then(|form| form.editor.as_mut())
                {
                    *field(editor) = choice;
                    editor.search_filter_revision += 1;
                }
            },
        )
        .width(width)
        .build(kit, popups)
        .shrink()
        .min_w(0.0)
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
                .child(text(label).font(kit.ty.body_medium).color(kit.c.text_base))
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
                    types,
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
                    orchestras,
                    &edit.search_orchestra,
                    158.0,
                    |edit| &mut edit.search_orchestra,
                ))
                .child(filter(
                    "tanda-search-tag",
                    ui::tag_labels(lang),
                    tags,
                    &edit.search_tag,
                    138.0,
                    |edit| &mut edit.search_tag,
                )),
        );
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
                        Cow::Owned(format!("tanda-result-{}", catalog.music_tracks[keys[i]].id))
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
                        row()
                            .w_full()
                            .h(SEARCH_HEIGHT)
                            .center_y()
                            .gap(6.0)
                            .pr(4.0)
                             .child(track_text(app, kit, Some(track), false))
                            .child(music_ui::track_details_button(
                                app,
                                kit,
                                format!("tanda-result-details-{id}"),
                                id,
                            ))
                            .children(crate::track_audio_ui::track_button(
                                app, id, "track-audio-settings-button", ControlSize::Regular,
                            ))
                            .child(track_audio_button(
                                app,
                                &app.kit,
                                id,
                                Some(track),
                                PlaybackMode::Preview,
                                ControlSize::Regular,
                            ))
                            .child(
                                IconButton::new(if added { kit.glyph.check } else { &ADD_ICON })
                                    .control_size(ControlSize::Regular)
                                    .label(format!("{label} : {}", track_title(Some(track), lang)))
                                    .help(label)
                                    .disabled(added)
                                    .on_press(move |app: &mut App| {
                                        if let Some(form) = &mut app.music.tanda_form {
                                             if !form.tracks.contains(&id) {
                                                 form.tracks.push(id);
                                                 refresh_draft_suggestion(app);
                                             }
                                        }
                                    })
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

fn untitled(lang: Language) -> &'static str {
    lang.tr("Untitled", "Sans titre", "Sin título")
}

fn track_title(track: Option<&Track>, lang: Language) -> &str {
    track
        .map(|track| track.title.as_str())
        .filter(|title| !title.is_empty())
        .unwrap_or_else(|| untitled(lang))
}

fn track_audio_button(
    app: &App,
    kit: &rune_kit::Kit,
    id: i64,
    track: Option<&Track>,
    mode: PlaybackMode,
    size: ControlSize,
) -> El {
    let lang = app.language();
    let (glyph, variant, label, key) = match mode {
        PlaybackMode::Preview => {
            let label = lang.tr("Preview", "Préécouter", "Preescuchar");
            let (glyph, label, _) = app.audio.preview_action(
                PreviewSource::Track(PreviewTrack {
                    id,
                    playlist_entry: None,
                    as_cortina: false,
                }),
                lang,
                label,
                label,
            );
            (glyph, IconButtonVariant::Neutral, label, "preview")
        }
        PlaybackMode::Broadcast => (
            &ui::BROADCAST_TAB_ICON,
            IconButtonVariant::Submit,
            lang.tr(
                "Add to Broadcast",
                "Ajouter à la diffusion",
                "Añadir a la difusión",
            ),
            "broadcast",
        ),
    };
    IconButton::new(glyph)
        .control_size(size)
        .variant(variant)
        .label(format!("{label} : {}", track_title(track, lang)))
        .help(label)
        .disabled(!track.is_some_and(Track::can_find_file))
        .on_press(move |app: &mut App| {
            if let Ok((catalog, settings)) = &app.catalog {
                if let Some(track) = catalog.find_track(id) {
                    app.audio.search(settings, catalog, track, mode, None);
                }
            }
        })
        .build(kit)
        .key(key)
}

fn track_text(app: &App, kit: &rune_kit::Kit, track: Option<&Track>, in_card: bool) -> El {
    let lang = app.language();
    let title = track.map(|t|t.display_title(lang)).unwrap_or_else(||track_title(track,lang).to_owned());
    let missing = track.is_some_and(Track::missing_file);
    let title = if missing {
        format!("{} — {title}", ui::missing_file_label(lang))
    } else {
        title.to_owned()
    };
    let title = match track.filter(|_| !in_card) {
        Some(track) => {
            let orchestras = if track.orchestra_names.is_empty() {
                track.primary.clone()
            } else {
                track.orchestra_names.join(", ")
            };
            let singers = if track.singers.iter().all(|singer| instrumental_label(singer)) {
                lang.tr("Instrumental", "Instrumental", "Instrumental").to_owned()
            } else {
                track.singers.join(", ")
            };
            let orchestra = if orchestras.trim().is_empty() {
                "—"
            } else {
                &orchestras
            };
            format!("{orchestra} · {title} · {singers}")
        }
        None => title,
    };
    let title_style = if !in_card && track.is_some_and(|track| app.music.is_previewing(track, None)) {
        TextStyle { weight: 700.0, ..kit.ty.body_medium }
    } else {
        kit.ty.body_medium
    };
    let title_text = text(&title)
        .font(title_style)
        .color(if missing { kit.c.danger.fg } else { kit.c.text_base })
        .max_lines(1)
        .help(&title);
    let heading = if let Some(track) = track.filter(|_| in_card) {
        let instrumental = track.singers.is_empty();
        let singers = if instrumental {
            lang.tr("Instr.", "instru", "Instr.").to_owned()
        } else {
            track.singers.join(", ")
        };
        let singers_text = text(format!(" · {singers}"))
            .font(kit.ty.body)
            .color(if missing { kit.c.danger.fg } else { kit.c.text_base })
            .max_lines(1)
            .help(&singers);
        let singers_text = if instrumental {
            singers_text
        } else {
            singers_text.min_w(48.0).shrink()
        };
        row().center_y().child(title_text.shrink()).child(singers_text)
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
            let bpm = ui::playback_bpm_label(track.bpm, track.audio.speed);
            [
                Some(track.track_type.as_str()),
                Some(track.date.as_str()),
                track.genre.as_deref(),
                bpm.as_deref(),
            ]
            .map(|value| {
                value
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .unwrap_or("—")
            })
            .join(" - ")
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
    let first_line = row()
        .center_y()
        .gap(6.0)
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
            .children(bpm.map(|bpm| {
                text(bpm).font(kit.ty.text_small).color(kit.c.text_muted)
            }))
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
            .children(details)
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

fn orchestra_select(app: &App, layers: &mut Vec<El>) -> El {
    let lang = app.language();
    let names: Vec<_> = app
        .music
        .tandas
        .iter()
        .filter_map(|tanda| {
            Some((
                tanda.orchestra_rank.unwrap_or(i64::MAX),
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
                .map(|(rank, name)| ranked_orchestra_label(name, Some(*rank))),
        )
        .collect();
    let selected = match &app.music.tanda_filters.orchestra {
        OrchestraFilter::Instrumental => 0,
        OrchestraFilter::All => 1,
        OrchestraFilter::Named(name) => {
            names.iter().position(|(_, n)| n == name).map_or(1, |i| i + 2)
        }
    };
    ui::select(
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
                _ => OrchestraFilter::Named(names[index - 2].1.clone()),
            };
        },
    )
    .appearance(SelectAppearance::Field)
    .width(220.0)
    .build(&app.kit, layers)
}

fn sort_control(app: &App, layers: &mut Vec<El>) -> El {
    let lang = app.language();
    let label = lang.tr(
        "Sort by creation date or orchestra",
        "Tri par date de création ou orchestre",
        "Ordenar por fecha de creación u orquesta",
    );
    ui::select_tx(
        app,
        "tandas-sort",
        label,
        TandaSort::OPTIONS
            .iter()
            .map(|sort| sort.label(lang).to_owned())
            .collect(),
        Some(app.music.tanda_filters.sort as usize),
        TandaSort::default().label(lang),
        |app, index, tx| {
            let sort = TandaSort::OPTIONS[index];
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
        "Search by tanda, track, orchestra, singer, or tag…",
        "Rechercher par tanda, morceau, orchestre, chanteur ou tag…",
        "Buscar por tanda, tema, orquesta, cantante o etiqueta…",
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
                    .on_select(|app: &mut App| {
                        app.music.tanda_create_menu = false;
                        open_create(app, Vec::new(), None);
                    }),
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

fn search_controls(app: &App, layers: &mut Vec<El>) -> El {
    let kit = &app.kit;
    let lang = app.language();
    let filters = &app.music.tanda_filters;
    let tandas = &app.music.tandas;
    let toolbar = row()
        .w_full()
        .center_y()
        .gap(8.0)
        .children((!tandas.is_empty()).then(|| {
            ui::search_bar(
                app,
                "tandas-search",
                &filters.query,
                lang.tr("Tanda search", "Recherche de tandas", "Búsqueda de tandas"),
                tanda_search_placeholder(lang),
                |s| &mut s.music.tanda_filters.query,
            )
            .w(0.0)
            .grow(1.0)
            .min_w(0.0)
        }))
        .children((!tandas.is_empty()).then(|| {
            ui::instrumentals_checkbox(kit, lang, filters.instrumentals, |s| {
                let filters = &mut s.music.tanda_filters;
                filters.instrumentals = !filters.instrumentals;
            })
            .key("tandas-instrumentals-filter")
        }))
        .children((!tandas.is_empty()).then(|| {
            ui::advanced_search_button(app, filters.advanced, filters.is_constrained(), |s| {
                let filters = &mut s.music.tanda_filters;
                filters.advanced = !filters.advanced;
            })
            .key("tandas-advanced-search")
        }))
        .child(create_menu(app, layers));
    if tandas.is_empty() || !filters.advanced {
        return toolbar;
    }
    let types: BTreeSet<_> = tandas
        .iter()
        .map(|tanda| tanda.musical_type.clone())
        .collect();
    let tags: BTreeSet<_> = tandas
        .iter()
        .flat_map(|tanda| tanda.tags.iter().cloned())
        .collect();
    let type_label = lang.tr("Type", "Type", "Tipo");
    let (tag_label, all_tags) = ui::tag_labels(lang);
    let labeled = |label, control| ui::filter_field(kit, label, control);
    col()
        .w_full()
        .gap(8.0)
        .child(toolbar)
        .child(
            row()
                .w_full()
                .items_end()
                .flex_wrap()
                .gap(12.0)
                .child(labeled(
                    lang.tr("Orchestra", "Orchestre", "Orquesta"),
                    orchestra_select(app, layers),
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
                        types,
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
    let kit = &app.kit;
    let lang = app.language();
    let mut content = col()
        .grow(1.0)
        .min_h(0.0)
        .px(24.0)
        .py(16.0)
        .gap(12.0);
    let Ok((catalog, _)) = &app.catalog else {
        return content;
    };
    content = content.child(search_controls(app, layers));
    if app.music.tandas.is_empty() {
        return content.child(ui::copy(
            lang.tr(
                "No tandas yet.",
                "Aucune tanda pour le moment.",
                "Aún no hay tandas.",
            ),
            kit,
        ));
    }
    content = content.child(
        row()
            .w_full()
            .center_y()
            .gap(8.0)
            .child(
                text(lang.tr("All tandas", "Toutes les tandas", "Todas las tandas"))
                    .font(TextStyle::new(24.0, 670.0))
                    .color(app.main_title_color())
                    .grow(1.0)
                    .min_w(0.0)
                    .shrink()
                    .truncate()
                    .key("tandas-list-title"),
            )
            .child(sort_control(app, layers)),
    );
    let tracks = track_index(catalog);
    let track_by_id = |id| indexed_track(catalog, &tracks, id);
    let filters = &app.music.tanda_filters;
    let words = catalog::search_words(&filters.query.text);
    let mut matches: Vec<_> = app
        .music
        .tandas
        .iter()
        .enumerate()
        .filter(|(_, tanda)| filters.matches(tanda, &words, &track_by_id))
        .map(|(index, _)| index)
        .collect();
    filters.sort.sort(&mut matches, &app.music.tandas);
    if matches.is_empty() {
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
    let columns = ((available + gap) / (340.0 + gap)).floor().max(1.0) as usize;
    let width = ((available + gap) / columns as f32 - gap).floor();
    let matches = Rc::new(matches);
    let keys = matches.clone();
    let items = col()
        .w_full()
        .min_h(0.0)
        .grow(1.0)
        .child(
            col()
                .w_full()
                .gap(gap)
                .growth(GrowthSpec::default())
                .virtual_rows(
                    matches.len().div_ceil(columns),
                    CARD_ROW_ESTIMATE,
                    move |app: &App, row| {
                        let first = &app.music.tandas[keys[row * columns]];
                        Cow::Owned(format!("tanda-row-{columns}-{}", first.id))
                    },
                    move |app: &App, index| {
                        let (catalog, _) = app.catalog.as_ref().unwrap();
                        let track_by_id = |id| indexed_track(catalog, &tracks, id);
                        let start = index * columns;
                        let end = (start + columns).min(matches.len());
                        row().w_full().gap(gap).items_start().children(
                            matches[start..end].iter().map(|&index| {
                                card(app, &app.music.tandas[index], &track_by_id, width)
                            }),
                        )
                    },
                )
                .virtual_overscan(0.75, 0.5),
        );
    let items = app.tab_scroll(TANDAS_SCROLL, app.music.tanda_viewport.bind(items));
    content = content.child(kit.scroll_bar(items).grow(1.0).min_h(0.0));
    content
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
    let color = track_color::most_common(tracks.iter().filter_map(|&(_, _, color)| color));
    let kit = &color.map_or_else(|| app.panel_kit(Role::Cards), |color| app.surface_kit(color));
    let border = if color.is_some() {
        kit.c.text_accent
    } else {
        kit.c.bg_accent
    };
    let id = tanda.id;
    let title = tanda.title.as_deref().unwrap_or_else(|| untitled(lang));
    let orchestra = tanda.orchestra.as_deref();
    let heading_label = orchestra.unwrap_or(title);
    let title_text = text(heading_label)
        .font(TextStyle::new(20.0, 670.0))
        .color(kit.c.text_base)
        .wrap()
        .min_w(0.0);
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
            .on_press(move |app: &mut App| {
                let expanded = &mut app.music.expanded_tanda_details;
                if !expanded.remove(&id) {
                    expanded.insert(id);
                }
            })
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
    let actions = row()
        .center_y()
        .gap(8.0)
        .child(
            IconButton::new(preview_glyph)
                .label(preview_tanda_label)
                .help(preview_tanda_label)
                .disabled(tanda.tracks.is_empty())
                .on_press(move |app| preview_tanda(app, id))
                .build(kit)
                .key("tanda-preview"),
        )
        .child(
            IconButton::new(&EDIT_ICON)
                .label(edit_label(lang))
                .help(edit_label(lang))
                .on_press(move |app| open_edit(app, id))
                .build(kit)
                .key("edit"),
        )
        .child(
            IconButton::new(&ui::BROADCAST_TAB_ICON)
                .variant(IconButtonVariant::Submit)
                .label(broadcast_tanda_label)
                .help(broadcast_tanda_label)
                .on_press(move |app| add_to_broadcast(app, id))
                .build(kit)
                .key("broadcast"),
        );
    col()
        .key(format!("tanda-{id}"))
        .w(width)
        .padding(12.0)
        .gap(6.0)
        .radius(8.0)
        .border(1.0, border)
        .fill(color.unwrap_or(kit.c.layer_01))
        .child(
            row()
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
                        .children(
                            orchestra
                                .filter(|name| *name != title)
                                .and(tanda.title.as_deref())
                                .map(|title| {
                                    text(title)
                                        .font(kit.ty.body)
                                        .color(kit.c.text_base)
                                        .max_lines(1)
                                        .help(title)
                                }),
                        ),
                )
                .child(
                    col().items_end().gap(2.0).child(actions).child(
                        music_ui::rating_stars(app, kit, tanda.rating, move |app, rating| {
                            rate_tanda(app, id, rating);
                        }),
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
        .children(expanded.then(|| card_details(lang, kit, tanda)))
        .child(card_tracks(app, kit, id, &tracks))
}

fn card_tracks(
    app: &App,
    card_kit: &rune_kit::Kit,
    id: i64,
    tracks: &[(i64, Option<&Track>, Option<Color>)],
) -> El {
    let lang = app.language();
    let count = tracks.len();
    let rects: Rc<[_]> = (0..count).map(|_| Live::new([0.0; 4])).collect();
    let drag = app
        .music
        .tanda_drag
        .as_ref()
        .filter(|(tanda_id, _)| *tanda_id == id)
        .map(|(_, drag)| drag);
    let help = lang.tr(
        "Drag or use ↑ and ↓ to change the order",
        "Faire glisser ou utiliser ↑ et ↓ pour changer l’ordre",
        "Arrastra o usa ↑ y ↓ para cambiar el orden",
    );
    col()
        .w_full()
        .gap(2.0)
        .py(4.0)
        .children(tracks.iter().enumerate().map(|(index, &(track_id, track, color))| {
            let row_kit = color.map(|color| app.surface_kit(color));
            let kit = row_kit.as_ref().unwrap_or(card_kit);
            let is_source = drag.is_some_and(|drag| drag.from == index);
            let target = drag
                .and_then(|drag| drag.target)
                .filter(|&(anchor, _)| anchor == index);
            let grip = (count > 1).then(|| {
                let rects = rects.clone();
                row()
                    .key(card_grip_key(id, index))
                    .size(GRIP_WIDTH, 32.0)
                    .min_w(GRIP_WIDTH)
                    .center()
                    .cursor(if is_source {
                        Cursor::Grabbing
                    } else {
                        Cursor::Grab
                    })
                    .focusable(true)
                    .focus_ring(2.0, 0.0, kit.c.border_focus)
                    .label(format!("{help} : {}", track_title(track, lang)))
                    .help(help)
                    .child(
                        icon(&ui::GRIP_ICON, 13.0)
                            .color(kit.c.text_accent)
                            .a11y_hidden(),
                    )
                    .on_key(move |app: &mut App, event, tx| {
                        let destination = match event.key {
                            Key::Up => index.checked_sub(1),
                            Key::Down => Some(index + 1).filter(|&next| next < count),
                            _ => return false,
                        };
                        if let Some(to) = destination.filter(|_| app.music.tanda_drag.is_none()) {
                            if reorder_tanda(app, id, index, to) {
                                tx.focus(card_grip_key(id, to), true);
                            }
                        }
                        true
                    })
                    .on_drag(move |app, drag, tx| {
                        drag_card_track(app, id, index, &rects, drag, tx);
                    })
            });
            row()
                .key(format!("tanda-track-{index}"))
                .drawn_rect_into(&rects[index])
                .w_full()
                .center_y()
                .gap(4.0)
                .min_h(34.0)
                .radius(4.0)
                .fill(color.unwrap_or(Color::TRANSPARENT))
                .opacity(if is_source { 0.55 } else { 1.0 })
                .children(grip)
                .child(
                    text(format!("{}", index + 1))
                        .font(kit.ty.body)
                        .color(kit.c.text_muted)
                        .min_w(18.0),
                )
                .child(track_text(app, kit, track, true))
                .children(crate::track_audio_ui::track_button(
                    app,
                    track_id,
                    "track-audio-settings-button",
                    ControlSize::Small,
                ))
                .child(track_audio_button(
                    app,
                    kit,
                    track_id,
                    track,
                    PlaybackMode::Preview,
                    ControlSize::Small,
                ))
                .child(track_audio_button(
                    app,
                    kit,
                    track_id,
                    track,
                    PlaybackMode::Broadcast,
                    ControlSize::Small,
                ))
                .children(target.map(|(_, after)| {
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
                }))
        }))
}

fn card_grip_key(id: i64, index: usize) -> String {
    format!("tanda-grip-{id}-{index}")
}

fn drag_card_track(
    app: &mut App,
    id: i64,
    from: usize,
    rects: &[Live<[f32; 4]>],
    drag: &Drag,
    tx: &mut Tx,
) {
    if drag.phase == Phase::Down {
        app.music.tanda_drag = Some((id, TrackDrag { from, target: None }));
        return;
    }
    let Some((_, state)) = app
        .music
        .tanda_drag
        .as_mut()
        .filter(|(tanda, state)| *tanda == id && state.from == from)
    else {
        return;
    };
    let [x, y] = drag.window_point();
    let [left, top, width, height] = app.music.tanda_viewport.rect.get();
    let [row_left, _, row_width, _] = rects[from].get();
    let over_card = (row_left..row_left + row_width).contains(&x);
    let moved = drag.dx.hypot(drag.dy) > 4.0;
    let target = if moved
        && over_card
        && (left..left + width).contains(&x)
        && (top..top + height).contains(&y)
    {
        rects.iter().enumerate().find_map(|(index, rect)| {
            let [_, top, _, height] = rect.get();
            let after = y >= top + height / 2.0;
            (index != from
                && (top..top + height).contains(&y)
                && state.destination(index, after) != from)
                .then_some((index, after))
        })
    } else {
        None
    };
    if drag.phase == Phase::Move {
        state.target = target;
        if moved && over_card {
            app.music
                .tanda_viewport
                .scroll_near_edge(TANDAS_SCROLL, [x, y], tx);
        }
    } else {
        let destination = target.map(|(anchor, after)| state.destination(anchor, after));
        app.music.tanda_drag = None;
        if let Some(to) = destination.filter(|_| !drag.cancelled()) {
            reorder_tanda(app, id, from, to);
        }
    }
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

fn preview_tanda(app: &mut App, id: i64) {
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

fn add_to_broadcast(app: &mut App, id: i64) {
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
                .and_then(Track::playback_path)
                .filter(|path| path.is_absolute() && path.is_file())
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
        app.audio.broadcast.add_tracks(settings, &files, true)
    })();
    if let Err(error) = result {
        app.error = Some((
            lang.tr(
                "Could not add the tanda to Broadcast",
                "Impossible d’ajouter la tanda à la diffusion",
                "No se pudo añadir la tanda a la difusión",
            ),
            error,
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Env, Key, KeyEvent, Mods, Runtime};

    #[test]
    fn creates_and_appends_tandas_from_the_tango_track_menu() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("tandas.sqlite");
        std::fs::write(&path, catalog::SHIPPED_DATABASE).unwrap();
        let (_, mut settings) = catalog::open(&path).unwrap();
        settings.set_language(Language::French).unwrap();
        let db = &settings.db;
        db.execute_batch(
            "BEGIN;
             UPDATE tracks SET is_user_track = 1, is_local = 1, is_cortina = (id = 2)
             WHERE id IN (1, 2, 176);
             UPDATE tracks SET title = 'Morceau à classer' WHERE id = 1;
             UPDATE tracks SET title = 'Bal de minuit' WHERE id = 176;
             INSERT INTO tandas (id, title, musical_type_id) VALUES (10, 'Soirée', 1);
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
        click(&mut runtime, actions);
        assert!(runtime.find("music-menu-create-tanda").is_none());
        assert!(runtime.find("music-menu-add-tanda").is_none());
        type_key(&mut runtime, Key::Escape);
        click(&mut runtime, "t-music");
        click(&mut runtime, "music-search");
        type_key(&mut runtime, Key::Text("Morceau à classer".into()));

        click(&mut runtime, actions);
        click(&mut runtime, "music-menu-add-tanda");
        assert!(runtime.find("tanda-add-choice-10").is_some());
        click(&mut runtime, "tanda-add-search");
        type_key(&mut runtime, Key::Text("aucun résultat".into()));
        assert!(runtime.find("tanda-add-empty").is_some());
        type_key(&mut runtime, Key::Escape);

        click(&mut runtime, actions);
        click(&mut runtime, "music-menu-create-tanda");
        let form = runtime.state.music.tanda_form.as_ref().unwrap();
        assert_eq!(form.tracks, [1]);
        assert_eq!(form.name.text, "Tango · Rodolfo BIAGI · 1960");
        assert_eq!(form.orchestras[form.orchestra.unwrap()].1, "Rodolfo BIAGI");
        assert_eq!(form.types[form.musical_type.unwrap()].1, "Tango");
        click(&mut runtime, "tanda-name");
        type_key(&mut runtime, Key::End);
        type_key(&mut runtime, Key::Text(" (bis)".into()));
        click(&mut runtime, "tanda-create");
        let created = read(db, None).unwrap().remove(0);
        assert_eq!(created.title.as_deref(), Some("Tango · Rodolfo BIAGI · 1960 (bis)"));
        assert_eq!(created.tracks, [1]);

        click(&mut runtime, actions);
        click(&mut runtime, "music-menu-add-tanda");
        click(&mut runtime, &format!("tanda-add-choice-{}", created.id));
        assert!(runtime.state.music.add_to_tanda.as_ref().unwrap().selected.is_none());
        click(&mut runtime, "tanda-add-search");
        type_key(&mut runtime, Key::Text("bal de minuit".into()));
        assert!(runtime.find(&format!("tanda-add-choice-{}", created.id)).is_none());
        click(&mut runtime, "tanda-add-choice-10");
        assert_eq!(read(db, Some(10)).unwrap()[0].tracks, [3, 176]);
        click(&mut runtime, "tanda-add-submit");
        assert_eq!(read(db, Some(10)).unwrap()[0].tracks, [3, 176, 1]);
        assert!(runtime.state.music.add_to_tanda.is_none());

        click(&mut runtime, actions);
        click(&mut runtime, "music-menu-add-tanda");
        let elements = runtime.elements();
        let choice = elements.iter().find(|el| el.path.ends_with("/tanda-add-choice-10")).unwrap();
        assert!(choice.label.as_deref().unwrap().contains("Déjà ajouté"));
        click(&mut runtime, "tanda-add-choice-10");
        assert!(runtime.state.music.add_to_tanda.as_ref().unwrap().selected.is_none());
    }

    #[test]
    fn creates_a_tanda_from_the_empty_tab_with_live_suggestions() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("tandas.sqlite");
        std::fs::write(&path, catalog::SHIPPED_DATABASE).unwrap();
        let (_, settings) = catalog::open(&path).unwrap();
        let db = &settings.db;
        db.execute_batch(
            "UPDATE tracks SET is_user_track = 1, is_local = 1 WHERE id IN (1, 176);
             DELETE FROM track_singers WHERE track_id = 1;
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
        for key in [tag_key, type_key, orchestra_key] {
            click(&mut runtime, key);
            click(&mut runtime, "option0");
        }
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
        std::fs::write(&path, catalog::SHIPPED_DATABASE).unwrap();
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
    fn sorts_tandas_by_creation_date_and_keeps_orchestra_order_available() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("tandas.sqlite");
        std::fs::write(&path, catalog::SHIPPED_DATABASE).unwrap();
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
            let x = ids.map(|id| runtime.find(&format!("tanda-{id}/edit")).unwrap().0);
            assert!(x[0] < x[1] && x[1] < x[2], "expected order {ids:?}: {x:?}");
        };

        click(&mut runtime, "t-tandas");
        assert_order(&runtime, [40, 41, 42]);
        click(&mut runtime, "tandas-sort-trigger");
        click(&mut runtime, "option1");
        assert_order(&runtime, [41, 40, 42]);
        click(&mut runtime, "tandas-sort-trigger");
        click(&mut runtime, "option2");
        assert_order(&runtime, [42, 41, 40]);
    }

    #[test]
    fn filters_instrumental_tandas_from_the_orchestra_menu() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("tandas.sqlite");
        std::fs::write(&path, catalog::SHIPPED_DATABASE).unwrap();
        let (_, settings) = catalog::open(&path).unwrap();
        settings
            .db
            .execute_batch(
                "BEGIN;
                 DELETE FROM track_singers WHERE track_id IN (1, 2);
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
        click(&mut runtime, "option0");
        assert!(runtime.find("tanda-40/edit").is_some());
        assert!(runtime.find("tanda-41/edit").is_none());
        assert!(runtime.find("tanda-42/edit").is_some());

        click(&mut runtime, "tandas-advanced-search");
        assert!(runtime.find(trigger).is_none());
        assert!(runtime.find("tanda-41/edit").is_none());
        click(&mut runtime, "tandas-advanced-search");
        click(&mut runtime, trigger);
        click(&mut runtime, "option2");
        assert!(runtime.find("tanda-42/edit").is_some());
        assert!(runtime.find("tanda-41/edit").is_none());

        click(&mut runtime, trigger);
        click(&mut runtime, "option3");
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
        let [search_x, _, search_width, _] = bounds("tandas-search");
        let [checkbox_x, checkbox_y, checkbox_width, checkbox_height] =
            bounds("tandas-instrumentals-filter");
        assert!(checkbox_x >= search_x + search_width && checkbox_x + checkbox_width <= advanced_x);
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
            assert!(x >= 24.0 && x + width <= 616.0, "{key} exceeds the toolbar");
            assert!(y >= toolbar_y + toolbar_height && y + height <= sort_y, "{key} overlaps another row");
        }
    }

    #[test]
    fn tanda_and_broadcast_cards_use_the_most_common_track_color() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("colors.sqlite");
        std::fs::write(&path, include_bytes!("../tangodb.sqlite")).unwrap();
        let (_, mut settings) = catalog::open(&path).unwrap();
        settings.set_show_track_colors(true).unwrap();
        let file = directory.path().join("track.wav");
        std::fs::write(&file, []).unwrap();
        settings
            .db
            .execute(
                "UPDATE tracks SET is_user_track = 1, is_local = 1, is_cortina = 0, file_path = ?1,
                    musical_type_id = 1, display_color = CASE WHEN id = 1 THEN 'turquoise' END
                 WHERE id IN (1, 2, 3)",
                [file.to_str().unwrap()],
            )
            .unwrap();
        settings
            .db
            .execute_batch(
                "BEGIN;
                 INSERT INTO tandas (id, title, musical_type_id) VALUES (41, 'Example tanda', 1);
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
        assert!(fills(&runtime, &tanda, default));
        assert!(fills(&runtime, &tanda_first_track, assigned));
        assert!(fills(&runtime, &tanda_second_track, default));

        click(&mut runtime, "tanda-41/broadcast");
        click(&mut runtime, "t-broadcast");
        click(&mut runtime, "broadcast-graph-view");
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
    fn edits_a_tanda_and_queues_its_tracks_as_one_ordered_batch() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("tandas.sqlite");
        std::fs::write(&path, include_bytes!("../tangodb.sqlite")).unwrap();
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
                "UPDATE tracks SET is_user_track = 1, is_local = 1, title = ?2, file_path = ?3 WHERE id = ?1",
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
            let (x, y) = runtime.find(key).unwrap_or_else(|| panic!("missing {key}"));
            runtime.pointer_move(x, y);
            runtime.pointer_down(x, y);
            runtime.pointer_up(x, y);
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
        assert!(runtime.find("tanda-grip-40-0").is_none());
        let (x, from) = runtime.find("tanda-grip-41-0").unwrap();
        let (_, second) = runtime.find("tanda-grip-41-1").unwrap();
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

        click(&mut runtime, "tanda-grip-41-1");
        runtime.key(KeyEvent {
            key: Key::Up,
            mods: Mods::default(),
        });
        runtime.frame(0.3);
        assert_eq!(read(db, Some(41)).unwrap()[0].tracks, [1, 2]);
        click(&mut runtime, "tanda-41/edit");
        assert!(runtime.find("tanda-name").is_none());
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
        click(&mut runtime, "tanda-result-3/add");
        assert_eq!(
            runtime.state.music.tanda_form.as_ref().unwrap().tracks,
            [1, 2, 3]
        );

        let form = runtime.state.music.tanda_form.as_ref().unwrap();
        let [left, top, _, height] = form.editor.as_ref().unwrap().viewport.rect.get();
        let x = left + GRIP_WIDTH / 2.0;
        let from = top + TRACK_HEIGHT / 2.0;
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
        click(&mut runtime, "tanda-draft-0/remove");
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
        click(&mut runtime, "tanda-41/broadcast");
        click(&mut runtime, "tanda-41/broadcast");
        assert_eq!(queued(&runtime), [1, 3, 1, 3]);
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
        click(&mut runtime, "tanda-track-color-palette/default");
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
        click(&mut runtime, "tanda-41/tanda-track-0/broadcast");
        assert_eq!(queued(&runtime), [1, 3, 1, 3, 1]);

        click(&mut runtime, "tanda-41/edit");
        click(&mut runtime, "tanda-delete-request");
        click(&mut runtime, "tanda-keep");
        assert_eq!(read(db, Some(41)).unwrap()[0].tracks, [1, 3]);
        click(&mut runtime, "tanda-draft-0/remove");
        click(&mut runtime, "tanda-draft-0/remove");
        click(&mut runtime, "tanda-save");
        click(&mut runtime, "tanda-keep");
        assert_eq!(read(db, Some(41)).unwrap()[0].tracks, [1, 3]);
        click(&mut runtime, "tanda-save");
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
