use crate::appearance::Role;
use crate::{
    audio::{self, TempoStyle, TrackTags},
    catalog::{self, Catalog, Tab},
    diagnostics,
    i18n::Language,
    library::{self, FileBpm, FileCredits, TrackClassification, TrackWriter},
    music_ui, playlists,
    restoration::models,
    ui::{self, App},
};
use rune::{col, row, text, El, FileDialogOptions, ScrollSpec, TextEdit, Tx};
use rune_kit::{ButtonVariant, Checkbox, Dialog, Divider, SelectAppearance, TextInput};
use rusqlite::{Connection, TransactionBehavior};
use std::{
    collections::{HashMap, HashSet},
    error::Error,
    fs, io,
    path::{Path, PathBuf},
    sync::mpsc,
    thread,
};
use walkdir::WalkDir;

mod cue;

pub(crate) enum State {
    ChooseSource(bool),
    PickingSource(bool),
    SettingsRequired(Request),
    WaitingForSettings(Request),
    Discovering(mpsc::Receiver<Result<Files, String>>),
    Outside(Files, Option<String>),
    PickingFolder(CopyFolderSource),
    OfferModels(Files, Option<PathBuf>),
    Analyzing {
        installing: Option<crate::audio_ui::local_models::Progress>,
        receiver: mpsc::Receiver<Result<Review, String>>,
    },
    Review(Review),
    Saving(mpsc::Receiver<(Review, Result<Saved, String>)>),
    Complete {
        versions:usize,
        matches:usize,
        added: usize,
        skipped: usize,
        tab: Tab,
        playlist: Option<i64>,
        tanda: bool,
        updated_tanda: Option<i64>,
        originals_kept: usize,
    },
    Notice(String),
}

pub(crate) enum CopyFolderSource {
    Outside(Files),
    Review(Review),
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) enum DropTarget {
    Tanda(i64, String),
    Playlist(i64, bool),
}

#[derive(PartialEq, Eq)]
pub(crate) struct FileDrop {
    target: DropTarget,
    // Tanda track ID or playlist entry rowid, followed by the side of the row.
    insertion: Option<(i64, bool)>,
}

pub(crate) struct Request {
    target: Option<FileDrop>,
    paths: Vec<PathBuf>,
    from_cortinas: bool,
}

pub(crate) struct Files {
    staged: Vec<tempfile::TempDir>,
    target: Option<FileDrop>,
    directory: PathBuf,
    paths: Vec<(PathBuf, TrackTags)>,
    unreadable: usize,
    from_cortinas: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Field {
    Type,
    Orchestra,
    Singer,
}

impl Field {
    fn label(self, lang: Language) -> &'static str {
        match self {
            Self::Type => lang.tr("Type", "Type", "Tipo"),
            Self::Orchestra => lang.tr("Orchestra", "Orchestre", "Orquesta"),
            Self::Singer => lang.tr("Singer", "Chanteur", "Cantante"),
        }
    }

    fn table(self) -> &'static str {
        match self {
            Self::Type => "musical_types",
            Self::Orchestra => "orchestras",
            Self::Singer => "singers",
        }
    }

    fn key(self) -> &'static str {
        match self {
            Self::Type => "track-import-type",
            Self::Orchestra => "track-import-orchestra",
            Self::Singer => "track-import-singer",
        }
    }

    fn create_label(self, lang: Language) -> &'static str {
        match self {
            Self::Orchestra => lang.tr("New orchestra", "Nouvel orchestre", "Nueva orquesta"),
            Self::Singer => lang.tr("New singer", "Nouveau chanteur", "Nuevo cantante"),
            Self::Type => unreachable!(),
        }
    }
}

struct Choice {
    id: Option<i64>,
    name: String,
}

struct TrackRow {
    path: PathBuf,
    timeline: crate::audio_ui::waveform::CandidateTimeline,
    title: TextEdit,
    credits: [Option<usize>; 3],
    additional_singers: Vec<usize>,
    date: TextEdit,
    genre: Option<TextEdit>,
    source_genre: Option<String>,
    female_voice: Option<bool>,
    rating: Option<u8>,
    rename: bool,
    extra_tags: HashSet<i64>,
    in_tanda: bool,
    tagged_bpm: Option<f64>,
    file_bpm: FileBpm,
    bpm: TextEdit,
    detected_type: Option<usize>,
    catalog_recordings: Vec<library::Recording>,
    catalog_dates: Vec<String>,
    credit_selects: [rune_kit::ComboboxState; 3],
    voice_select: rune_kit::ComboboxState,
    tag_select: rune_kit::ComboboxState,
    instrumental_override: Option<bool>,
    analyzed: bool,
    selected: bool,
    existing: Option<ExistingTrack>,
}

impl TrackRow {
    fn suggested_bpm(&self, style: TempoStyle) -> String {
        self.file_bpm
            .value(style)
            .map(|value| value.to_string())
            .unwrap_or_default()
    }

    fn voice(&self) -> Option<bool> {
        self.instrumental_override.or_else(|| self.singers().next().map(|_| false))
    }

    fn is_instrumental(&self) -> bool {
        self.voice() == Some(true)
    }

    fn set_voice(&mut self, instrumental: bool) {
        self.instrumental_override = Some(instrumental);
        if instrumental {
            self.credits[Field::Singer as usize] = None;
            self.additional_singers.clear();
        }
    }

    fn can_import(&self, destination: Destination) -> bool {
        self.existing
            .is_none_or(|track| destination.accepts_existing(track))
    }

    fn singers(&self) -> impl Iterator<Item = usize> + '_ {
        self.credits[Field::Singer as usize]
            .into_iter()
            .chain(self.additional_singers.iter().copied())
    }

    fn set_credit(&mut self, field: Field, value: Option<usize>) {
        let had_singer = self.singers().next().is_some();
        self.credits[field as usize] = value;
        match field {
            Field::Singer => {
                self.additional_singers.clear();
                if value.is_some() || had_singer {
                    self.instrumental_override = Some(false);
                }
            }
            Field::Type | Field::Orchestra => {}
        }
    }
}

struct NewName {
    field: Field,
    input: TextEdit,
    row: Option<usize>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Destination {
    TangoOnly,
    CortinasOnly,
    ExistingTango,
    ExistingCortinas,
    NewTango,
    NewCortinas,
}

impl Destination {
    const ALL: [Self; 6] = [
        Self::TangoOnly,
        Self::CortinasOnly,
        Self::ExistingTango,
        Self::ExistingCortinas,
        Self::NewTango,
        Self::NewCortinas,
    ];

    fn is_cortina(self) -> bool {
        matches!(
            self,
            Self::CortinasOnly | Self::ExistingCortinas | Self::NewCortinas
        )
    }

    fn uses_existing_playlist(self) -> bool {
        matches!(self, Self::ExistingTango | Self::ExistingCortinas)
    }

    fn creates_playlist(self) -> bool {
        matches!(self, Self::NewTango | Self::NewCortinas)
    }

    fn accepts_existing(self, track: ExistingTrack) -> bool {
        self.is_cortina()
            || (track.user_id.is_some() && !track.is_cortina && self != Self::TangoOnly)
    }

    fn label(self, lang: Language) -> &'static str {
        match self {
            Self::TangoOnly => lang.tr(
                "Tango · No playlist",
                "Tango · Sans playlist",
                "Tango · Sin lista",
            ),
            Self::CortinasOnly => lang.tr(
                "Cortinas · No playlist",
                "Cortinas · Sans playlist",
                "Cortinas · Sin lista",
            ),
            Self::ExistingTango => lang.tr(
                "Tango · Add to an existing playlist",
                "Tango · Ajouter à une playlist existante",
                "Tango · Añadir a una lista existente",
            ),
            Self::ExistingCortinas => lang.tr(
                "Cortinas · Add to an existing playlist",
                "Cortinas · Ajouter à une playlist existante",
                "Cortinas · Añadir a una lista existente",
            ),
            Self::NewTango => lang.tr(
                "Tango · Create a playlist",
                "Tango · Créer une playlist",
                "Tango · Crear una lista",
            ),
            Self::NewCortinas => lang.tr(
                "Cortinas · Create a playlist",
                "Cortinas · Créer une playlist",
                "Cortinas · Crear una lista",
            ),
        }
    }
}

#[derive(Clone, Copy)]
struct ExistingTrack {
    user_id: Option<i64>,
    is_cortina: bool,
    instrumental: bool,
}

pub(crate) struct Saved {
    versions: usize,
    matches: usize,
    added_video: bool,
    catalog: Catalog,
    added: usize,
    skipped: usize,
    playlist: Option<i64>,
    tanda: bool,
    originals_kept: usize,
}

pub(crate) struct Review {
    staged: Vec<tempfile::TempDir>,
    rows: Vec<Option<TrackRow>>,
    choices: [Vec<Choice>; 3],
    orchestra_drafts: std::ops::Range<usize>,
    tags: Vec<(i64, String)>,
    default_type: Option<usize>,
    destination: Destination,
    directory: PathBuf,
    copy_to: Option<PathBuf>,
    playlists: [Vec<(i64, String)>; 2],
    playlist_id: Option<i64>,
    playlist_name: TextEdit,
    organizing: bool,
    tanda_name: TextEdit,
    existing_tanda: Option<(i64, String)>,
    insertion: Option<(i64, bool)>,
    new_name: Option<NewName>,
    unreadable: usize,
    error: Option<String>,
}

pub(crate) fn accepts(path: &Path) -> bool {
    audio::is_audio(path) || cue::is_sheet(path) || path.is_dir()
}

pub(crate) fn choose_source(app: &mut App) {
    if app.track_import.is_none() && !app.audio.organization_open() {
        app.open_select = None;
        app.track_import = Some(State::ChooseSource(app.active_tab == Tab::Cortinas));
    }
}

fn pick_source_files(app: &mut App, tx: &mut Tx) {
    let Some(State::ChooseSource(from_cortinas)) = app.track_import else {
        return;
    };
    app.track_import = Some(State::PickingSource(from_cortinas));
    let lang = app.language();
    tx.open_files(
        FileDialogOptions {
            title: lang
                .tr(
                    "Choose audio files",
                    "Choisir des fichiers audio",
                    "Elegir archivos de audio",
                )
                .into(),
            ..Default::default()
        }
        .filter(
            lang.tr("Audio files", "Fichiers audio", "Archivos de audio"),
            &[audio::AUDIO_EXTENSIONS, &["cue"]].concat(),
        ),
        source_picked,
    );
}

fn pick_source_folder(app: &mut App, tx: &mut Tx) {
    let Some(State::ChooseSource(from_cortinas)) = app.track_import else {
        return;
    };
    app.track_import = Some(State::PickingSource(from_cortinas));
    tx.open_folder(
        FileDialogOptions {
            title: app
                .language()
                .tr(
                    "Choose a source folder",
                    "Choisir un dossier source",
                    "Elegir una carpeta de origen",
                )
                .into(),
            ..Default::default()
        },
        |app: &mut App, result, tx| {
            source_picked(app, result.map(|path| path.map(|path| vec![path])), tx);
        },
    );
}

fn source_picked(app: &mut App, result: rune::FileDialogFilesResult, _: &mut Tx) {
    let Some(State::PickingSource(from_cortinas)) = app.track_import else {
        return;
    };
    app.track_import = None;
    match result {
        Ok(Some(paths)) if !paths.is_empty() => start(
            app,
            Request {
                target: None,
                paths,
                from_cortinas,
            },
        ),
        Ok(_) => app.track_import = Some(State::ChooseSource(from_cortinas)),
        Err(error) => app.track_import = Some(State::Notice(error.to_string())),
    }
}

fn preview_drop(app: &mut App, next: Option<FileDrop>) {
    if app.music.file_drop != next {
        app.music.file_drop = next;
        app.music.revision += 1;
    }
}

pub(crate) fn drop_row(app: &App, row: El, target: DropTarget, anchor: i64) -> El {
    let after = app.music.file_drop.as_ref()
        .filter(|hover| hover.target == target)
        .and_then(|hover| hover.insertion)
        .filter(|&(id, _)| id == anchor)
        .map(|(_, after)| after);
    let hover_target = target.clone();
    row.on_drop_move(move |app: &mut App, point, _| {
        preview_drop(app, Some(FileDrop {
            target: hover_target.clone(),
            insertion: Some((anchor, point.y >= point.h / 2.0)),
        }));
    })
    .on_drop_hover(|app: &mut App, over, _| {
        if !over {
            preview_drop(app, None);
        }
    })
    .on_drop_files(move |app: &mut App, paths, tx| {
        let insertion = tx.drop_point().map(|p| (anchor, p.y >= p.h / 2.0));
        preview_drop(app, None);
        drop_at(app, paths, target.clone(), insertion);
    })
    .accepts_files(accepts)
    .children(after.map(|after| {
        rune::el().key("import-insertion")
            .pin(Some(0.0), (!after).then_some(0.0), Some(0.0), after.then_some(0.0))
            .h(2.0)
            .fill(app.kit.c.text_accent)
            .a11y_hidden()
    }))
}

pub(crate) fn drop_into(app: &mut App, paths: &[PathBuf], target: DropTarget) {
    drop_at(app, paths, target, None);
}

fn drop_at(app: &mut App, paths: &[PathBuf], target: DropTarget, insertion: Option<(i64, bool)>) {
    if crate::audio_ui::folders::required(app) || app.track_import.is_some() {
        return;
    }
    start(app, Request {
        paths: paths.to_vec(),
        from_cortinas: matches!(target, DropTarget::Playlist(_, true)),
        target: Some(FileDrop { target, insertion }),
    });
}

pub(crate) fn drop_files(app: &mut App, paths: &[PathBuf], _: &mut Tx) {
    if crate::audio_ui::folders::required(app) { return; }
    let from_cortinas = match app.track_import {
        Some(State::ChooseSource(from_cortinas)) => from_cortinas,
        None => app.active_tab == Tab::Cortinas,
        _ => return,
    };
    app.track_import = None;
    start(
        app,
        Request {
            target: None,
            paths: paths.to_vec(),
            from_cortinas,
        },
    );
}

fn start(app: &mut App, request: Request) {
    let Ok((_, settings)) = &app.catalog else {
        return;
    };
    if app.track_import.is_some() || app.audio.organization_open() {
        return;
    }
    app.open_select = None;
    let Some(directory) = settings.cortina_directory.as_deref().filter(|_|request.from_cortinas)
        .or_else(||settings.music_directory()) else {
        app.track_import = Some(State::SettingsRequired(request));
        return;
    };
    let directory = directory.to_owned();
    let wake = app.audio.waker.clone();
    let (sender, receiver) = mpsc::channel();
    let worker = thread::Builder::new()
        .name("track-import-discovery".into())
        .spawn(move || {
            let result = discover(&directory, &request.paths, request.from_cortinas)
                .map(|files| Files { target: request.target, ..files })
                .map_err(|error| format!("{}: {error}", directory.display()));
            let _ = sender.send(result);
            if let Some(wake) = wake {
                wake();
            }
        });
    app.track_import = Some(match worker {
        Ok(_) => State::Discovering(receiver),
        Err(error) => State::Notice(error.to_string()),
    });
}

fn configure(app: &mut App) {
    if let Some(State::SettingsRequired(paths)) = app.track_import.take() {
        app.open_settings_section(Some(crate::reference_ui::SettingsSection::Management));
        app.track_import = Some(State::WaitingForSettings(paths));
    }
}

pub(crate) fn settings_closed(app: &mut App) {
    let Some(State::WaitingForSettings(request)) = app.track_import.as_mut() else {
        return;
    };
    let request = Request {
        target: request.target.take(),
        paths: std::mem::take(&mut request.paths),
        from_cortinas: request.from_cortinas,
    };
    app.track_import = None;
    if app
        .catalog
        .as_ref()
        .is_ok_and(|(_, settings)| settings.music_directory().is_some())
    {
        start(app, request);
    }
}

fn discover(directory: &Path, dropped: &[PathBuf], from_cortinas: bool) -> std::io::Result<Files> {
    let directory = directory.canonicalize()?;
    if !directory.is_dir() {
        return Err(std::io::ErrorKind::NotADirectory.into());
    }
    let mut files = Files {
        staged: Vec::new(),
        target: None,
        directory,
        paths: Vec::new(),
        unreadable: 0,
        from_cortinas,
    };
    let mut seen = HashSet::new();
    let mut inputs = Vec::new();
    for path in dropped {
        for entry in WalkDir::new(path).sort_by_file_name() {
            let Ok(entry) = entry else {
                files.unreadable += 1;
                continue;
            };
            if !(audio::is_audio(entry.path()) || cue::is_sheet(entry.path()))
                || !(entry.file_type().is_file() || entry.path().is_file())
            {
                continue;
            }
            match entry.path().canonicalize() {
                Ok(path) if path.to_str().is_some() => {
                    if seen.insert(path.clone()) {
                        inputs.push(path);
                    }
                }
                _ => files.unreadable += 1,
            }
        }
    }
    cue::expand(inputs, &mut files)?;
    Ok(files)
}

pub(crate) fn poll(app: &mut App, tx: &mut Tx) -> bool {
    let changed = poll_import(app);
    let Some(State::Review(review)) = &mut app.track_import else {
        return changed;
    };
    if review.organizing {
        return changed;
    }
    crate::audio_ui::waveform::poll_candidates(
        review.rows.iter_mut().flatten().map(|row| (row.path.as_path(), &mut row.timeline)),
        &app.audio.waker,
        tx,
    ) || changed
}

fn poll_import(app: &mut App) -> bool {
    if let Some(State::Analyzing {
        receiver,
        installing,
    }) = &mut app.track_import
    {
        match receiver.try_recv() {
            Ok(result) => {
                app.track_import = Some(match result {
                    Ok(review) => State::Review(review),
                    Err(error) => State::Notice(error),
                })
            }
            Err(mpsc::TryRecvError::Empty) => {
                let Some(progress) = installing else { return false };
                let changed = progress.poll();
                if progress.ready() {
                    *installing = None;
                }
                return changed;
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                app.track_import = Some(State::Notice(
                    app.language()
                        .tr(
                            "Track analysis interrupted.",
                            "Analyse des morceaux interrompue.",
                            "Se interrumpió el análisis de los temas.",
                        )
                        .into(),
                ));
            }
        }
        return true;
    }
    if let Some(State::Saving(receiver)) = &app.track_import {
        match receiver.try_recv() {
            Ok((review, result)) => finish_save(app, review, result),
            Err(mpsc::TryRecvError::Empty) => return false,
            Err(mpsc::TryRecvError::Disconnected) => {
                app.track_import = Some(State::Notice(
                    app.language()
                        .tr(
                            "Import interrupted.",
                            "Import interrompu.",
                            "Importación interrumpida.",
                        )
                        .into(),
                ));
            }
        }
        return true;
    }
    let Some(State::Discovering(receiver)) = &app.track_import else {
        return false;
    };
    let result = match receiver.try_recv() {
        Ok(result) => result,
        Err(mpsc::TryRecvError::Empty) => return false,
        Err(mpsc::TryRecvError::Disconnected) => Err(app
            .language()
            .tr(
                "File discovery was interrupted.",
                "La recherche des fichiers a été interrompue.",
                "Se interrumpió la búsqueda de archivos.",
            )
            .into()),
    };
    app.track_import = Some(match result {
        Ok(files) if files.from_cortinas && app.catalog.as_ref().is_ok_and(|(_,s)|s.cortina_directory.is_some()) =>
            prepare(app,files,None),
        Ok(files)
            if files
                .paths
                .iter()
                .any(|(path, _)| !path.starts_with(&files.directory) && !cue::staged(&files.staged, path)) =>
        {
            State::Outside(files, None)
        }
        Ok(files) => prepare(app, files, None),
        Err(error) => State::Notice(error),
    });
    true
}

fn accept_outside(app: &mut App, only_inside: bool) {
    if let Some(State::Outside(mut files, _)) = app.track_import.take() {
        if only_inside {
            files
                .paths
                .retain(|(path, _)| path.starts_with(&files.directory) || cue::staged(&files.staged, path));
        }
        app.track_import = Some(prepare(app, files, None));
    }
}

fn pick_copy_folder(app: &mut App, tx: &mut Tx) {
    let directory = match &app.track_import {
        Some(State::Outside(files, _)) => files.directory.clone(),
        Some(State::Review(review)) => {
            let Some(folder) = &review.copy_to else {
                return;
            };
            folder.clone()
        }
        _ => return,
    };
    let source = match app.track_import.take() {
        Some(State::Outside(files, _)) => CopyFolderSource::Outside(files),
        Some(State::Review(review)) => CopyFolderSource::Review(review),
        _ => unreachable!(),
    };
    app.open_select = None;
    app.track_import = Some(State::PickingFolder(source));
    tx.open_folder(
        FileDialogOptions {
            title: app
                .language()
                .tr(
                    "Choose a folder in the music library",
                    "Choisir un dossier dans la bibliothèque musicale",
                    "Elegir una carpeta de la biblioteca musical",
                )
                .into(),
            directory: Some(directory),
            ..Default::default()
        },
        |app: &mut App, result, _| {
            if !matches!(app.track_import, Some(State::PickingFolder(_))) {
                return;
            }
            let Some(State::PickingFolder(source)) = app.track_import.take() else {
                unreachable!();
            };
            let library = match &source {
                CopyFolderSource::Outside(files) => &files.directory,
                CopyFolderSource::Review(review) => &review.directory,
            };
            let selection = match result {
                Ok(Some(path)) => copy_folder(library, &path, app.language()).map(Some),
                Ok(None) => Ok(None),
                Err(error) => Err(error.to_string()),
            };
            app.track_import = Some(match source {
                CopyFolderSource::Outside(files) => match selection {
                    Ok(Some(folder)) => prepare(app, files, Some(folder)),
                    Ok(None) => State::Outside(files, None),
                    Err(error) => State::Outside(files, Some(error)),
                },
                CopyFolderSource::Review(mut review) => {
                    match selection {
                        Ok(Some(folder)) => {
                            review.copy_to = Some(folder);
                            review.error = None;
                        }
                        Ok(None) => {}
                        Err(error) => review.error = Some(error),
                    }
                    State::Review(review)
                }
            });
        },
    );
}

fn copy_folder(library: &Path, folder: &Path, lang: Language) -> Result<PathBuf, String> {
    let folder = folder
        .canonicalize()
        .map_err(|error| format!("{}: {error}", folder.display()))?;
    if folder.is_dir() && folder.starts_with(library) && folder.to_str().is_some() {
        return Ok(folder);
    }
    Err(lang
        .tr(
            "Choose the music library folder or one of its subfolders.",
            "Choisis le dossier de la bibliothèque musicale ou l’un de ses sous-dossiers.",
            "Elige la carpeta de la biblioteca musical o una de sus subcarpetas.",
        )
        .into())
}

fn prepare(app: &App, files: Files, copy_to: Option<PathBuf>) -> State {
    if files.paths.is_empty() {
        let lang = app.language();
        return State::Notice(format!(
            "{} {}",
            lang.tr(
                "No supported audio files found.",
                "Aucun fichier audio pris en charge n’a été trouvé.",
                "No se encontraron archivos de audio compatibles.",
            ),
            unreadable_label(lang, files.unreadable).unwrap_or_default()
        ));
    }
    State::OfferModels(files, copy_to)
}

fn analyze_review(
    app: &App,
    database: PathBuf,
    files: Files,
    copy_to: Option<PathBuf>,
    use_models: bool,
    install: bool,
) -> State {
    let (sender, receiver) = mpsc::channel();
    let wake = app.audio.waker.clone();
    let lang = app.language();
    let mut installing = install.then(crate::audio_ui::local_models::Progress::default);
    let progress = installing.as_mut().map(|p| p.start(wake.clone()));
    let worker = thread::Builder::new()
        .name("track-import-analysis".into())
        .spawn(move || {
            let result = (|| -> anyhow::Result<Review> {
                let db = catalog::connect(&database)?;
                let mut review = Review::load(&db, files, copy_to)?;
                if use_models && review.analysis_requests().next().is_some() {
                    let result = progress.map_or(Ok(()), |p| models::install(true, p));
                    let issue = result.as_ref().err()
                        .map(|e| crate::audio_ui::local_models::install_error(lang, e));
                    if let Err(error) = result.and_then(|()| review.analyze()) {
                        diagnostics::error("import.local_models", format!("{error:#}"));
                        review.error = Some(if let Some(issue) = issue {
                            let fallback = lang.tr(
                                "Basic analysis was used.",
                                "L’analyse de base a pris le relais.",
                                "Se usó el análisis básico.",
                            );
                            format!("{issue} {fallback}")
                        } else {
                            lang.tr(
                                "The local models could not run. Basic analysis was used.",
                                "Les modèles locaux n’ont pas pu être utilisés. L’analyse de base a pris le relais.",
                                "No se pudieron usar los modelos locales. Se usó el análisis básico.",
                            ).into()
                        });
                    }
                }
                review.finish_analysis();
                Ok(review)
            })();
            let _ = sender.send(result.map_err(|error| format!("{error:#}")));
            if let Some(wake) = wake {
                wake();
            }
        });
    match worker {
        Ok(_) => State::Analyzing {
            installing,
            receiver,
        },
        Err(error) => State::Notice(error.to_string()),
    }
}

fn model_choice(app: &mut App, enabled: bool) {
    let Ok((_, settings)) = &app.catalog else {
        return;
    };
    if let Some(State::OfferModels(files, copy_to)) = app.track_import.take() {
        app.track_import = Some(analyze_review(
            app,
            settings.database_path().to_owned(),
            files,
            copy_to,
            enabled,
            enabled && !models::music_installed(),
        ));
    }
}

fn existing_paths(db: &Connection) -> rusqlite::Result<HashMap<PathBuf, ExistingTrack>> {
    let mut statement = db.prepare(
        "SELECT path, CASE WHEN is_user_track THEN id END, is_cortina, instrumental FROM
         (SELECT file_path AS path, * FROM all_tracks WHERE file_path IS NOT NULL
          UNION ALL SELECT restored_file_path, * FROM all_tracks WHERE restored_file_path IS NOT NULL)
         ORDER BY is_user_track DESC, is_local DESC, id",
    )?;
    let mut paths = HashMap::new();
    for row in statement.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            ExistingTrack {
                user_id: row.get(1)?,
                is_cortina: row.get(2)?,
                instrumental: row.get(3)?,
            },
        ))
    })? {
        let (path, track) = row?;
        let path = PathBuf::from(path);
        paths
            .entry(path.canonicalize().unwrap_or(path))
            .or_insert(track);
    }
    let mut extra = db.prepare(
        "SELECT v.path, t.id, t.instrumental FROM (
            SELECT file_path AS path, track_id FROM audio_versions
            UNION ALL SELECT restored_file_path, track_id FROM audio_versions WHERE restored_file_path IS NOT NULL
         ) v JOIN tracks t ON t.id=v.track_id"
    )?;
    for pair in extra.query_map([], |r| {
        Ok((
            PathBuf::from(r.get::<_, String>(0)?),
            ExistingTrack {
                user_id: Some(r.get(1)?),
                is_cortina: false,
                instrumental: r.get(2)?,
            },
        ))
    })? {
        let (path, track) = pair?;
        paths.entry(path).or_insert(track);
    }
    Ok(paths)
}

impl Review {
    fn load(db: &Connection, files: Files, copy_to: Option<PathBuf>) -> rusqlite::Result<Self> {
        let credits = FileCredits::load(db)?;
        let existing = existing_paths(db)?;
        let playlist_name: String =
            db.query_row("SELECT 'import-' || date('now', 'localtime')", [], |row| {
                row.get(0)
            })?;
        let options = |field: Field, excluded: &str| {
            crate::reference_data::choices(db, field.table(), Some(excluded)).map(|values| {
                values
                    .into_iter()
                    .filter(|(_, name)| {
                        field != Field::Singer || !crate::catalog::instrumental_label(name)
                    })
                    .map(|(id, name)| Choice { id: Some(id), name })
                    .collect::<Vec<_>>()
            })
        };
        let choices = [
            options(Field::Type, "")?,
            options(Field::Orchestra, library::UNKNOWN_ORCHESTRA)?,
            options(Field::Singer, "")?,
        ];
        let default_type = choices[Field::Type as usize]
            .iter()
            .position(|choice| choice.name.eq_ignore_ascii_case(library::TANGO_TYPE));
        let choice_index = |field: Field, id: Option<i64>| {
            id.and_then(|id| {
                choices[field as usize]
                    .iter()
                    .position(|c| c.id == Some(id))
            })
        };
        let mut rows = Vec::with_capacity(files.paths.len());
        for (path, tags) in files.paths {
            let library::Identification {
                title,
                classification: suggestion,
                recordings: catalog_recordings,
            } = credits.identify(&path, Some(&files.directory), &[&tags], files.from_cortinas);
            let orchestra = choice_index(
                Field::Orchestra,
                suggestion.orchestra.filter(|_| !files.from_cortinas),
            );
            let mut singers = suggestion
                .singers
                .into_iter()
                .filter_map(|id| choice_index(Field::Singer, Some(id)));
            let mut catalog_dates: Vec<_> = catalog_recordings
                .iter()
                .filter_map(|recording| recording.date.clone())
                .collect();
            catalog_dates.sort();
            catalog_dates.dedup();
            let title = if files.from_cortinas {
                path.file_stem().and_then(|s| s.to_str()).unwrap_or(&title).to_owned()
            } else { title };
            let existing = existing.get(&path).copied();
            let row = TrackRow {
                timeline: Default::default(),
                title: TextEdit::new(title),
                credits: [None, orchestra, singers.next()],
                additional_singers: singers.collect(),
                date: TextEdit::new(suggestion.date.unwrap_or_default()),
                genre: None,
                source_genre: tags.genre.clone(),
                female_voice: None,
                rating: None,
                rename: false,
                extra_tags: HashSet::new(),
                in_tanda: matches!(files.target, Some(FileDrop { target: DropTarget::Tanda(..), .. })),
                tagged_bpm: tags.bpm,
                file_bpm: FileBpm::default(),
                bpm: TextEdit::new(tags.bpm.map(|value| value.to_string()).unwrap_or_default()),
                detected_type: choice_index(Field::Type, suggestion.track_type),
                catalog_recordings,
                catalog_dates,
                credit_selects: Default::default(),
                voice_select: Default::default(),
                tag_select: Default::default(),
                instrumental_override: existing.map(|t| t.instrumental)
                    .or(suggestion.instrumental_override),
                analyzed: false,
                selected: false,
                existing,
                path,
            };
            rows.push(Some(row));
        }
        let insertion = files.target.as_ref().and_then(|drop| drop.insertion);
        let (playlist_id, existing_tanda) = match files.target.map(|drop| drop.target) {
            Some(DropTarget::Playlist(id, _)) => (Some(id), None),
            Some(DropTarget::Tanda(id, name)) => (None, Some((id, name))),
            None => (None, None),
        };
        Ok(Self {
            rows,
            existing_tanda,
            insertion,
            choices,
            orchestra_drafts: crate::reference_data::orchestra_draft_range(db, Some(4))?,
            tags: library::named_ids(
                db,
                "SELECT id, name FROM tags ORDER BY name COLLATE NOCASE, is_builtin DESC, id",
                [],
            )?,
            default_type,
            destination: match (files.from_cortinas, playlist_id.is_some()) {
                (true, true) => Destination::ExistingCortinas,
                (false, true) => Destination::ExistingTango,
                (true, false) => Destination::CortinasOnly,
                (false, false) => Destination::TangoOnly,
            },
            staged: files.staged,
            directory: files.directory,
            copy_to,
            playlists: [
                playlists::import_choices(db, false)?,
                playlists::import_choices(db, true)?,
            ],
            playlist_id,
            playlist_name: TextEdit::new(playlist_name),
            organizing: false,
            tanda_name: TextEdit::default(),
            new_name: None,
            unreadable: files.unreadable,
            error: None,
        })
    }

    fn analysis_requests(&self) -> impl Iterator<Item = (usize, models::MusicTrack)> + '_ {
        self.rows.iter().enumerate().filter_map(|(index, row)| {
            let row = row.as_ref()?;
            row.existing.is_none().then(|| {
                (
                    index,
                    models::MusicTrack {
                        path: row.path.clone(),
                        detect_type: !self.destination.is_cortina()
                            && library::Recording::consensus(&row.catalog_recordings, None)
                                .track_type
                                .is_none(),
                        detect_voice: row.instrumental_override.is_none()
                            && row.singers().next().is_none(),
                        duration: None,
                    },
                )
            })
        })
    }

    fn analyze(&mut self) -> anyhow::Result<()> {
        let (indices, mut requests): (Vec<_>, Vec<_>) = self.analysis_requests().unzip();
        if requests.is_empty() {
            return Ok(());
        }
        for request in &mut requests {
            request.duration = audio::track_duration(&request.path).map(|d| d.as_secs_f64());
        }
        let results = models::analyze_music(&requests)?;
        for ((index, request), result) in indices.into_iter().zip(requests).zip(results) {
            self.apply_analysis(index, &request, result);
        }
        Ok(())
    }

    fn apply_analysis(
        &mut self,
        index: usize,
        request: &models::MusicTrack,
        result: models::MusicAnalysis,
    ) {
        let row = self.rows[index].as_mut().expect("analyzed import row");
        row.analyzed = true;
        if let Some(kind) = result.kind.filter(|_| request.detect_type) {
            row.detected_type = self.choices[Field::Type as usize]
                .iter()
                .position(|choice| choice.name.eq_ignore_ascii_case(&kind))
                .or(row.detected_type);
        }
        if request.detect_voice {
            row.instrumental_override = result.instrumental;
        }
        row.female_voice = result.female_voice;
        // The user can switch to Cortinas after analysis, during review.
        if let Some(genre) = result.genre {
            row.source_genre = Some(genre);
        }
        Self::apply_catalog(&self.choices, row);
    }

    fn apply_catalog(choices: &[Vec<Choice>; 3], row: &mut TrackRow) {
        let recordings = &row.catalog_recordings;
        let fields = library::Recording::consensus(recordings, row.instrumental_override);
        let choice = |field: Field, id| {
            choices[field as usize]
                .iter()
                .position(|choice| choice.id == Some(id))
        };
        if let Some(orchestra) = fields.orchestra {
            row.credits[Field::Orchestra as usize] = choice(Field::Orchestra, orchestra);
        }
        if let Some(kind) = fields.track_type {
            row.detected_type = choice(Field::Type, kind);
        }
        if let Some(voice) = fields.voice {
            row.instrumental_override = Some(voice);
        }
        if let Some(ids) = fields.singers {
            let mut singers = ids.iter().filter_map(|&id| choice(Field::Singer, id));
            row.credits[Field::Singer as usize] = singers.next();
            row.additional_singers = singers.collect();
        }
        if let Some(title) = fields.title {
            row.title = TextEdit::new(title);
        }
        if let Some(date) = library::preferred_date(fields.date, Some(&row.date.text))
            .filter(|date| *date != row.date.text)
        {
            row.date = TextEdit::new(date);
        }
    }

    fn finish_analysis(&mut self) {
        for index in 0..self.rows.len() {
            let Some(row) = self.rows[index]
                .as_ref()
                .filter(|row| row.existing.is_none())
            else {
                continue;
            };
            let style = self.tempo_style(row);
            let row = self.rows[index].as_mut().unwrap();
            row.analyzed = true;
            row.file_bpm = FileBpm::detect(&row.path, row.tagged_bpm, !self.destination.is_cortina());
            row.bpm = TextEdit::new(row.suggested_bpm(style));
        }
    }

    fn type_name(&self, row: &TrackRow) -> &str {
        if self.destination.is_cortina() {
            return library::OTHER_TYPE;
        }
        self.credit(row, Field::Type)
            .map_or(library::TANGO_TYPE, |index| {
                self.choices[Field::Type as usize][index].name.as_str()
            })
    }

    fn suggest_genre(&self, row: &TrackRow, lang: Language) -> String {
        let tempo = self.tempo_label(row, lang);
        let cortina = self.destination.is_cortina();
        let voice = row
            .voice()
            .map(|instrumental| match (instrumental, row.female_voice) {
                (true, _) => catalog::voice_label(lang, true),
                (false, Some(true)) => lang.tr("Female vocals", "Voix féminine", "Voz femenina"),
                (false, Some(false)) => lang.tr("Male vocals", "Voix masculine", "Voz masculina"),
                (false, None) => lang.tr("Vocals", "Chant", "Canto"),
            });
        let parts = if cortina {
            [row.source_genre.as_deref(), tempo]
        } else {
            [tempo, voice]
        };
        parts.into_iter().flatten().collect::<Vec<_>>().join(" · ")
    }

    fn genre(&self, row: &TrackRow, lang: Language) -> TextEdit {
        row.genre
            .clone()
            .unwrap_or_else(|| TextEdit::new(self.suggest_genre(row, lang)))
    }

    fn selected(&self) -> impl Iterator<Item = &TrackRow> {
        self.rows.iter().flatten().filter(|row| row.selected)
    }

    fn playlist_choices(&self) -> &[(i64, String)] {
        &self.playlists[usize::from(self.destination.is_cortina())]
    }

    fn credit(&self, track: &TrackRow, field: Field) -> Option<usize> {
        track.credits[field as usize].or_else(|| {
            if field == Field::Type {
                track
                    .detected_type
                    .or(self.default_type.filter(|_| !track.analyzed))
            } else {
                None
            }
        })
    }

    fn needs_review(&self, row: &TrackRow, lang: Language) -> bool {
        row.existing.is_none()
            && row.analyzed
            && (self.tempo_label(row, lang).is_none()
                || row.voice().is_none()
                || (self.destination.is_cortina()
                    && row.source_genre.is_none()
                    && row.genre.is_none())
                || (!self.destination.is_cortina()
                    && (self.credit(row, Field::Type).is_none()
                        || (row.voice() == Some(false)
                            && row.female_voice.is_none()
                            && row.genre.is_none()))))
    }

    fn tempo_style(&self, row: &TrackRow) -> TempoStyle {
        TempoStyle::from_type_name(self.type_name(row), self.destination.is_cortina())
    }

    fn tempo_label(&self, row: &TrackRow, lang: Language) -> Option<&'static str> {
        if !row.analyzed {
            return None;
        }
        let style = self.tempo_style(row);
        let relative = crate::track_edit::parse_bpm(&row.bpm, lang).ok()?? / style.reference_bpm();
        if relative < 0.9 {
            Some(lang.tr("Slow", "Lent", "Lento"))
        } else if relative > 1.1 {
            Some(lang.tr("Fast", "Rapide", "Rápido"))
        } else {
            Some(lang.tr("Medium", "Moyen", "Medio"))
        }
    }

    fn copy_subfolder(&self, track: &TrackRow) -> PathBuf {
        if self.destination.is_cortina() {
            return PathBuf::new();
        }
        let name = |field| {
            self.credit(track, field)
                .map(|index| self.choices[field as usize][index].name.as_str())
        };
        let orchestra = name(Field::Orchestra).unwrap_or(library::UNKNOWN_ORCHESTRA);
        let track_type = name(Field::Type).unwrap_or(library::TANGO_TYPE);
        [
            folder_component(orchestra, library::UNKNOWN_ORCHESTRA),
            folder_component(track_type, library::TANGO_TYPE),
        ]
        .into_iter()
        .collect()
    }

    fn renamed_stem(&self, track: &TrackRow, lang: Language) -> String {
        let unknown = lang.tr("Unknown", "Inconnu", "Desconocido");
        let orchestra = self
            .credit(track, Field::Orchestra)
            .map(|index| self.choices[Field::Orchestra as usize][index].name.as_str());
        let singers = track
            .singers()
            .map(|index| self.choices[Field::Singer as usize][index].name.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        let voice = match track.voice() {
            Some(true) => "Instru",
            _ if !singers.is_empty() => &singers,
            _ => unknown,
        };
        let title = nonempty(&track.title.text)
            .or_else(|| track.path.file_stem().and_then(|stem| stem.to_str()))
            .unwrap_or("Audio");
        safe_stem(&format!(
            "{} - {} - {} - {} - {}",
            title,
            orchestra.unwrap_or(unknown),
            self.type_name(track),
            voice,
            nonempty(&track.date.text).unwrap_or(unknown),
        ))
    }

    fn can_include_in_tanda(&self, row: &TrackRow) -> bool {
        !self.destination.is_cortina()
            && row
                .existing
                .is_none_or(|track| track.user_id.is_some() && !track.is_cortina)
    }

    fn assign_one(&mut self, index: usize, field: Field, value: Option<usize>) {
        let row = self.rows[index].as_ref().unwrap();
        let refresh = field == Field::Type
            && row.analyzed
            && row.bpm.text == row.suggested_bpm(self.tempo_style(row));
        self.rows[index].as_mut().unwrap().set_credit(field, value);
        if refresh {
            let row = self.rows[index].as_ref().unwrap();
            let suggestion = row.suggested_bpm(self.tempo_style(row));
            self.rows[index].as_mut().unwrap().bpm = TextEdit::new(suggestion);
        }
    }

    fn assign(&mut self, field: Field, value: Option<usize>) {
        for index in 0..self.rows.len() {
            if self.rows[index].as_ref().is_some_and(|row| {
                row.selected
                    && row.existing.is_none()
                    && !(field == Field::Singer && row.instrumental_override == Some(true))
            }) {
                self.assign_one(index, field, value);
            }
        }
    }

    fn assign_voice(&mut self, instrumental: bool) {
        for row in self
            .rows
            .iter_mut()
            .flatten()
            .filter(|row| row.selected && row.existing.is_none())
        {
            row.set_voice(instrumental);
        }
    }

    fn choice_id(
        &self,
        db: &Connection,
        field: Field,
        index: Option<usize>,
    ) -> rusqlite::Result<Option<i64>> {
        let Some(index) = index else {
            return Ok(None);
        };
        let choice = &self.choices[field as usize][index];
        if choice.id.is_some() {
            return Ok(choice.id);
        }
        if field != Field::Orchestra {
            return library::named_id(db, field.table(), &choice.name).map(Some);
        }
        let inserted = db.execute(
            "INSERT INTO orchestras (name, ranking)
             SELECT ?1, 4 WHERE NOT EXISTS (
                 SELECT 1 FROM orchestras WHERE trim(name) = ?1 COLLATE NOCASE
             )",
            [&choice.name],
        )?;
        if inserted != 0 {
            return Ok(Some(db.last_insert_rowid()));
        }
        library::named_id(db, field.table(), &choice.name).map(Some)
    }

    fn save(&self, db: &mut Connection, lang: Language) -> Result<Saved, Box<dyn Error>> {
        self.validate(db, lang)?;
        let playlist_name = self.playlist_name.text.trim();
        if self.destination.creates_playlist() && playlist_name.is_empty() {
            return Err(lang
                .tr(
                    "Enter a playlist name.",
                    "Saisis un nom de playlist.",
                    "Introduce un nombre para la lista.",
                )
                .into());
        }
        let target = if self.destination.uses_existing_playlist() {
            let id = self.playlist_id.ok_or_else(|| {
                lang.tr(
                    "Choose an existing playlist.",
                    "Choisis une playlist existante.",
                    "Elige una lista existente.",
                )
            })?;
            Some(playlists::ImportTarget::Existing(id))
        } else if self.destination.creates_playlist() {
            Some(playlists::ImportTarget::New(playlist_name))
        } else {
            None
        };
        let is_cortina = self.destination.is_cortina();
        let dedicated = library::roots::cortinas(db)?.filter(|_| is_cortina);
        let copy_to = if let Some(root) = &dedicated {
            fs::read_dir(root)?;
            Some(root.clone())
        } else {
            self.copy_to
                .as_ref()
                .map(|folder| copy_folder(&self.directory, folder, lang))
                .transpose()?
        };
        let fingerprints: HashMap<_, _> = self
            .rows
            .iter()
            .flatten()
            .map(|row| (&row.path, crate::library_repair::fingerprint(&row.path)))
            .collect();
        let mut audio_index = dedicated.as_deref()
            .map(|root| library::roots::AudioIndex::load(db, root)).transpose()?;
        let mut digests = HashMap::new();
        if let Some(index) = &mut audio_index {
            for row in self.rows.iter().flatten() {
                if let Some(key) = index.digest(&row.path) {
                    digests.insert(&row.path, key);
                }
            }
        }
        // Each copy is removed on error until the database transaction has committed.
        let mut copies = Vec::new();
        let mut renamed_sources = Vec::new();
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if let Some(index) = &audio_index { index.save(&tx)?; }
        let existing = existing_paths(&tx)?;
        let mut writer = TrackWriter::default();
        let mut imported=HashMap::new();
        let mut known=crate::versions::fingerprints(&tx)?;
        let mut added = Vec::new();
        let mut added_video = false;
        let mut tanda_tracks = Vec::new();
        let mut skipped = 0;
        for row in self.rows.iter().flatten() {
            let already = existing.get(&row.path).copied()
                .filter(|_| dedicated.as_ref().is_none_or(|root|row.path.starts_with(root)));
            let in_tanda = row.in_tanda && self.can_include_in_tanda(row);
            let skip = already.is_some_and(|track| !self.destination.accepts_existing(track));
            if skip && !in_tanda {
                skipped += 1;
                continue;
            }
            if !row.path.is_file() {
                return Err(format!(
                    "{}: {}",
                    lang.tr(
                        "File unavailable",
                        "Fichier indisponible",
                        "Archivo no disponible"
                    ),
                    row.path.display()
                )
                .into());
            }
            if in_tanda {
                if let Some(track) = already {
                    if let Some(id) = track.user_id.filter(|_| !track.is_cortina) {
                        tanda_tracks.push(id);
                    } else {
                        return Err(format!(
                            "{}: {}",
                            lang.tr(
                                "Track no longer available for the tanda",
                                "Morceau devenu indisponible pour la tanda",
                                "El tema ya no está disponible para la tanda",
                            ),
                            row.title.text
                        )
                        .into());
                    }
                }
            }
            if skip {
                skipped += 1;
                continue;
            }
            if !is_cortina && already.is_none() {
                if let Some(id)=fingerprints[&row.path].filter(|k|k.size>0).and_then(|k|known.get(&k).copied()){
                    if target.is_some() && !added.contains(&id){added.push(id);}
                    if in_tanda && !tanda_tracks.contains(&id){tanda_tracks.push(id);}
                    skipped+=1;
                    continue
                }
            }
            let digest = digests.get(&row.path);
            if let Some(id) = digest.and_then(|k| audio_index.as_ref()?.ids.get(k)).copied() {
                if already.is_none() {
                    if target.is_some() && !added.contains(&id) {
                        library::mark_imported_cortina(&tx, id)?;
                        added.push(id);
                    } else {
                        skipped += 1;
                    }
                    continue;
                }
            }
            let renamed = (!is_cortina && row.rename && already.is_none()).then(|| self.renamed_stem(row, lang));
            let staged = cue::staged(&self.staged, &row.path);
            let path = if let Some(base) = copy_to.as_ref()
                .or_else(|| staged.then_some(&self.directory))
                .filter(|_| staged || !row.path.starts_with(dedicated.as_ref().unwrap_or(&self.directory)))
            {
                let subfolder = self.copy_subfolder(row);
                let stem = renamed
                    .as_deref()
                    .or_else(|| row.path.file_stem().and_then(|stem| stem.to_str()))
                    .unwrap_or(&row.title.text);
                let copy = if is_cortina {
                    let target = base.join(row.path.file_name().ok_or("Invalid file name")?);
                    if target.exists() || existing.contains_key(&target) {
                        return Err(format!("{}: {}",lang.tr("File name already in use","Nom de fichier déjà utilisé","Nombre de archivo en uso"),target.display()).into());
                    }
                    let mut temp = tempfile::NamedTempFile::new_in(base)?;
                    io::copy(&mut fs::File::open(&row.path)?,temp.as_file_mut())?;
                    temp.into_temp_path().persist_noclobber(&target)?;
                    tempfile::TempPath::try_from_path(target)?
                } else {
                    copy_track(&row.path, stem, base, &subfolder, &existing).map_err(|error| {
                        format!(
                            "{} {} → {}: {error}",
                            lang.tr(
                                "Could not copy",
                                "Impossible de copier",
                                "No se pudo copiar"
                            ),
                            row.path.display(),
                            base.join(&subfolder).display(),
                        )
                    })?
                };
                copies.push(copy);
                &**copies.last().unwrap()
            } else if let Some(stem) = renamed.filter(|stem| {
                row.path
                    .file_stem()
                    .is_none_or(|current| current != stem.as_str())
            }) {
                let parent = row.path.parent().expect("validated absolute import path");
                let source = same_file::Handle::from_path(&row.path)?;
                let destination = available_paths(&row.path, parent, &stem)
                    .filter(|path| !existing.contains_key(path))
                    .find_map(|path| match fs::hard_link(&row.path, &path) {
                        Ok(()) => Some(tempfile::TempPath::try_from_path(path)),
                        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => None,
                        Err(_) => Some(copy_track(
                            &row.path,
                            &stem,
                            parent,
                            Path::new(""),
                            &existing,
                        )),
                    })
                    .expect("unbounded file name candidates")?;
                copies.push(destination);
                renamed_sources.push((&row.path, source));
                &**copies.last().unwrap()
            } else {
                row.path.as_path()
            };
            added_video |= audio::is_video(path);
            let path = path.to_str().expect("validated import path");
            crate::library_repair::save_fingerprint(&tx, path, fingerprints[&row.path])?;
            if let Some(id) = already.and_then(|track| track.user_id) {
                if tx.query_row("SELECT EXISTS(SELECT 1 FROM audio_versions WHERE track_id=?1 AND ?2 IN(file_path,restored_file_path))",rusqlite::params![id,path],|r|r.get::<_,bool>(0))? {
                    if !is_cortina {added.push(id);}
                    continue;
                }
                if is_cortina {
                    library::mark_imported_cortina(&tx, id)?;
                }
                tx.execute(
                    "UPDATE tracks SET is_local = 1, file_path = ?2
                     WHERE id = ?1 AND (is_local = 0 OR file_path IS NOT ?2)",
                    rusqlite::params![id, path],
                )?;
                added.push(id);
                continue;
            }
            let orchestra = row.credits[Field::Orchestra as usize];
            let track_type = if is_cortina {
                None
            } else {
                self.choice_id(&tx, Field::Type, self.credit(row, Field::Type))?
            };
            let orchestra = self.choice_id(&tx, Field::Orchestra, orchestra)?;
            let mut singers = Vec::new();
            if !row.is_instrumental() {
                for index in row.singers() {
                    singers.extend(self.choice_id(&tx, Field::Singer, Some(index))?);
                }
            }
            let id = writer.insert(
                &tx,
                path,
                &row.title.text,
                TrackClassification {
                    orchestra,
                    singers,
                    track_type,
                    date: nonempty(&row.date.text).map(str::to_owned),
                    is_cortina,
                    instrumental_override: row.voice(),
                },
                crate::track_edit::parse_bpm(&row.bpm, lang)?,
            )?;
            if !is_cortina {
                imported.insert(id,row.path.clone());
                if let Some(k)=fingerprints[&row.path]{known.insert(k,id);}
            }
            if let (Some(index),Some(key)) = (&mut audio_index,digest) {
                index.ids.insert(*key,id);
            }
            let genre = self.genre(row, lang);
            tx.prepare_cached("UPDATE tracks SET genre = ?2, rating = ?3 WHERE id = ?1")?
                .execute(rusqlite::params![id, nonempty(&genre.text), row.rating])?;
            for tag in &row.extra_tags {
                tx.prepare_cached(
                    "INSERT OR IGNORE INTO track_tags (track_id, tag_id)
                     SELECT ?1, id FROM tags WHERE id = ?2",
                )?
                .execute(rusqlite::params![id, tag])?;
            }
            if in_tanda {
                tanda_tracks.push(id);
            }
            added.push(id);
        }
        let groups=crate::versions::group(&tx,&imported,false)?;
        for ids in [&mut added,&mut tanda_tracks] {
            if !groups.redirects.is_empty(){
                let mut seen=std::collections::HashSet::new();
                ids.retain_mut(|id|{
                    if let Some(owner)=groups.redirects.get(id){*id=*owner;}
                    seen.insert(*id)
                });
            }
        }
        let playlist = target
            .filter(|_| !added.is_empty())
            .map(|target| playlists::add_imported_tracks(
                &tx, target, is_cortina, &added,
                self.insertion.filter(|_| self.existing_tanda.is_none()),
            ))
            .transpose()?;
        let catalog = catalog::read(&tx)?;
        let mut tanda = false;
        if let Some((id, _)) = self.existing_tanda {
            tanda = crate::tandas::insert_imported(&tx, id, &tanda_tracks, self.insertion)?;
        } else if !tanda_tracks.is_empty() {
            crate::tandas::create_imported(
                &tx,
                &catalog,
                &tanda_tracks,
                self.tanda_name.text.trim(),
            )?;
            tanda = true;
        }
        tx.commit()?;
        for copy in &mut copies {
            copy.disable_cleanup(true);
        }
        let mut originals_kept = 0;
        for (path, source) in renamed_sources {
            let current = same_file::Handle::from_path(path);
            let removed = match current {
                Ok(current) if current == source => {
                    drop(current);
                    drop(source);
                    fs::remove_file(path)
                }
                Ok(_) => Err(io::Error::other("Source file changed during import")),
                Err(error) => Err(error),
            };
            if let Err(error) = removed {
                if error.kind() == io::ErrorKind::NotFound {
                    continue;
                }
                diagnostics::error("import.rename", error);
                originals_kept += 1;
            }
        }
        Ok(Saved {
            versions:groups.redirects.len(),
            matches:groups.review,
            added_video,
            catalog,
            added: added.len(),
            skipped,
            playlist,
            tanda,
            originals_kept,
        })
    }

    fn validate(&self, db: &Connection, lang: Language) -> Result<(), String> {
        for row in self
            .rows
            .iter()
            .flatten()
            .filter(|row| row.existing.is_none())
        {
            crate::track_edit::parse_bpm(&row.bpm, lang)
                .map_err(|error| format!("{}: {error}", row.title.text))?;
            crate::track_edit::validate_date(db, nonempty(&row.date.text), lang)
                .map_err(|error| format!("{}: {error}", row.title.text))?;
            if row.voice().is_none() {
                let message = lang.tr(
                    "Choose Instrumental or Sung.",
                    "Choisissez Instrumental ou Chanté.",
                    "Elige Instrumental o Cantado.",
                );
                return Err(format!("{}: {message}", row.title.text));
            }
        }
        Ok(())
    }
}

fn folder_component(name: &str, fallback: &str) -> String {
    let name = name.trim().replace(invalid_path_character, "_");
    let name = name.trim_end_matches(['.', ' ']);
    if name.is_empty() {
        return fallback.to_owned();
    }
    if is_windows_device_name(name) {
        return format!("_{name}");
    }
    name.to_owned()
}

fn invalid_path_character(ch: char) -> bool {
    ch.is_control() || matches!(ch, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
}

fn is_windows_device_name(name: &str) -> bool {
    // Windows reserves device names even when they have an extension.
    let stem = name
        .split('.')
        .next()
        .unwrap()
        .trim_end()
        .to_ascii_uppercase();
    matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || stem
            .strip_prefix("COM")
            .or_else(|| stem.strip_prefix("LPT"))
            .is_some_and(|suffix| {
                matches!(
                    suffix,
                    "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                )
            })
}

fn import_folder_rank(name: &str, key: &str) -> Option<u32> {
    if key.is_empty() {
        return None;
    }
    if catalog::key(name) == key {
        return Some(0);
    }
    let (stem, number) = name.trim_end().strip_suffix(')')?.rsplit_once(" (")?;
    let number: u32 = number.parse().ok()?;
    (number > 0 && catalog::key(stem) == key).then_some(number)
}

fn import_folder(parent: &Path, name: &str) -> io::Result<PathBuf> {
    let folder = parent.join(name);
    match folder.symlink_metadata() {
        Ok(entry) if entry.is_dir() => return Ok(folder),
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }

    let key = catalog::key(name);
    let mut existing = None;
    for entry in fs::read_dir(parent)? {
        let entry = entry?;
        let Some(rank) = entry
            .file_name()
            .to_str()
            .and_then(|name| import_folder_rank(name, &key))
        else {
            continue;
        };
        let candidate = (rank, entry.path());
        if existing.as_ref().is_none_or(|best| &candidate < best) && entry.file_type()?.is_dir() {
            existing = Some(candidate);
        }
    }
    if let Some((_, path)) = existing {
        return Ok(path);
    }

    match fs::create_dir(&folder) {
        Ok(()) => Ok(folder),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            if folder.symlink_metadata()?.is_dir() {
                Ok(folder)
            } else {
                Err(io::Error::other(format!(
                    "{} is not a regular directory",
                    folder.display()
                )))
            }
        }
        Err(error) => Err(error),
    }
}

fn copy_track(
    source: &Path,
    title: &str,
    base: &Path,
    subfolder: &Path,
    existing: &HashMap<PathBuf, ExistingTrack>,
) -> io::Result<tempfile::TempPath> {
    let mut folder = base.to_owned();
    for (depth, component) in subfolder.iter().enumerate() {
        let name = component.to_str().expect("validated import folder name");
        if depth == 0
            && base
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|base_name| {
                    import_folder_rank(base_name, &catalog::key(name)).is_some()
                })
        {
            continue;
        }
        folder = import_folder(&folder, name)?;
    }
    let mut temporary = tempfile::Builder::new()
        .prefix(".tangodb-import-")
        .tempfile_in(&folder)?;
    io::copy(&mut fs::File::open(source)?, temporary.as_file_mut())?;
    let stem = safe_stem(title);
    for path in available_paths(source, &folder, &stem) {
        if existing.contains_key(&path) {
            continue;
        }
        match temporary.persist_noclobber(&path) {
            Ok(_) => return tempfile::TempPath::try_from_path(path),
            Err(error) if error.error.kind() == io::ErrorKind::AlreadyExists => {
                temporary = error.file
            }
            Err(error) => return Err(error.error),
        }
    }
    unreachable!()
}

fn nonempty(value: &str) -> Option<&str> {
    let value = value.trim();
    (!value.is_empty()).then_some(value)
}

fn safe_stem(title: &str) -> String {
    let title = title.trim().replace(invalid_path_character, "-");
    // Leave room for the extension and a collision suffix within a file component.
    let limit = title.floor_char_boundary(224);
    let title = &title[..limit];
    let stem = title.trim_end_matches(['.', ' ']);
    if stem.is_empty() {
        "Audio".to_owned()
    } else if is_windows_device_name(stem) {
        format!("Audio {stem}")
    } else {
        stem.to_owned()
    }
}

fn available_paths<'a>(
    source: &Path,
    folder: &'a Path,
    stem: &'a str,
) -> impl Iterator<Item = PathBuf> + 'a {
    let suffix = source
        .extension()
        .map_or_else(String::new, |ext| format!(".{}", ext.to_string_lossy()));
    std::iter::once(folder.join(format!("{stem}{suffix}")))
        .chain((2..).map(move |index| folder.join(format!("{stem} - {index}{suffix}"))))
}

fn review_mut(app: &mut App) -> &mut Review {
    let Some(State::Review(review)) = &mut app.track_import else {
        unreachable!();
    };
    review
}

fn dismiss(app: &mut App) {
    if matches!(
        app.track_import,
        Some(State::Saving(_) | State::Analyzing { .. })
    ) {
        return;
    }
    app.open_select = None;
    app.audio.stop_candidate_preview();
    app.track_import = None;
}

fn save(app: &mut App) {
    let lang = app.language();
    let Ok((_, settings)) = &app.catalog else {
        return;
    };
    let Some(State::Review(review)) = app.track_import.take() else {
        return;
    };
    app.open_select = None;
    app.audio.stop_candidate_preview();
    let database = settings.database_path().to_owned();
    let wake = app.audio.waker.clone();
    let (sender, receiver) = mpsc::channel();
    let worker = thread::Builder::new()
        .name("track-import".into())
        .spawn(move || {
            let result = match catalog::connect(&database) {
                Ok(mut db) => review
                    .save(&mut db, lang)
                    .inspect_err(|error| {
                        diagnostics::failure(
                            "import.tracks",
                            "Track import failed",
                            error.as_ref(),
                        );
                    })
                    .map_err(|error| error.to_string()),
                Err(error) => {
                    diagnostics::failure(
                        "import.tracks",
                        "Could not open catalog for track import",
                        &error,
                    );
                    Err(error.to_string())
                }
            };
            let _ = sender.send((review, result));
            if let Some(wake) = wake {
                wake();
            }
        });
    app.track_import = Some(match worker {
        Ok(_) => State::Saving(receiver),
        Err(error) => {
            diagnostics::failure("import.tracks", "Could not start import worker", &error);
            State::Notice(error.to_string())
        }
    });
}

fn finish_save(app: &mut App, mut review: Review, result: Result<Saved, String>) {
    match result {
        Ok(Saved {
            versions,matches,
            added_video,
            catalog: updated,
            added,
            skipped,
            playlist,
            tanda,
            originals_kept,
        }) => {
            diagnostics::info(
                "import.tracks",
                format_args!("Import complete: added={added}, skipped={skipped}"),
            );
            if let Ok((catalog, _)) = &mut app.catalog {
                *catalog = updated;
            }
            app.tracks_imported();
            if versions+matches>0 {app.notify(crate::versions::summary(app.language(),versions,matches));}
            if added_video {
                app.audio.video_component.request();
            }
            if playlist.is_some() {
                music_ui::load_playlists(app);
            }
            if tanda {
                crate::tandas::load(app);
            }
            app.open_select = None;
            app.track_import = Some(State::Complete {
                versions,matches,
                added,
                skipped,
                tab: if review.destination.is_cortina() {
                    Tab::Cortinas
                } else {
                    Tab::Music
                },
                playlist,
                tanda,
                updated_tanda: review.existing_tanda.map(|(id, _)| id).filter(|_| tanda),
                originals_kept,
            });
            if added > 0 {
                let lang = app.language();
                let label = if added == 1 {
                    lang.tr("track imported", "morceau importé", "tema importado")
                } else {
                    lang.tr("tracks imported", "morceaux importés", "temas importados")
                };
                app.notify(format!("{added} {label}"));
            }
        }
        Err(error) => {
            review.error = Some(error);
            app.track_import = Some(State::Review(review));
        }
    }
}

fn unreadable_label(lang: Language, count: usize) -> Option<String> {
    (count > 0).then(|| {
        format!(
            "{}: {count}",
            lang.tr("Unreadable paths", "Chemins illisibles", "Rutas ilegibles")
        )
    })
}

pub(crate) fn view(app: &App, layers: &mut Vec<El>) {
    let Some(state) = &app.track_import else {
        return;
    };
    let kit = &app.dialog_kit();
    let lang = app.language();
    let title = match state {
        State::ChooseSource(true) | State::PickingSource(true) => lang.tr(
            "Import cortinas",
            "Importer des cortinas",
            "Importar cortinas",
        ),
        State::ChooseSource(false) | State::PickingSource(false) => {
            lang.tr("Import", "Importer", "Importar")
        }
        State::OfferModels(..) | State::Analyzing { .. } => lang.tr(
            "1 of 3 · Analyze",
            "1 sur 3 · Analyser",
            "1 de 3 · Analizar",
        ),
        State::Review(review) if !review.organizing => lang.tr(
            "2 of 3 · Classify",
            "2 sur 3 · Classer",
            "2 de 3 · Clasificar",
        ),
        State::Review(_) => lang.tr(
            "3 of 3 · Organize",
            "3 sur 3 · Ranger",
            "3 de 3 · Organizar",
        ),
        _ => lang.tr("Import tracks", "Importer des morceaux", "Importar temas"),
    };
    let dialog = Dialog::new("track-import", title)
        .open(true)
        .close_label(lang.close())
        .close_disabled(matches!(
            state,
            State::PickingSource(_)
                | State::PickingFolder(_)
                | State::Saving(_)
                | State::Analyzing { .. }
        ))
        .on_close(dismiss);
    match state {
        State::ChooseSource(_) | State::PickingSource(_) => {
            let picking = matches!(state, State::PickingSource(_));
            let zone = col()
                .w_full()
                .padding(16.0)
                .gap(12.0)
                .items_center()
                .radius(kit.radius.md)
                .border(1.0, kit.c.border_muted)
                .key("track-import-drop-zone")
                .child(
                    text(lang.tr(
                        "Drop audio files or folders here",
                        "Déposez des fichiers audio ou des dossiers ici",
                        "Suelta aquí archivos de audio o carpetas",
                    ))
                    .font(kit.ty.body)
                    .color(kit.c.text_muted)
                    .wrap(),
                )
                .child(
                    row()
                        .justify_center()
                        .flex_wrap()
                        .gap(8.0)
                        .child(
                            ui::action(lang.tr(
                                "Choose files",
                                "Choisir des fichiers",
                                "Elegir archivos",
                            ))
                            .disabled(picking)
                            .on_press_tx(pick_source_files)
                            .build(kit)
                            .key("track-import-source-files"),
                        )
                        .child(
                            ui::action(lang.tr(
                                "Choose a folder",
                                "Choisir un dossier",
                                "Elegir una carpeta",
                            ))
                            .disabled(picking)
                            .on_press_tx(pick_source_folder)
                            .build(kit)
                            .key("track-import-source-folder"),
                        ),
                );
            let zone = if picking {
                zone
            } else {
                zone.on_drop_files(drop_files).accepts_files(accepts)
            };
            dialog
                .fit()
                .child(col().px(16.0).pb(16.0).child(zone))
                .build(kit, layers);
        }
        State::WaitingForSettings(_) => {}
        State::SettingsRequired(_) => dialog
            .fit()
            .description(lang.tr(
                "Choose a music library folder in Settings before importing.",
                "Choisis un dossier de bibliothèque musicale dans les paramètres avant d’importer.",
                "Elige una carpeta de biblioteca musical en los ajustes antes de importar.",
            ))
            .child(
                row().padding(12.0).justify_end().child(
                    ui::action(lang.tr("Open Settings", "Ouvrir les paramètres", "Abrir ajustes"))
                        .on_press(configure)
                        .build(kit)
                        .key("track-import-settings"),
                ),
            )
            .build(kit, layers),
        State::Discovering(_) => dialog
            .fit()
            .description(lang.tr(
                "Looking for audio files…",
                "Recherche des fichiers audio…",
                "Buscando archivos de audio…",
            ))
            .build(kit, layers),
        State::Outside(files, error) => {
            let inside = files
                .paths
                .iter()
                .filter(|(path, _)| path.starts_with(&files.directory) || cue::staged(&files.staged, path))
                .count();
            let outside = files.paths.len() - inside;
            let description = match lang {
                Language::English => format!("{outside} file(s) are outside the library. Keep their current location or copy them into the library?"),
                Language::French => format!("{outside} fichier(s) hors bibliothèque. Conserver leur emplacement actuel ou les copier dans la bibliothèque ?"),
                Language::Spanish => format!("{outside} archivo(s) fuera de la biblioteca. ¿Conservar su ubicación actual o copiarlos a la biblioteca?"),
            };
            dialog
                .fit()
                .width(620.0)
                .description(description)
                .child(
                    col()
                        .padding(12.0)
                        .gap(8.0)
                        .items_end()
                        .children(error.as_ref().map(|message| ui::copy(message, kit)))
                        .children((inside > 0).then(|| {
                            ui::action(lang.tr(
                                "Import library files only",
                                "Importer uniquement les fichiers de la bibliothèque",
                                "Importar solo los archivos de la biblioteca",
                            ))
                            .on_press(|app| accept_outside(app, true))
                            .build(kit)
                            .key("track-import-inside-only")
                        }))
                        .child(
                            ui::action(lang.tr(
                                "Continue from current location",
                                "Continuer depuis l’emplacement actuel",
                                "Continuar desde la ubicación actual",
                            ))
                            .on_press(|app| accept_outside(app, false))
                            .build(kit)
                            .key("track-import-continue"),
                        )
                        .child(
                            ui::action(lang.tr(
                                "Copy into the library",
                                "Copier dans la bibliothèque",
                                "Copiar a la biblioteca",
                            ))
                            .variant(ButtonVariant::Submit)
                            .on_press_tx(pick_copy_folder)
                            .build(kit)
                            .key("track-import-copy"),
                        )
                        .child(ui::action(lang.cancel()).on_press(dismiss).build(kit)),
                )
                .build(kit, layers);
        }
        State::PickingFolder(_) => dialog
            .fit()
            .description(lang.tr(
                "Choose the copy destination…",
                "Choisis le dossier de destination…",
                "Elige la carpeta de destino…",
            ))
            .build(kit, layers),
        State::OfferModels(files, _) => {
            let missing = models::missing_music_bytes();
            let installed = models::music_installed();
            let activate = if installed {
                lang.tr(
                    "Analyze with models",
                    "Analyser avec les modèles",
                    "Analizar con modelos",
                )
            } else {
                lang.tr(
                    "Download models",
                    "Télécharger les modèles",
                    "Descargar modelos",
                )
            };
            let section = lang.tr(
                "Library section",
                "Section de la bibliothèque",
                "Sección de la biblioteca",
            );
            let mut select_layers = Vec::new();
            let picker = ui::select(
                app,
                "track-import-section",
                section,
                vec!["Tango".into(), "Cortinas".into()],
                Some(usize::from(files.from_cortinas)),
                "",
                |app, index| {
                    if let Some(State::OfferModels(files, _)) = &mut app.track_import {
                        files.from_cortinas = index == 1;
                    }
                },
            )
            .appearance(SelectAppearance::Field)
            .fill()
            .build(kit, &mut select_layers);
            dialog
                .fit()
                .width(620.0)
                .description(lang.tr(
                    "The app analyzes these tracks on this device. Without models, it estimates BPM and uses the file metadata and catalog.",
                    "L’application analyse les morceaux sur cet appareil. Sans modèles, elle estime le BPM et s’appuie sur les métadonnées et le catalogue.",
                    "La aplicación analiza los temas en este dispositivo. Sin modelos, estima el BPM y usa los metadatos y el catálogo.",
                ))
                .child(
                    col()
                        .padding(12.0)
                        .gap(10.0)
                        .children(files.target.is_none().then(|| ui::copy(section, kit)))
                        .children(files.target.is_none().then_some(picker))
                        .child(ui::copy(if files.from_cortinas {
                            lang.tr(
                                "Cortinas keep the type Other. The analysis suggests a musical style, a tempo and whether there is singing.",
                                "Les cortinas gardent le type Autre. L’analyse propose un style, un tempo et indique si le morceau est chanté.",
                                "Las cortinas conservan el tipo Otro. El análisis sugiere un estilo, un tempo e indica si hay canto.",
                            )
                        } else {
                            lang.tr(
                                "The analysis suggests a musical type, a tempo and a voice classification. Matching catalog information takes priority.",
                                "L’analyse propose un type, un tempo et une classification de la voix. Les informations du catalogue priment en cas de correspondance.",
                                "El análisis sugiere un tipo musical, un tempo y una clasificación de la voz. Los datos del catálogo tienen prioridad si hay una coincidencia.",
                            )
                        }, kit).wrap())
                        .children((!installed).then(|| {
                            let size = crate::audio_ui::local_models::size(missing, lang);
                            ui::copy(if missing > 0 {
                                format!("{size} · {}", lang.tr("plus the analysis engine", "plus le moteur d’analyse", "más el motor de análisis"))
                            } else {
                                lang.tr("The analysis engine will download automatically.", "Le moteur d’analyse sera téléchargé automatiquement.", "El motor de análisis se descargará automáticamente.").to_owned()
                            }, kit)
                        }))
                        .child(row().gap(8.0).flex_wrap().justify_end().child(
                            ui::action(lang.tr(
                                "Continue without models",
                                "Continuer sans les modèles",
                                "Continuar sin modelos",
                            ))
                            .on_press(|app| model_choice(app, false))
                            .build(kit)
                            .key("track-import-skip-ai"),
                        ).child(
                            ui::action(activate)
                                .variant(ButtonVariant::Submit)
                                .on_press(|app| model_choice(app, true))
                                .build(kit)
                                .key("track-import-use-ai"),
                        )),
                )
                .build(kit, layers);
            layers.extend(select_layers);
        }
        State::Analyzing { installing, .. } => dialog
            .fit()
            .click_outside(false)
            .description(if installing.is_some() {
                lang.tr(
                    "Installing models and analyzing tracks",
                    "Installation des modèles et analyse des morceaux",
                    "Instalación de modelos y análisis de temas",
                )
            } else {
                lang.tr(
                    "Analyzing musical type, singing and tempo",
                    "Analyse du type musical, du chant et du tempo",
                    "Análisis del tipo musical, el canto y el tempo",
                )
            })
            .child(if let Some(progress) = installing {
                progress.view(lang, kit)
            } else {
                row().padding(12.0).justify_center().child(crate::loading::dancers(kit))
            })
            .build(kit, layers),
        State::Review(review) if review.organizing => organize_view(app, review, dialog, layers),
        State::Review(review) => review_view(app, review, dialog, layers),
        State::Saving(_) => dialog
            .fit()
            .click_outside(false)
            .description(lang.tr(
                "Importing tracks",
                "Import des morceaux",
                "Importando temas",
            ))
            .child(
                row()
                    .padding(12.0)
                    .justify_center()
                    .child(crate::loading::dancers(kit)),
            )
            .build(kit, layers),
        &State::Complete {
            versions,matches,
            added,
            skipped,
            tab,
            playlist,
            tanda,
            updated_tanda,
            originals_kept,
        } => {
            let label = if playlist.is_some() {
                lang.tr("Open playlist", "Ouvrir la playlist", "Abrir la lista")
            } else if updated_tanda.is_some() {
                lang.tr("View tanda", "Voir la tanda", "Ver la tanda")
            } else if tab == Tab::Cortinas {
                lang.tr("View in Cortinas", "Voir dans Cortinas", "Ver en Cortinas")
            } else {
                lang.tr("View in Tangos", "Voir dans Tangos", "Ver en Tangos")
            };
            dialog
                .fit()
                .description(format!(
                    "{}: {added} · {}: {skipped}",
                    lang.tr("Tracks imported", "Morceaux importés", "Temas importados"),
                    lang.tr(
                        "Duplicates skipped",
                        "Doublons ignorés",
                        "Duplicados omitidos"
                    ),
                ))
                .child(col().gap(4.0)
                .children((versions+matches>0).then(||ui::copy(crate::versions::summary(lang,versions,matches),kit).px(12.)))
                .children(tanda.then(|| {
                    ui::copy(if updated_tanda.is_some() {
                        lang.tr("Tanda updated", "Tanda mise à jour", "Tanda actualizada")
                    } else {
                        lang.tr("Tanda created", "Tanda créée", "Tanda creada")
                    }, kit).px(12.0)
                }))
                .children((originals_kept > 0).then(|| {
                    ui::copy(format!("{}: {originals_kept}", lang.tr(
                        "Original files that could not be removed after renaming",
                        "Fichiers d’origine conservés après le renommage, faute de pouvoir les supprimer",
                        "Archivos originales que no se pudieron eliminar tras el cambio de nombre",
                    )), kit).wrap().px(12.0)
                })))
                .child(
                    row().padding(12.0).gap(8.).flex_wrap().justify_end()
                    .children((versions+matches>0).then(||ui::action(lang.tr("Review versions","Examiner les versions","Revisar versiones"))
                        .on_press(move|a:&mut App|{
                            use crate::versions::panel;
                            dismiss(a);
                            panel::select(a, if versions > 0 { panel::MULTIPLE } else { panel::TO_VERIFY });
                        })
                        .build(kit).key("review-imported-versions")))
                    .child(
                        ui::action(label)
                            .variant(ButtonVariant::Submit)
                            .on_press_tx(move |app, tx| {
                                dismiss(app);
                                if let Some(id) = updated_tanda.filter(|_| playlist.is_none()) {
                                    app.commands.tanda = Some(id);
                                    tx.scroll_center(format!("tanda-{id}"));
                                } else {
                                    music_ui::show_recent_imports(app, tab, playlist);
                                }
                            })
                            .build(kit)
                            .key("track-import-show-destination"),
                    ),
                )
                .build(kit, layers);
        }
        State::Notice(message) => dialog.fit().description(message).build(kit, layers),
    }
}

fn unassigned(lang: Language) -> &'static str {
    lang.tr("Unassigned", "Non renseigné", "Sin asignar")
}

fn to_review(lang: Language) -> &'static str {
    lang.tr("To review", "À vérifier", "Por revisar")
}

fn type_label(lang: Language, name: &str) -> &str {
    if name.eq_ignore_ascii_case(library::OTHER_TYPE) {
        lang.tr("Other", "Autre", "Otro")
    } else {
        name
    }
}

fn metadata_select(
    app: &App,
    review: &Review,
    field: Field,
    index: Option<usize>,
    layers: &mut Vec<El>,
) -> El {
    let lang = app.language();
    let kit = &app.dialog_kit();
    let label = field.label(lang);
    let options = &review.choices[field as usize];
    let can_create = field != Field::Type;
    let empty = if field == Field::Type {
        lang.tr("Automatic", "Automatique", "Automático")
    } else {
        unassigned(lang)
    };
    let first_choice = 1 + usize::from(can_create);
    let names = std::iter::once(empty)
        .chain(can_create.then(|| field.create_label(lang)))
        .map(str::to_owned)
        .chain(options.iter().map(|choice| {
            if field == Field::Type {
                type_label(lang, &choice.name).to_owned()
            } else {
                choice.name.clone()
            }
        }));
    let rows = index.and_then(|index| review.rows[index].as_ref());
    let mut selected = rows
        .into_iter()
        .chain(
            index
                .is_none()
                .then(|| review.selected())
                .into_iter()
                .flatten(),
        )
        .filter(|row| {
            row.existing.is_none()
                && !(field == Field::Singer && row.instrumental_override == Some(true))
        })
        .map(|row| {
            let detected = if field == Field::Type {
                row.detected_type
            } else {
                None
            };
            row.credits[field as usize].or(detected)
        });
    let first = selected.next();
    let current = first
        .filter(|first| selected.all(|value| value == *first))
        .map(|value| value.map_or(0, |index| index + first_choice));
    let placeholder = lang.tr("Mixed values", "Valeurs différentes", "Valores distintos");
    let disabled = first.is_none() || (field == Field::Type && review.destination.is_cortina());
    let choose = move |app: &mut App, choice: usize| {
        let review = review_mut(app);
        if can_create && choice == 1 {
            review.new_name = Some(NewName {
                field,
                input: TextEdit::default(),
                row: index,
            });
        } else if let Some(index) = index {
            review.assign_one(index, field, choice.checked_sub(first_choice));
        } else {
            review.assign(field, choice.checked_sub(first_choice));
        }
    };
    let control = if let Some((index, track)) = index.zip(rows) {
        ui::search_select_with_state(
            app,
            format!("{}-{index}", field.key()),
            label,
            names,
            current,
            placeholder,
            &track.credit_selects[field as usize],
            move |app| {
                &mut review_mut(app).rows[index].as_mut().unwrap().credit_selects[field as usize]
            },
            choose,
        )
        .fill()
        .disabled(disabled)
        .build(kit, layers)
    } else if can_create {
        ui::search_select(
            app,
            field.key(),
            label,
            names.collect(),
            current,
            placeholder,
            choose,
        )
        .fill()
        .disabled(disabled)
        .build(kit, layers)
    } else {
        ui::select(
            app,
            field.key(),
            label,
            names.collect(),
            current,
            placeholder,
            choose,
        )
        .appearance(SelectAppearance::Field)
        .fill()
        .disabled(disabled)
        .build(kit, layers)
    };
    col()
        .grow(1.0)
        .min_w(0.0)
        .gap(4.0)
        .child(ui::copy(label, kit))
        .child(control)
}

fn destination_controls(app: &App, review: &Review, layers: &mut Vec<El>) -> El {
    let kit = &app.dialog_kit();
    let lang = app.language();
    let label = lang.tr("Playlist", "Playlist", "Lista");
    let destinations: Vec<_> = Destination::ALL
        .into_iter()
        .filter(|destination| destination.is_cortina() == review.destination.is_cortina())
        .collect();
    let destination = ui::select(
        app,
        "track-import-destination",
        label,
        destinations
            .iter()
            .map(|destination| destination.label(lang).to_owned())
            .collect(),
        destinations
            .iter()
            .position(|&destination| destination == review.destination),
        "",
        move |app, index| {
            let review = review_mut(app);
            let destination = destinations[index];
            if review.destination == destination {
                return;
            }
            review.destination = destination;
            if review.existing_tanda.is_none() {
                review.insertion = None;
            }
            review.playlist_id = None;
            for track in review.rows.iter_mut().flatten() {
                if !track.can_import(destination) {
                    track.selected = false;
                }
            }
            review.error = None;
        },
    )
    .appearance(SelectAppearance::Field)
    .fill()
    .menu_width(440.0)
    .build(kit, layers);
    col()
        .w_full()
        .gap(4.0)
        .child(ui::copy(label, kit))
        .child(destination)
        .children((review.destination.creates_playlist()).then(|| {
            let label = lang.tr("Playlist name", "Nom de la playlist", "Nombre de la lista");
            col().gap(4.0).child(ui::copy(label, kit)).child(
                TextInput::new(&review.playlist_name)
                    .label(label)
                    .width(None)
                    .on_edit(|app: &mut App| &mut review_mut(app).playlist_name)
                    .build(&app.field_kit(kit, Role::Form))
                    .key("track-import-playlist-name"),
            )
        }))
        .children(review.destination.uses_existing_playlist().then(|| {
            let label = lang.tr("Existing playlist", "Playlist existante", "Lista existente");
            let choices = review.playlist_choices();
            let placeholder = if choices.is_empty() {
                lang.tr(
                    "No playlist in this category",
                    "Aucune playlist dans cette catégorie",
                    "No hay listas en esta categoría",
                )
            } else {
                lang.tr(
                    "Choose a playlist",
                    "Choisir une playlist",
                    "Elegir una lista",
                )
            };
            let picker = ui::select(
                app,
                "track-import-existing-playlist",
                label,
                choices.iter().map(|(_, name)| name.clone()).collect(),
                choices
                    .iter()
                    .position(|(id, _)| Some(*id) == review.playlist_id),
                placeholder,
                |app, index| {
                    let review = review_mut(app);
                    let id = review.playlist_choices()[index].0;
                    if review.playlist_id != Some(id) && review.existing_tanda.is_none() {
                        review.insertion = None;
                    }
                    review.playlist_id = Some(id);
                    review.error = None;
                },
            )
            .appearance(SelectAppearance::Field)
            .fill()
            .menu_width(600.0)
            .disabled(choices.is_empty())
            .build(kit, layers);
            col().gap(4.0).child(ui::copy(label, kit)).child(picker)
        }))
}

fn organize_view(app: &App, review: &Review, dialog: Dialog, layers: &mut Vec<El>) {
    let lang = app.language();
    let kit = &app.dialog_kit();
    let mut select_layers = Vec::new();
    let can_save = review.rows.iter().flatten().any(|row| {
        row.can_import(review.destination) || (row.in_tanda && review.can_include_in_tanda(row))
    });
    let dedicated = app.catalog.as_ref().ok().and_then(|(_,s)|s.cortina_directory.as_ref())
        .filter(|_|review.destination.is_cortina());
    let tanda = review
        .rows
        .iter()
        .flatten()
        .any(|row| row.in_tanda && review.can_include_in_tanda(row));
    let content = col().w_full().padding(12.0).gap(12.0)
        .child(destination_controls(app, review, &mut select_layers))
        .children(dedicated.or(review.copy_to.as_ref()).map(|folder| {
            row().gap(8.0).items_center()
                .child(ui::copy(format!("{}: {}", lang.tr("Copy into", "Copier dans", "Copiar a"), folder.display()), kit)
                    .wrap_anywhere().grow(1.0).min_w(0.0))
                .children(dedicated.is_none().then(||ui::action(lang.tr("Change folder", "Changer de dossier", "Cambiar de carpeta"))
                    .on_press_tx(pick_copy_folder).build(kit).key("track-import-change-folder")))
        }))
        .children((!review.destination.is_cortina()).then(|| {
            let name = lang.tr("Tanda name", "Nom de la tanda", "Nombre de la tanda");
            col().w_full().gap(8.0)
                .child(app.divider(kit, Divider::horizontal()))
                .child(text(match &review.existing_tanda {
                    Some((_, title)) => format!("{} : {title}", lang.tr("Add to tanda", "Ajouter à la tanda", "Añadir a la tanda")),
                    None => lang.tr("Create a tanda", "Créer une tanda", "Crear una tanda").to_owned(),
                }).wrap().font(kit.ty.ui_medium).color(kit.c.text_base))
                .child(ui::copy(lang.tr(
                    "Select the tracks for the tanda. This selection does not limit the import or the playlist.",
                    "Coche les morceaux à mettre dans la tanda. Cette sélection ne limite pas l’import ni la playlist.",
                    "Marca los temas para la tanda. Esta selección no limita la importación ni la lista.",
                ), kit).wrap())
                .children(review.rows.iter().enumerate().filter_map(|(index, slot)| {
                    let track = slot.as_ref().filter(|track| review.can_include_in_tanda(track))?;
                    Some(Checkbox::new(track.in_tanda)
                        .label(&track.title.text)
                        .on_toggle(move |app: &mut App| {
                            let review = review_mut(app);
                            let track = review.rows[index].as_mut().unwrap();
                            track.in_tanda = !track.in_tanda;
                            review.error = None;
                        })
                        .build(kit).key(format!("track-import-tanda-{index}")))
                }))
                .children((tanda && review.existing_tanda.is_none()).then(|| {
                    TextInput::new(&review.tanda_name).label(name)
                        .placeholder(lang.tr("Automatic name", "Nom automatique", "Nombre automático"))
                        .width(None).on_edit(|app: &mut App| &mut review_mut(app).tanda_name)
                        .build(&app.field_kit(kit, Role::Form)).key("track-import-tanda-name")
                }))
        }));
    dialog
        .width(880.0)
        .fit()
        .click_outside(false)
        .child(
            col()
                .h(550.0)
                .shrink()
                .min_h(0.0)
                .child(
                    kit.scroll_bar(
                        col()
                            .key("track-import-organize-scroll")
                            .grow(1.0)
                            .shrink()
                            .min_h(0.0)
                            .scroll(ScrollSpec::default())
                            .child(content),
                    )
                    .grow(1.0)
                    .shrink()
                    .min_h(0.0),
                )
                .child(
                    col()
                        .padding(12.0)
                        .gap(6.0)
                        .children(
                            review
                                .error
                                .as_ref()
                                .map(|error| ui::copy(error, kit).wrap()),
                        )
                        .child(
                            row()
                                .gap(8.0)
                                .justify_end()
                                .child(
                                    ui::action(lang.tr("Back", "Retour", "Atrás"))
                                        .on_press(|app: &mut App| {
                                            app.open_select = None;
                                            let review = review_mut(app);
                                            review.organizing = false;
                                            review.error = None;
                                        })
                                        .build(kit)
                                        .key("track-import-back"),
                                )
                                .child(
                                    ui::action(lang.tr("Import", "Importer", "Importar"))
                                        .variant(ButtonVariant::Submit)
                                        .disabled(
                                            !can_save
                                                || (review.destination.creates_playlist()
                                                    && nonempty(&review.playlist_name.text)
                                                        .is_none())
                                                || (review.destination.uses_existing_playlist()
                                                    && review.playlist_id.is_none()),
                                        )
                                        .on_press(save)
                                        .build(kit)
                                        .default_button()
                                        .key("track-import-confirm"),
                                ),
                        ),
                ),
        )
        .build(kit, layers);
    layers.extend(select_layers);
}

fn review_view(app: &App, review: &Review, dialog: Dialog, layers: &mut Vec<El>) {
    let lang = app.language();
    let kit = &app.dialog_kit();
    let editable = review.rows.iter().flatten().count();
    let selected = review.selected().count();
    let all_selected = editable > 0 && editable == selected;
    let mut select_layers = Vec::new();
    let controls = col()
        .padding(12.0)
        .gap(8.0)
        .child(ui::copy(lang.tr(
            "Edit fields directly, or select tracks to edit them together.",
            "Modifie les champs directement, ou coche plusieurs morceaux pour les modifier ensemble.",
            "Edita los campos directamente o marca varios temas para editarlos juntos.",
        ), kit))
        .child(
            row()
                .items_center()
                .justify_between()
                .child(
                    Checkbox::new(all_selected)
                        .label(lang.tr("Select all", "Tout sélectionner", "Seleccionar todo"))
                        .disabled(editable == 0)
                        .on_toggle(move |app: &mut App| {
                            let review = review_mut(app);
                            for row in review.rows.iter_mut().flatten() {
                                 row.selected = !all_selected;
                            }
                        })
                        .build(kit)
                        .key("track-import-select-all"),
                )
                .child(
                    ui::action(lang.tr(
                        "Remove selected",
                        "Retirer la sélection",
                        "Quitar la selección",
                    ))
                    .disabled(selected == 0)
                    .on_press(|app: &mut App| {
                        for slot in &mut review_mut(app).rows {
                            if slot.as_ref().is_some_and(|row| row.selected) {
                                *slot = None;
                            }
                        }
                        app.open_select = None;
                    })
                    .build(kit)
                    .no_press_on_return()
                    .key("track-import-remove"),
                ),
        )
        .child(
            row()
                .gap(10.0)
                .children((!review.destination.is_cortina()).then(||
                    metadata_select(app, review, Field::Type, None, &mut select_layers)))
                .child(metadata_select(app, review, Field::Orchestra, None, &mut select_layers))
                .child({
                    let mut tracks = review.selected().filter(|row| row.existing.is_none());
                    let first = tracks.next();
                    let voice = first.and_then(TrackRow::voice)
                        .filter(|&v| tracks.all(|row| row.voice() == Some(v)));
                    crate::track_edit::voice_field(app, "track-import-voice", voice, first.is_none(),
                        |app, voice| review_mut(app).assign_voice(voice), &mut select_layers)
                })
                .children(
                    review.selected().any(|row| {
                        row.existing.is_none() && row.instrumental_override != Some(true)
                    }).then(|| metadata_select(app, review, Field::Singer, None, &mut select_layers)),
                ),
        );
    let viewport = col()
        .key("track-import-scroll")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec::default())
        .child(col().w_full().padding(12.0).gap(16.0).children(
            review.rows.iter().enumerate().filter_map(|(index, track)| {
                track
                    .as_ref()
                    .map(|track| track_row(app, review, index, track, &mut select_layers))
            }),
        ));
    dialog
        .width(880.0)
        .fit()
        .click_outside(false)
        .child(
            col()
                .h(620.0)
                .shrink()
                .min_h(0.0)
                .child(controls)
                .child(kit.scroll_bar(viewport).grow(1.0).shrink().min_h(0.0))
                .child(
                    col()
                        .padding(12.0)
                        .gap(4.0)
                        .children(
                            unreadable_label(lang, review.unreadable).map(|msg| ui::copy(msg, kit)),
                        )
                        .children(review.error.as_ref().map(|msg| ui::copy(msg, kit)))
                        .child(
                            row()
                                .justify_end()
                                .gap(8.0)
                                .child(ui::action(lang.cancel()).on_press(dismiss).build(kit))
                                .child(
                                    ui::action(lang.tr(
                                        "Continue to organizing",
                                        "Continuer vers le rangement",
                                        "Continuar a organizar",
                                    ))
                                    .variant(ButtonVariant::Submit)
                                    .disabled(editable == 0)
                                    .on_press(|app: &mut App| {
                                        app.open_select = None;
                                        app.audio.stop_candidate_preview();
                                        let (Some(State::Review(review)), Ok((_, settings))) =
                                            (&app.track_import, &app.catalog)
                                        else {
                                            return;
                                        };
                                        let invalid =
                                            review.validate(&settings.db, app.language()).err();
                                        let review = review_mut(app);
                                        review.organizing = invalid.is_none();
                                        review.error = invalid;
                                    })
                                    .build(kit)
                                    .key("track-import-next"),
                                ),
                        ),
                ),
        )
        .build(kit, layers);
    layers.extend(select_layers);
    if let Some(draft) = &review.new_name {
        new_name_dialog(app, draft, layers);
    }
}

fn track_row(
    app: &App,
    review: &Review,
    index: usize,
    track: &TrackRow,
    layers: &mut Vec<El>,
) -> El {
    let kit = &app.dialog_kit();
    let lang = app.language();
    let title_label = lang.tr("Title", "Titre", "Título");
    let filename = track
        .path
        .file_name()
        .unwrap_or(track.path.as_os_str())
        .to_string_lossy();
    let editable = track.existing.is_none();
    let title = if track.existing.is_some() {
        ui::copy(&track.title.text, kit)
    } else {
        TextInput::new(&track.title)
            .label(title_label)
            .width(None)
            .on_edit(move |app: &mut App| &mut review_mut(app).rows[index].as_mut().unwrap().title)
            .build(&app.field_kit(kit, Role::Form))
            .key(format!("track-import-title-{index}"))
    };
    let fields = row()
        .w_full()
        .gap(8.0)
        .items_start()
        .child(
            col()
                .grow(1.5)
                .min_w(0.0)
                .gap(4.0)
                .children(editable.then(|| ui::copy(title_label, kit)))
                .child(title),
        )
        .children(
            editable.then(|| metadata_select(app, review, Field::Orchestra, Some(index), layers)),
        )
        .children(editable.then(|| {
            col().gap(4.0).child(ui::copy("BPM", kit)).child(
                TextInput::new(&track.bpm)
                    .label("BPM")
                    .placeholder("BPM")
                    .width(Some(90.0))
                    .on_edit(move |app: &mut App| {
                        &mut review_mut(app).rows[index].as_mut().unwrap().bpm
                    })
                    .build(&app.field_kit(kit, Role::Form))
                    .key(format!("track-import-bpm-{index}")),
            )
        }));
    row()
        .key(format!("track-import-row-{index}"))
        .w_full()
        .gap(8.0)
        .items_start()
        .child(
            Checkbox::new(track.selected)
                .on_toggle(move |app: &mut App| {
                    if let Some(track) = &mut review_mut(app).rows[index] {
                        track.selected = !track.selected;
                    }
                })
                .build(kit)
                .mt(10.0)
                .label(filename.as_ref())
                .key(format!("track-import-select-{index}")),
        )
        .child(
            crate::audio_ui::candidate_preview_button(app, &track.path, index).mt(10.0),
        )
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(6.0)
                .child(track.timeline.view(app, kit, "track-import", index, move |app| {
                    let State::Review(review) = app.track_import.as_mut()? else {
                        return None;
                    };
                    Some(&mut review.rows.get_mut(index)?.as_mut()?.timeline)
                }))
                .child(fields)
                .children((!editable).then(|| {
                    ui::copy(
                        lang.tr(
                            "Already in the database",
                            "Déjà dans la bibliothèque",
                            "Ya está en la biblioteca",
                        ),
                        kit,
                    )
                }))
                .children(editable.then(|| track_details(app, review, index, track, layers)))
                .child({
                    let preview = if editable && !review.destination.is_cortina() {
                        let proposed = available_paths(
                            &track.path,
                            Path::new(""),
                            &review.renamed_stem(track, lang),
                        )
                        .next()
                        .unwrap();
                        format!("{filename} → {}", proposed.display())
                    } else {
                        filename.into_owned()
                    };
                    ui::copy(preview, kit)
                        .wrap_anywhere()
                        .key(format!("track-import-filename-{index}"))
                })
                .children((editable && !review.destination.is_cortina()).then(|| {
                    Checkbox::new(track.rename)
                        .label(lang.tr(
                            "Rename the file?",
                            "Renommer le fichier ?",
                            "¿Cambiar el nombre del archivo?",
                        ))
                        .on_toggle(move |app: &mut App| {
                            let track = review_mut(app).rows[index].as_mut().unwrap();
                            track.rename = !track.rename;
                        })
                        .build(kit)
                        .key(format!("track-import-rename-{index}"))
                }))
                .children(crate::audio_ui::candidate_preview_error(app, &track.path))
                .children(
                    review
                        .needs_review(track, lang)
                        .then(|| ui::copy(to_review(lang), kit)),
                ),
        )
}

fn track_details(
    app: &App,
    review: &Review,
    index: usize,
    track: &TrackRow,
    layers: &mut Vec<El>,
) -> El {
    let kit = &app.dialog_kit();
    let lang = app.language();
    let genre_label = lang.tr("Genre", "Genre", "Género");
    let genre = review.genre(track, lang);
    let input = |key, label, value, field: fn(&mut TrackRow) -> &mut TextEdit| {
        col()
            .grow(1.0)
            .min_w(0.0)
            .gap(4.0)
            .child(ui::copy(label, kit))
            .child(
                TextInput::new(value)
                    .label(label)
                    .width(None)
                    .on_edit(move |app: &mut App| {
                        field(review_mut(app).rows[index].as_mut().unwrap())
                    })
                    .build(&app.field_kit(kit, Role::Form))
                    .key(key),
            )
    };
    let tag_choices: Vec<_> = review
        .tags
        .iter()
        .filter(|(id, _)| !track.extra_tags.contains(id))
        .collect();
    let add_tag = lang.tr("Add a tag", "Ajouter un tag", "Añadir una etiqueta");
    let ids: Vec<_> = tag_choices.iter().map(|(id, _)| *id).collect();
    let tags = ui::search_select_with_state(
        app,
        format!("track-import-row-tags-{index}"),
        add_tag,
        tag_choices.iter().map(|(_, name)| name.clone()),
        None,
        add_tag,
        &track.tag_select,
        move |app| &mut review_mut(app).rows[index].as_mut().unwrap().tag_select,
        move |app, choice| {
            review_mut(app).rows[index]
                .as_mut()
                .unwrap()
                .extra_tags
                .insert(ids[choice]);
        },
    )
    .fill()
    .disabled(tag_choices.is_empty())
    .build(kit, layers);
    let instrumental = track.voice() == Some(true);
    col()
        .gap(8.0)
        .w_full()
        .child(
            row()
                .items_end()
                .gap(8.0)
                .child(if review.destination.is_cortina() {
                    col()
                        .gap(4.0)
                        .child(ui::copy(Field::Type.label(lang), kit))
                        .child(ui::copy(type_label(lang, library::OTHER_TYPE), kit))
                        .into()
                } else {
                    metadata_select(app, review, Field::Type, Some(index), layers)
                })
                .child(
                    col().grow(1.0).min_w(0.0).gap(4.0)
                        .child(ui::copy(lang.tr("Voice", "Voix", "Voz"), kit))
                        .child(ui::search_select_with_state(
                            app,
                            format!("track-import-voice-{index}"),
                            lang.tr("Voice", "Voix", "Voz"),
                            [true, false].into_iter().map(|v| catalog::voice_label(lang, v).to_owned()),
                            track.voice().map(|v| usize::from(!v)),
                            lang.tr("Unknown", "Indéterminée", "Indeterminada"),
                            &track.voice_select,
                            move |app| &mut review_mut(app).rows[index].as_mut().unwrap().voice_select,
                            move |app, choice| review_mut(app).rows[index].as_mut().unwrap().set_voice(choice == 0),
                        ).fill().build(kit, layers)),
                )
                .children(
                    (!instrumental)
                        .then(|| metadata_select(app, review, Field::Singer, Some(index), layers)),
                ),
        )
        .child(
            row()
                .gap(8.0)
                .child(input(
                    "track-import-row-date",
                    lang.tr("Date", "Date", "Fecha"),
                    &track.date,
                    |row| &mut row.date,
                ))
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(4.0)
                        .child(ui::copy(genre_label, kit))
                        .child(
                            TextInput::new(&genre)
                                .label(genre_label)
                                .width(None)
                                .on_edit(move |app: &mut App| {
                                    let lang = app.language();
                                    let review = review_mut(app);
                                    let suggestion =
                                        review.genre(review.rows[index].as_ref().unwrap(), lang);
                                    review.rows[index]
                                        .as_mut()
                                        .unwrap()
                                        .genre
                                        .get_or_insert(suggestion)
                                })
                                .build(&app.field_kit(kit, Role::Form))
                                .key("track-import-row-genre"),
                        ),
                ),
        )
        .children(
            track
                .catalog_dates
                .iter()
                .any(|date| date != &track.date.text)
                .then(|| {
                    row()
                        .gap(6.0)
                        .items_center()
                        .flex_wrap()
                        .child(ui::copy(
                            lang.tr("Catalog dates", "Dates du catalogue", "Fechas del catálogo"),
                            kit,
                        ))
                        .children(track.catalog_dates.iter().map(|date| {
                            let date = date.clone();
                            let key = format!("track-import-date-choice-{index}-{date}");
                            ui::action(&date)
                                .variant(ButtonVariant::Outline)
                                .on_press(move |app: &mut App| {
                                    review_mut(app).rows[index].as_mut().unwrap().date =
                                        TextEdit::new(&date);
                                })
                                .build(kit)
                                .key(key)
                        }))
                }),
        )
        .child(
            row()
                .gap(8.0)
                .items_center()
                .child(
                    text(lang.tr("Rating", "Note", "Puntuación"))
                        .font(kit.ty.body)
                        .color(kit.c.text_muted),
                )
                .child(
                    music_ui::rating_stars(app, kit, track.rating, move |app, rating| {
                        review_mut(app).rows[index].as_mut().unwrap().rating = rating;
                    })
                    .min_w(95.0)
                    .key(format!("track-import-rating-{index}")),
                )
                .child(col().grow(1.0).min_w(0.0).child(tags)),
        )
        .children((!track.extra_tags.is_empty()).then(|| {
            row().gap(8.0).flex_wrap().children(
                review
                    .tags
                    .iter()
                    .filter(|(id, _)| track.extra_tags.contains(id))
                    .map(|(id, name)| {
                        let id = *id;
                        Checkbox::new(true)
                            .label(name)
                            .on_toggle(move |app: &mut App| {
                                review_mut(app).rows[index]
                                    .as_mut()
                                    .unwrap()
                                    .extra_tags
                                    .remove(&id);
                            })
                            .build(kit)
                            .key(format!("track-import-manual-tag-{id}"))
                    }),
            )
        }))
}

fn new_name_dialog(app: &App, draft: &NewName, layers: &mut Vec<El>) {
    let kit = &app.dialog_kit();
    let lang = app.language();
    let label = lang.tr("Name", "Nom", "Nombre");
    let cancel = |app: &mut App| review_mut(app).new_name = None;
    Dialog::new("track-import-new-name", draft.field.create_label(lang))
        .open(true)
        .fit()
        .close_label(lang.close())
        .on_close(cancel)
        .child(
            col()
                .padding(12.0)
                .gap(8.0)
                .child(ui::copy(label, kit))
                .child(
                    TextInput::new(&draft.input)
                        .label(label)
                        .width(None)
                        .on_edit(|app: &mut App| {
                            &mut review_mut(app).new_name.as_mut().unwrap().input
                        })
                        .build(&app.field_kit(kit, Role::Form))
                        .key("track-import-new-name-input"),
                )
                .child(
                    row()
                        .gap(8.0)
                        .justify_end()
                        .child(ui::action(lang.cancel()).on_press(cancel).build(kit))
                        .child(
                            ui::action(lang.tr("Add", "Ajouter", "Añadir"))
                                .variant(ButtonVariant::Submit)
                                .disabled(draft.input.text.trim().is_empty())
                                .on_press(add_name)
                                .build(kit)
                                .default_button()
                                .key("track-import-add-name"),
                        ),
                ),
        )
        .build(kit, layers);
}

fn add_name(app: &mut App) {
    let review = review_mut(app);
    let Some(draft) = review.new_name.take() else {
        return;
    };
    let name = draft.input.text.trim();
    if name.is_empty() {
        return;
    }
    if draft.field == Field::Singer && crate::catalog::instrumental_label(name) {
        return;
    }
    if draft.field == Field::Orchestra && name.eq_ignore_ascii_case(library::UNKNOWN_ORCHESTRA) {
        if let Some(index) = draft.row {
            review.rows[index]
                .as_mut()
                .unwrap()
                .set_credit(draft.field, None);
        } else {
            review.assign(draft.field, None);
        }
        return;
    }
    let options = &mut review.choices[draft.field as usize];
    let index = options
        .iter()
        .position(|choice| choice.name.trim().eq_ignore_ascii_case(name))
        .unwrap_or_else(|| {
            let index = if draft.field == Field::Orchestra {
                let range = &mut review.orchestra_drafts;
                let key = name.to_ascii_lowercase();
                let index = range.start + options[range.clone()]
                    .partition_point(|choice| choice.name.to_ascii_lowercase() < key);
                range.end += 1;
                for row in review.rows.iter_mut().flatten() {
                    if let Some(selected) = &mut row.credits[Field::Orchestra as usize] {
                        if *selected >= index {
                            *selected += 1;
                        }
                    }
                }
                index
            } else {
                options.len()
            };
            options.insert(index, Choice {
                id: None,
                name: name.into(),
            });
            index
        });
    if let Some(row) = draft.row {
        review.rows[row]
            .as_mut()
            .unwrap()
            .set_credit(draft.field, Some(index));
    } else {
        review.assign(draft.field, Some(index));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Env, Key, KeyEvent, Mods, Runtime};
    use std::{
        fs,
        time::{Duration, Instant},
    };

    fn click(rt: &mut Runtime<App>, key: &str) {
        let (x, y) = rt
            .find(key)
            .unwrap_or_else(|| panic!("Missing control: {key}"));
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.3);
    }

    fn wait_for(rt: &mut Runtime<App>, key: &str) {
        wait_until(rt, key, |rt| rt.find(key).is_some());
    }

    fn classify_without_models(rt: &mut Runtime<App>) {
        wait_for(rt, "track-import-skip-ai");
        click(rt, "track-import-skip-ai");
        wait_for(rt, "track-import-next");
    }

    fn organize(rt: &mut Runtime<App>) {
        for row in review_mut(&mut rt.state).rows.iter_mut().flatten() {
            if row.existing.is_none() && row.voice().is_none() {
                row.set_voice(true);
            }
        }
        click(rt, "track-import-next");
        wait_for(rt, "track-import-confirm");
    }

    fn wait_until(rt: &mut Runtime<App>, expected: &str, ready: impl Fn(&Runtime<App>) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !ready(rt) {
            assert!(
                Instant::now() < deadline,
                "Timed out waiting for {expected}"
            );
            thread::sleep(Duration::from_millis(5));
            rt.frame(0.3);
        }
    }

    #[test]
    fn shows_and_reads_real_audio_in_tangos_after_import() {
        let temp = tempfile::tempdir().unwrap();
        let database = temp.path().join("catalog.sqlite");
        fs::write(&database, include_bytes!("../tandalibredb.sqlite")).unwrap();
        let (catalog, mut settings) = catalog::open(&database).unwrap();
        let library = temp.path().join("Music");
        fs::create_dir(&library).unwrap();
        settings.set_music_directory(library.clone()).unwrap();

        let paths = [
            ("MP3.mp3", include_bytes!("test_audio/tone.mp3").as_slice()),
            ("AAC.AAC", include_bytes!("test_audio/tone.AAC").as_slice()),
            (
                "Vorbis.ogg",
                include_bytes!("test_audio/tone.ogg").as_slice(),
            ),
            (
                "FLAC.flac",
                include_bytes!("test_audio/tone.flac").as_slice(),
            ),
            ("Wave.wav", include_bytes!("test_audio/tone.wav").as_slice()),
            ("AIFF.aif", include_bytes!("test_audio/tone.aif").as_slice()),
        ]
        .map(|(name, bytes)| {
            let path = library.join(name);
            fs::write(&path, bytes).unwrap();
            path.canonicalize().unwrap()
        });
        let mut rt = rune::App::new(ui::spec())
            .init(move || App::new(Ok((catalog, settings))))
            .headless_runtime((900.0, 700.0), Env::default());
        rt.frame(0.3);
        click(&mut rt, "t-music");
        rt.state.music.search_mut(Tab::Music).query = TextEdit::new("unrelated search");
        rt.frame(0.3);
        click(&mut rt, "music-import-tracks");
        click(&mut rt, "track-import-source-files");
        rt.resolve_file_dialog_files(Some(paths.to_vec())).unwrap();
        wait_for(&mut rt, "track-import-skip-ai");
        assert!(
            rt.find("track-import-use-ai").unwrap().0 > rt.find("track-import-skip-ai").unwrap().0
        );
        classify_without_models(&mut rt);
        wait_for(&mut rt, "track-import-waveform-0");
        let ([x, y, w, h], _) = rt.presented("track-import-waveform-0").unwrap();
        assert!(w > 200. && h >= 40.);
        let clock = |rt: &Runtime<App>| {
            rt.elements().iter()
                .find(|e| e.key.as_deref() == Some("track-import-clock-0"))
                .unwrap().text.clone()
        };
        let before = clock(&rt);
        rt.pointer_down(x + w * 0.1, y + h * 0.5);
        rt.pointer_move(x + w * 0.95, y + h * 0.5);
        rt.frame(0.1);
        assert_ne!(before, clock(&rt));
        rt.pointer_up(x + w * 0.95, y + h * 0.5);
        rt.frame(0.1);
        assert_eq!(rt.state.catalog.as_ref().unwrap().1.local_ai(), None);
        review_mut(&mut rt.state).rows[0].as_mut().unwrap().bpm = TextEdit::new("120,5");
        let edited = review_mut(&mut rt.state).rows[0]
            .as_ref()
            .unwrap()
            .path
            .clone();
        organize(&mut rt);
        click(&mut rt, "track-import-confirm");
        wait_for(&mut rt, "track-import-show-destination");
        assert!(matches!(
            rt.state.track_import,
            Some(State::Complete {
                added: 6,
                skipped: 0,
                ..
            })
        ));
        click(&mut rt, "track-import-show-destination");
        assert_eq!(rt.state.active_tab, Tab::Music);
        assert!(rt.state.music.search(Tab::Music).query.text.is_empty());

        let tracks = &rt.state.catalog.as_ref().unwrap().0.music_tracks;
        assert_eq!(tracks.len(), paths.len());
        for row in 0..paths.len() {
            assert!(rt
                .find(&format!("music-track-actions-{row}-trigger"))
                .is_some());
        }
        let cancelled = false.into();
        for path in &paths {
            let track = tracks
                .iter()
                .find(|track| track.file_path.as_ref() == Some(path))
                .unwrap();
            assert!(!track.is_cortina, "{path:?}");
            if path.extension().unwrap() == "aif" {
                let tags = audio::track_tags(path);
                assert_eq!(tags.title.as_deref(), Some("Test AIFF"));
                assert_eq!(tags.artist.as_deref(), Some("Test Artist"));
            }
            if path == &edited {
                assert_eq!(track.bpm, Some(120.5));
            }
            let duration = audio::track_duration(path).unwrap_or_else(|| panic!("{path:?}"));
            assert!(
                duration.abs_diff(Duration::from_millis(1200)) < Duration::from_millis(150),
                "{path:?}: {duration:?}"
            );
            let cue = Duration::from_millis(600)..Duration::from_millis(900);
            let analysis = audio::analyze_track(path, false, Some(cue), &cancelled)
                .unwrap_or_else(|| panic!("Cannot seek/decode {path:?}"));
            assert!(
                analysis.envelope.iter().any(|window| window.peak() > 0.01),
                "{path:?}"
            );
        }
        rt.state.open_settings();
        rt.frame(0.3);
        click(&mut rt, "t-local-models");
        click(&mut rt, "local-models-enable");
        assert_eq!(rt.state.catalog.as_ref().unwrap().1.local_ai(), Some(true));
        click(&mut rt, "local-models-enable");
        assert_eq!(rt.state.catalog.as_ref().unwrap().1.local_ai(), Some(false));
    }

    #[test]
    fn import_buttons_accept_files_or_a_folder_and_copy_dropped_cortinas_directly() {
        let temp = tempfile::tempdir().unwrap();
        let database = temp.path().join("catalog.sqlite");
        fs::write(&database, include_bytes!("../tandalibredb.sqlite")).unwrap();
        let (catalog, mut settings) = catalog::open(&database).unwrap();
        settings.set_local_ai(false).unwrap();
        let library = temp.path().join("Music");
        let tango_source = library.join("Tangos");
        let cortina_destination = library.join("Cortinas");
        let cortina_source = temp.path().join("External");
        fs::create_dir_all(&tango_source).unwrap();
        fs::create_dir(&cortina_destination).unwrap();
        fs::create_dir(&cortina_source).unwrap();
        let selected = ["Tango.mp3", "Second.AAC"].map(|name| tango_source.join(name));
        for path in &selected {
            fs::write(path, []).unwrap();
        }
        fs::write(tango_source.join("Unselected.mp3"), []).unwrap();
        let mut audio = Vec::new();
        library::tests::write_click_track(&mut audio);
        fs::write(cortina_source.join("Cortina.wav"), &audio).unwrap();
        fs::write(cortina_destination.join("Cortina.wav"), "existing").unwrap();
        settings.set_music_directory(library).unwrap();
        let mut rt = rune::App::new(ui::spec())
            .init(move || App::new(Ok((catalog, settings))))
            .headless_runtime((640.0, 480.0), Env::default());
        rt.frame(0.3);

        for (tab, from_cortinas, destination) in [
            ("t-music", false, Destination::TangoOnly),
            ("t-cortinas", true, Destination::CortinasOnly),
        ] {
            click(&mut rt, tab);
            click(&mut rt, "music-import-tracks");
            click(&mut rt, "track-import-source-files");
            assert_eq!(rt.file_dialog().unwrap().0, rune::FileDialogKind::Open);
            rt.resolve_file_dialog_files(None).unwrap();
            wait_until(
                &mut rt,
                "source chooser after cancellation",
                |rt| matches!(rt.state.track_import, Some(State::ChooseSource(cortinas)) if cortinas == from_cortinas),
            );
            click(&mut rt, "track-import-source-files");
            rt.resolve_file_dialog_files(Some(selected.to_vec()))
                .unwrap();
            classify_without_models(&mut rt);
            let review = review_mut(&mut rt.state);
            assert!(review.destination == destination);
            let paths: Vec<_> = review.rows.iter().flatten().map(|row| &row.path).collect();
            assert_eq!(paths.len(), selected.len());
            for path in &selected {
                assert!(paths.contains(&&path.canonicalize().unwrap()));
            }
            click(&mut rt, "track-import-dialog/header/close");
        }

        click(&mut rt, "t-music");
        click(&mut rt, "music-import-tracks");
        click(&mut rt, "track-import-source-folder");
        assert_eq!(rt.file_dialog().unwrap().0, rune::FileDialogKind::Folder);
        rt.resolve_file_dialog(None).unwrap();
        wait_until(&mut rt, "source chooser after cancellation", |rt| {
            matches!(rt.state.track_import, Some(State::ChooseSource(false)))
        });
        click(&mut rt, "track-import-source-folder");
        rt.resolve_file_dialog(Some(tango_source)).unwrap();
        classify_without_models(&mut rt);
        assert!(review_mut(&mut rt.state).destination == Destination::TangoOnly);
        click(&mut rt, "track-import-dialog/header/close");

        click(&mut rt, "t-cortinas");
        click(&mut rt, "music-import-tracks");
        let drop_point = rt.find("track-import-drop-zone").unwrap();
        rt.drop_files(vec![cortina_source], Some(drop_point));
        wait_for(&mut rt, "track-import-copy");
        click(&mut rt, "track-import-copy");
        rt.resolve_file_dialog(Some(cortina_destination.clone()))
            .unwrap();
        classify_without_models(&mut rt);
        assert!(review_mut(&mut rt.state).destination == Destination::CortinasOnly);
        organize(&mut rt);
        click(&mut rt, "track-import-confirm");
        wait_until(&mut rt, "name conflict", |rt| {
            matches!(&rt.state.track_import, Some(State::Review(review)) if review.error.is_some())
        });
        assert_eq!(fs::read_dir(&cortina_destination).unwrap().count(), 1);
        assert_eq!(fs::read(cortina_destination.join("Cortina.wav")).unwrap(), b"existing");
        fs::rename(cortina_destination.join("Cortina.wav"),cortina_destination.join("Existing.wav")).unwrap();
        click(&mut rt, "track-import-confirm");
        wait_until(&mut rt, "completed import", |rt| {
            matches!(rt.state.track_import, Some(State::Complete { .. }))
        });

        let destination = cortina_destination.canonicalize().unwrap();
        let copied = destination.join("Cortina.wav");
        assert_eq!(fs::read(&copied).unwrap(), audio);
        assert_eq!(
            fs::read_to_string(destination.join("Existing.wav")).unwrap(),
            "existing"
        );
        assert_eq!(fs::read_dir(&destination).unwrap().count(), 2);
        let tracks = &rt.state.catalog.as_ref().unwrap().0.music_tracks;
        let track = tracks
            .iter()
            .find(|track| track.file_path.as_deref() == Some(copied.as_path()))
            .unwrap();
        assert!(track.is_cortina);
        assert!((track.bpm.unwrap() - 120.0).abs() < 1.0);
    }

    #[test]
    fn prefers_unnumbered_artist_folders_and_reuses_the_selected_artist_folder() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let variant = root.join("jose-basso");
        let exact = root.join("José BASSO");
        fs::create_dir(root.join("José BASSO (1)")).unwrap();
        fs::create_dir(&variant).unwrap();
        assert_eq!(import_folder(root, "José BASSO").unwrap(), variant);
        fs::create_dir(&exact).unwrap();
        assert_eq!(import_folder(root, "José BASSO").unwrap(), exact);

        let source = root.join("Source.mp3");
        fs::write(&source, "audio").unwrap();
        let copied = copy_track(
            &source,
            "Title",
            &variant,
            Path::new("José BASSO/Tango"),
            &HashMap::new(),
        )
        .unwrap();
        assert_eq!(copied.to_path_buf(), variant.join("Tango/Title.mp3"));
        assert!(!variant.join("José BASSO").exists());
    }

    #[test]
    fn copies_external_files_on_confirmation_and_rolls_back_if_a_source_is_missing() {
        let dir = tempfile::tempdir().unwrap();
        let database = dir.path().join("catalog.sqlite");
        fs::write(&database, include_bytes!("../tandalibredb.sqlite")).unwrap();
        let (catalog, mut settings) = catalog::open(&database).unwrap();
        settings.set_local_ai(false).unwrap();
        let library = dir.path().join("Music");
        let destination = library.join("Imports");
        fs::create_dir(&library).unwrap();
        settings.set_music_directory(library.clone()).unwrap();
        let inside = library.join("Inside.mp3");
        let first = dir.path().join("01 - External_(live).mp3");
        let second = dir
            .path()
            .join("02_Second_(live (remaster))_take_(2024).AAC");
        let removed = dir.path().join("Removed.mp3");
        let track_folder = destination.join("jose-basso (1)/tan-go");
        let collision = track_folder.join(first.file_name().unwrap());
        let copied = track_folder.join("01 - External_(live) - 2.mp3");
        for (path, bytes) in [
            (&inside, "inside"),
            (&first, "source"),
            (&second, "second"),
            (&removed, "removed"),
        ] {
            fs::write(path, bytes).unwrap();
        }
        let mut rt = rune::App::new(ui::spec())
            .init(move || App::new(Ok((catalog, settings))))
            .headless_runtime((640.0, 480.0), Env::default());
        rt.frame(0.3);
        rt.drop_files(
            vec![
                inside.clone(),
                first.clone(),
                second.clone(),
                removed.clone(),
            ],
            Some((320.0, 200.0)),
        );
        wait_for(&mut rt, "track-import-copy");
        click(&mut rt, "track-import-copy");
        let (kind, options) = rt.file_dialog().unwrap();
        assert_eq!(kind, rune::FileDialogKind::Folder);
        assert_eq!(options.directory, Some(library.canonicalize().unwrap()));
        rt.resolve_file_dialog(None).unwrap();
        wait_for(&mut rt, "track-import-copy");
        click(&mut rt, "track-import-copy");
        rt.resolve_file_dialog(Some(dir.path().to_owned())).unwrap();
        wait_for(&mut rt, "track-import-copy");
        assert!(matches!(
            rt.state.track_import,
            Some(State::Outside(_, Some(_)))
        ));
        click(&mut rt, "track-import-copy");
        rt.resolve_file_dialog(Some(library.clone())).unwrap();
        classify_without_models(&mut rt);

        review_mut(&mut rt.state).rows[3] = None;
        organize(&mut rt);
        click(&mut rt, "track-import-change-folder");
        let (kind, options) = rt.file_dialog().unwrap();
        assert_eq!(kind, rune::FileDialogKind::Folder);
        assert_eq!(options.directory, Some(library.canonicalize().unwrap()));
        rt.resolve_file_dialog(None).unwrap();
        wait_for(&mut rt, "track-import-change-folder");
        assert_eq!(
            review_mut(&mut rt.state).copy_to,
            Some(library.canonicalize().unwrap())
        );

        click(&mut rt, "track-import-change-folder");
        rt.resolve_file_dialog(Some(dir.path().to_owned())).unwrap();
        wait_for(&mut rt, "track-import-change-folder");
        let review = review_mut(&mut rt.state);
        assert!(review.error.is_some());
        assert_eq!(review.copy_to, Some(library.canonicalize().unwrap()));

        click(&mut rt, "track-import-change-folder");
        fs::create_dir_all(&track_folder).unwrap();
        fs::create_dir(destination.join("José BASSO (2)")).unwrap();
        fs::write(&collision, "untouched").unwrap();
        rt.resolve_file_dialog(Some(destination.clone())).unwrap();
        wait_for(&mut rt, "track-import-confirm");
        let review = review_mut(&mut rt.state);
        assert!(review.error.is_none());
        assert_eq!(review.copy_to, Some(destination.canonicalize().unwrap()));
        assert!(review.rows[3].is_none());
        let orchestra = review.choices[Field::Orchestra as usize]
            .iter()
            .position(|choice| choice.name == "José BASSO")
            .unwrap();
        for row in review.rows.iter_mut().flatten() {
            row.credits[Field::Orchestra as usize] = Some(orchestra);
        }
        assert!(!copied.exists());

        fs::remove_file(&second).unwrap();
        click(&mut rt, "track-import-confirm");
        wait_until(
            &mut rt,
            "copy error",
            |rt| matches!(&rt.state.track_import, Some(State::Review(review)) if review.error.is_some()),
        );
        assert!(!copied.exists());
        assert!(rt.state.catalog.as_ref().unwrap().0.music_tracks.is_empty());

        fs::write(&second, "second").unwrap();
        click(&mut rt, "track-import-confirm");
        wait_until(&mut rt, "completed import", |rt| {
            matches!(rt.state.track_import, Some(State::Complete { .. }))
        });
        assert_eq!(fs::read_to_string(&first).unwrap(), "source");
        assert_eq!(fs::read_to_string(&collision).unwrap(), "untouched");
        assert_eq!(fs::read_to_string(&copied).unwrap(), "source");
        assert!(!destination.join("José BASSO").exists());
        assert!(!destination.join("José BASSO (2)/Tango").exists());
        assert!(!destination.join("jose-basso (1)/Tango").exists());
        assert!(!library.join("External.mp3").exists());
        assert!(!track_folder.join("Inside.mp3").exists());
        assert!(!track_folder.join("Removed.mp3").exists());
        let tracks = &rt.state.catalog.as_ref().unwrap().0.music_tracks;
        assert_eq!(tracks.len(), 3);
        for path in [
            inside,
            copied,
            track_folder.join(second.file_name().unwrap()),
        ] {
            assert!(tracks
                .iter()
                .any(|track| track.file_path == Some(path.canonicalize().unwrap())));
        }
    }

    #[test]
    fn imports_a_mixed_drop_from_explore_and_saves_new_credits_for_the_batch() {
        let temp = tempfile::tempdir().unwrap();
        let database = temp.path().join("catalog.sqlite");
        fs::write(&database, include_bytes!("../tandalibredb.sqlite")).unwrap();
        let music = temp.path().join("Music");
        let album = music.join("Vals/D’Arienzo Collection");
        fs::create_dir_all(&album).unwrap();
        let inside = album.join("01 - La cumparsita.mp3");
        let outside = temp.path().join("9 de_julio_(live).flac");
        for path in [&inside, &album.join("cover.png"), &outside] {
            fs::write(path, []).unwrap();
        }
        let (catalog, settings) = catalog::open(&database).unwrap();
        settings.set_local_ai(false).unwrap();
        assert!(settings.music_directory().is_none());
        let mut rt = rune::App::new(ui::spec())
            .init(move || App::new(Ok((catalog, settings))))
            .headless_runtime((640.0, 480.0), Env::default());
        rt.frame(0.3);

        rt.drop_files(
            vec![music.clone(), inside.clone(), outside.clone()],
            Some((320.0, 200.0)),
        );
        wait_for(&mut rt, "track-import-settings");
        click(&mut rt, "track-import-settings");
        rt.state
            .catalog
            .as_mut()
            .unwrap()
            .1
            .set_music_directory(music)
            .unwrap();
        rt.key(KeyEvent {
            key: Key::Escape,
            mods: Mods::default(),
        });
        wait_for(&mut rt, "track-import-continue");
        assert!(rt.find("track-import-inside-only").is_some());
        assert!(rt.find("track-import-confirm").is_none());
        click(&mut rt, "track-import-continue");
        classify_without_models(&mut rt);
        let Some(State::Review(review)) = &rt.state.track_import else {
            panic!("Expected a review");
        };
        let rows: Vec<_> = review.rows.iter().flatten().collect();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].title.text, "La Cumparsita");
        assert_eq!(rows[1].title.text, "9 de julio");
        let [Some(kind), Some(orchestra), None] = [Field::Type, Field::Orchestra, Field::Singer]
            .map(|field| review.credit(rows[0], field))
        else {
            panic!("Expected type and orchestra suggestions");
        };
        assert_eq!(review.choices[Field::Type as usize][kind].name, "Tango");
        assert_eq!(
            review.choices[Field::Orchestra as usize][orchestra].id,
            Some(7)
        );
        assert!(rt.state.catalog.as_ref().unwrap().0.music_tracks.is_empty());

        // Adding a ranked orchestra must preserve the other row's modern credit.
        let review = review_mut(&mut rt.state);
        let field = Field::Orchestra as usize;
        let modern = review.choices[field]
            .iter()
            .position(|choice| choice.name == "Bandonegro")
            .unwrap();
        review.rows[1].as_mut().unwrap().credits[field] = Some(modern);
        review.new_name = Some(NewName {
            field: Field::Orchestra,
            input: TextEdit::new("Nouvel orchestre"),
            row: Some(0),
        });
        add_name(&mut rt.state);
        let review = review_mut(&mut rt.state);
        let credit = |i: usize| review.rows[i].as_ref().unwrap().credits[field].unwrap();
        assert!(credit(0) < credit(1));
        assert_eq!(review.choices[field][credit(1)].name, "Bandonegro");

        click(&mut rt, "track-import-select-all");
        review_mut(&mut rt.state).assign_voice(false);
        rt.frame(0.3);
        for (field, name) in [
            ("track-import-orchestra", "Orchestre du test"),
            ("track-import-singer", "Voix du test"),
        ] {
            click(&mut rt, &format!("{field}-trigger"));
            click(&mut rt, &format!("{field}-option-1"));
            click(&mut rt, "track-import-new-name-input");
            rt.key(KeyEvent {
                key: Key::Text(name.into()),
                mods: Mods::default(),
            });
            rt.frame(0.3);
            click(&mut rt, "track-import-add-name");
        }
        let db = catalog::connect(&database).unwrap();
        let ranking = || {
            db.query_row(
                "SELECT ranking FROM orchestras WHERE name = 'Orchestre du test'",
                [],
                |row| row.get::<_, i64>(0),
            )
        };
        assert!(matches!(
            ranking(),
            Err(rusqlite::Error::QueryReturnedNoRows)
        ));
        organize(&mut rt);
        click(&mut rt, "track-import-confirm");
        wait_until(&mut rt, "completed import", |rt| {
            matches!(rt.state.track_import, Some(State::Complete { .. }))
        });
        assert_eq!(ranking().unwrap(), 4);
        let (catalog, settings) = rt.state.catalog.as_mut().unwrap();
        assert!(settings.playlists().unwrap().items.is_empty());
        assert_eq!(catalog.music_tracks.len(), 2);
        for track in &catalog.music_tracks {
            assert_eq!(track.singers, ["Voix du test"]);
            assert!(track.file_path.as_ref().unwrap().is_file());
            assert!(!track.is_cortina);
        }
        let outside = outside.canonicalize().unwrap();
        assert!(catalog.music_tracks.iter().any(|track| {
            track.file_path.as_ref() == Some(&outside) && track.title == "9 de julio"
        }));

        click(&mut rt, "track-import-dialog/header/close");
        assert!(rt.state.track_import.is_none());
        rt.drop_files(vec![inside], Some((320.0, 200.0)));
        classify_without_models(&mut rt);
        organize(&mut rt);
        click(&mut rt, "track-import-confirm");
        let Some(State::Review(review)) = &rt.state.track_import else {
            panic!("Expected duplicate review");
        };
        assert!(review.rows[0].as_ref().unwrap().existing.is_some());
        assert_eq!(rt.state.catalog.as_ref().unwrap().0.music_tracks.len(), 2);
    }

    #[test]
    fn changing_import_style_updates_only_suggested_bpm() {
        let temp = tempfile::tempdir().unwrap();
        let database = temp.path().join("catalog.sqlite");
        fs::write(&database, catalog::SHIPPED_DATABASE).unwrap();
        let (_, settings) = catalog::open(&database).unwrap();
        let path = temp.path().join("Test.mp3");
        fs::write(&path, "audio").unwrap();
        let files = discover(temp.path(), &[path], false).unwrap();
        let mut review = Review::load(&settings.db, files, None).unwrap();
        review.rows[0].as_mut().unwrap().tagged_bpm = Some(225.0);
        review.finish_analysis();
        let vals = review.choices[Field::Type as usize]
            .iter()
            .position(|choice| choice.name == "Vals")
            .unwrap();
        review.assign_one(0, Field::Type, Some(vals));
        assert_eq!(review.rows[0].as_ref().unwrap().bpm.text, "75");
        review.rows[0].as_mut().unwrap().bpm = TextEdit::new("78");
        review.assign_one(0, Field::Type, review.default_type);
        assert_eq!(review.rows[0].as_ref().unwrap().bpm.text, "78");
    }

    #[test]
    fn reviews_unresolved_analysis_and_saves_only_manual_tags_and_rating() {
        let temp = tempfile::tempdir().unwrap();
        let database = temp.path().join("catalog.sqlite");
        fs::write(&database, catalog::SHIPPED_DATABASE).unwrap();
        let (catalog, settings) = catalog::open(&database).unwrap();
        let paths = ["Test A.wav", "Test B.wav", "Test C (Instrumental).wav"]
            .map(|name| temp.path().join(name));
        for path in &paths {
            fs::write(path, []).unwrap();
        }
        let files = Files {
            staged: Vec::new(),
            directory: temp.path().into(),
            paths: paths
                .iter()
                .map(|path| (path.clone(), audio::track_tags(path)))
                .collect(),
            unreadable: 0,
            from_cortinas: false,
            target: None,
        };
        let mut review = Review::load(&settings.db, files, None).unwrap();
        let requests: Vec<_> = review.analysis_requests().collect();
        review.apply_analysis(
            0,
            &requests[0].1,
            models::MusicAnalysis {
                kind: Some(library::OTHER_TYPE.into()),
                instrumental: Some(false),
                ..Default::default()
            },
        );
        review.apply_analysis(1, &requests[1].1, models::MusicAnalysis::default());
        assert!(review.needs_review(review.rows[1].as_ref().unwrap(), Language::French));
        assert!(review.validate(&settings.db, Language::French).unwrap_err().contains("Chanté"));
        let row = review.rows[1].as_mut().unwrap();
        assert!(row.voice().is_none());
        row.set_credit(Field::Singer, Some(0));
        row.set_credit(Field::Singer, None);
        assert_eq!(row.voice(), Some(false));
        row.set_credit(Field::Singer, Some(0));
        row.selected = true;
        review.assign(Field::Type, review.default_type);
        review.assign_voice(true);
        assert!(review.rows[1].as_ref().unwrap().singers().next().is_none());
        review.apply_analysis(
            2,
            &requests[2].1,
            models::MusicAnalysis {
                kind: Some("Vals".into()),
                instrumental: Some(false),
                ..Default::default()
            },
        );
        review.finish_analysis();
        assert!(review.rows[2].as_ref().unwrap().is_instrumental());
        let mut rt = rune::App::new(ui::spec())
            .init(move || {
                let mut app = App::new(Ok((catalog, settings)));
                app.track_import = Some(State::Review(review));
                app
            })
            .headless_runtime((1100.0, 900.0), Env::default());
        rt.frame(0.3);
        assert!(rt.find("track-import-tag-0-medium tempo").is_none());
        assert!(rt.elements().iter().any(|element| {
            element.text.as_deref().is_some_and(|text| {
                text.starts_with("Test A.wav → Test A -") && text.ends_with(".wav")
            })
        }));
        assert!(!review_mut(&mut rt.state).rows[0].as_ref().unwrap().rename);
        click(&mut rt, "track-import-rating-0/star-4");
        assert_eq!(
            review_mut(&mut rt.state).rows[0].as_ref().unwrap().rating,
            Some(4)
        );
        click(&mut rt, "track-import-rating-0/star-4");
        assert_eq!(
            review_mut(&mut rt.state).rows[0].as_ref().unwrap().rating,
            None
        );
        click(&mut rt, "track-import-rating-0/star-3");

        let tag = "poor sound quality";
        let option = review_mut(&mut rt.state)
            .tags
            .iter()
            .position(|(_, name)| name == tag)
            .unwrap();
        click(&mut rt, "track-import-row-tags-0-trigger");
        rt.key(KeyEvent {
            key: Key::Text(tag.into()),
            mods: Mods::default(),
        });
        rt.frame(0.3);
        click(&mut rt, &format!("track-import-row-tags-0-option-{option}"));
        click(&mut rt, "track-import-next");
        click(&mut rt, "track-import-confirm");
        wait_until(&mut rt, "completed import", |rt| {
            matches!(rt.state.track_import, Some(State::Complete { .. }))
        });
        let catalog = &rt.state.catalog.as_ref().unwrap().0;
        let track = catalog
            .music_tracks
            .iter()
            .find(|track| track.file_path.as_ref() == Some(&paths[0]))
            .expect("Other remains in the music library");
        assert_eq!(track.track_type, library::OTHER_TYPE);
        assert!(!track.is_instrumental());
        assert!(track.singers.is_empty());
        assert_eq!(track.tags, ["poor sound quality"]);
        assert_eq!(track.rating, Some(3));
    }

    #[test]
    fn imports_filename_credits_and_keeps_instrumentals_without_a_singer() {
        let temp = tempfile::tempdir().unwrap();
        let database = temp.path().join("catalog.sqlite");
        fs::write(&database, include_bytes!("../tandalibredb.sqlite")).unwrap();
        let (_, mut settings) = catalog::open(&database).unwrap();
        let paths = [
            "D’Arienzo CON Fiorentíno - Vals.mp3",
            "Biagi_Milonga_Fiorentíno_(INSTRUMENTAL).flac",
            "Piste sans indications.mp3",
            "Biagi - Adoración (1951-10-04).mp3",
        ]
        .map(|name| temp.path().join(name));
        for path in &paths {
            fs::write(path, []).unwrap();
        }
        let library = temp.path().join("Music");
        fs::create_dir(&library).unwrap();
        let files = discover(&library, &paths, false).unwrap();
        let mut review = Review::load(&settings.db, files, Some(library.clone())).unwrap();
        review.rows[2].as_mut().unwrap().title = TextEdit::new("Titre corrigé / prise 2");
        review.rows[2].as_mut().unwrap().rename = true;
        let instrumental = review.rows[1].as_mut().unwrap();
        assert_eq!(instrumental.instrumental_override, Some(true));
        instrumental.selected = true;
        let singer = review.choices[Field::Singer as usize]
            .iter()
            .position(|choice| choice.name == "Francisco Fiorentino")
            .unwrap();
        review.assign(Field::Singer, Some(singer));
        review.rows[2].as_mut().unwrap().selected = true;
        review.rows[1].as_mut().unwrap().selected = false;
        review.assign_voice(false);
        let orchestra = &mut review.choices[Field::Orchestra as usize];
        let custom = orchestra.len();
        orchestra.push(Choice {
            id: None,
            name: "Orchestre / invité".into(),
        });
        review.assign(Field::Orchestra, Some(custom));
        let Saved {
            catalog,
            added,
            skipped,
            playlist,
            ..
        } = review.save(&mut settings.db, Language::French).unwrap();
        assert!(playlist.is_none());
        assert_eq!((added, skipped), (4, 0));
        let library = library.canonicalize().unwrap();
        let folders = [
            "Juan D'ARIENZO/Vals",
            "Rodolfo BIAGI/Milonga",
            "Orchestre _ invité/Tango",
            "Rodolfo BIAGI/Vals",
        ];
        let names = [
            "D’Arienzo CON Fiorentíno - Vals.mp3",
            "Biagi_Milonga_Fiorentíno_(INSTRUMENTAL).flac",
            "Titre corrigé - prise 2 - Orchestre - invité - Tango - Inconnu - Inconnu.mp3",
            "Biagi - Adoración (1951-10-04).mp3",
        ];
        let tracks = std::array::from_fn::<_, 4, _>(|index| {
            let copied = library.join(folders[index]).join(names[index]);
            assert!(copied.is_file(), "Missing copy at {}", copied.display());
            catalog
                .music_tracks
                .iter()
                .find(|track| track.file_path.as_ref() == Some(&copied))
                .unwrap()
        });
        assert_eq!(tracks[0].primary, "Juan D'ARIENZO");
        assert_eq!(tracks[0].singers, ["Francisco Fiorentino"]);
        assert_eq!(tracks[0].track_type, "Vals");
        assert_eq!(tracks[1].primary, "Rodolfo BIAGI");
        assert!(tracks[1].singers.is_empty());
        assert!(tracks[1].is_instrumental());
        assert_eq!(tracks[1].track_type, "Milonga");
        assert_eq!(tracks[2].primary, "Orchestre / invité");
        assert_eq!(tracks[2].title, "Titre corrigé / prise 2");
        assert_eq!(tracks[2].track_type, "Tango");
        assert!(tracks[2].singers.is_empty());
        assert!(!tracks[2].is_instrumental());
        assert_eq!(tracks[3].primary, "Rodolfo BIAGI");
        assert_eq!(tracks[3].track_type, "Vals");
        assert_eq!(tracks[3].date, "1951-10-04");
        assert_eq!(tracks[3].singers.len(), 2);
        assert!(tracks[3]
            .singers
            .iter()
            .any(|singer| singer == "Carlos Heredia"));
        assert!(tracks[3]
            .singers
            .iter()
            .any(|singer| singer == "Hugo Duval"));
    }

    #[test]
    fn file_drops_preselect_and_update_the_target_card_or_playlist() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let database = root.join("catalog.sqlite");
        fs::write(&database, catalog::SHIPPED_DATABASE).unwrap();
        let (_, mut settings) = catalog::open(&database).unwrap();
        settings.set_local_ai(false).unwrap();
        settings.set_music_directory(root.clone()).unwrap();
        let seed = root.join("First.mp3");
        fs::write(&seed, "first").unwrap();
        let files = discover(&root, &[seed], false).unwrap();
        let mut review = Review::load(&settings.db, files, None).unwrap();
        review.destination = Destination::NewTango;
        review.playlist_name = TextEdit::new("Tangos");
        review.tanda_name = TextEdit::new("Test");
        review.rows[0].as_mut().unwrap().set_voice(true);
        review.rows[0].as_mut().unwrap().in_tanda = true;
        let saved = review.save(&mut settings.db, Language::French).unwrap();
        let tango = saved.playlist.unwrap();
        let tanda: i64 = settings.db.query_row(
            "SELECT id FROM tandas WHERE title = 'Test'", [], |row| row.get(0),
        ).unwrap();
        let cortina: i64 = settings.db.query_row(
            "INSERT INTO playlists (name, is_cortina) VALUES ('Cortinas', 1) RETURNING id",
            [], |row| row.get(0),
        ).unwrap();
        let mut rt = rune::App::new(ui::spec())
            .init(move || App::new(Ok((saved.catalog, settings))))
            .headless_runtime((1280.0, 900.0), Env::default());
        rt.frame(0.3);
        for (tab, key, playlist, file) in [
            ("t-tandas", format!("tanda-{tanda}/tanda-details"), None, "Second.mp3"),
            ("t-tandas", format!("tanda-{tanda}/tanda-details"), None, "Second.mp3"),
            ("t-music", format!("music-playlist-root-{tango}/select-playlist"), Some(tango), "Second.mp3"),
            ("t-cortinas", format!("music-playlist-root-{cortina}/select-playlist"), Some(cortina), "Break.mp3"),
        ] {
            if tab != "t-tandas" || rt.state.active_tab != Tab::Tandas {
                click(&mut rt, tab);
            }
            wait_for(&mut rt, &key);
            let path = root.join(file);
            fs::write(&path, file).unwrap();
            let point = rt.find(&key).unwrap();
            rt.drop_files(vec![path], Some(point));
            classify_without_models(&mut rt);
            let review = review_mut(&mut rt.state);
            assert_eq!(review.playlist_id, playlist);
            assert_eq!(review.destination.is_cortina(), playlist == Some(cortina));
            assert_eq!(review.rows[0].as_ref().unwrap().in_tanda, playlist.is_none());
            organize(&mut rt);
            click(&mut rt, "track-import-confirm");
            wait_for(&mut rt, "track-import-show-destination");
            if matches!(rt.state.track_import, Some(State::Complete { updated_tanda: Some(_), .. })) {
                click(&mut rt, "track-import-show-destination");
                assert_eq!(rt.state.active_tab, Tab::Tandas);
                assert_eq!(rt.state.commands.tanda, Some(tanda));
            } else {
                click(&mut rt, "track-import-dialog/header/close");
            }
        }
        for (tab, playlist, offset, file) in [
            ("t-tandas", None, 7.0, "Middle.mp3"),
            ("t-music", Some(tango), -7.0, "Middle.mp3"),
            ("t-cortinas", Some(cortina), -7.0, "Intro.mp3"),
        ] {
            click(&mut rt, tab);
            let key = if let Some(id) = playlist {
                click(&mut rt, &format!("music-playlist-root-{id}/select-playlist"));
                let lists = rt.state.catalog.as_mut().unwrap().1.playlists().unwrap().items;
                let list = lists.iter().find(|p| p.id == id).unwrap();
                format!("music-playlist-track-{}/track-description", list.tracks.last().unwrap().id)
            } else {
                format!("tanda-{tanda}/tanda-track-0")
            };
            wait_for(&mut rt, &key);
            let (x, y) = rt.find(&key).unwrap();
            let path = root.join(file);
            fs::write(&path, file).unwrap();
            rt.drag_files(vec![path.clone()], Some((x, y - offset)));
            wait_for(&mut rt, "import-insertion");
            rt.drag_files_to(Some((x, y + offset)));
            rt.frame(0.3);
            let (_, line) = rt.find("import-insertion").unwrap();
            assert_eq!(line > y, offset > 0.0);
            rt.drop_files(vec![path], Some((x, y + offset)));
            classify_without_models(&mut rt);
            let review = review_mut(&mut rt.state);
            assert_eq!(review.playlist_id, playlist);
            assert_eq!(review.insertion.unwrap().1, offset > 0.0);
            organize(&mut rt);
            click(&mut rt, "track-import-confirm");
            wait_for(&mut rt, "track-import-show-destination");
            click(&mut rt, "track-import-dialog/header/close");
        }
        let settings = &mut rt.state.catalog.as_mut().unwrap().1;
        let lists = settings.playlists().unwrap().items;
        let tangos = &lists.iter().find(|p| p.id == tango).unwrap().tracks;
        assert_eq!(tangos.len(), 3);
        let cortinas = &lists.iter().find(|p| p.id == cortina).unwrap().tracks;
        assert_eq!(cortinas.len(), 2);
        let title = |id| settings.db.query_row("SELECT title FROM tracks WHERE id = ?1", [id], |r| r.get::<_, String>(0)).unwrap();
        assert_eq!(title(cortinas[0].track), "Intro");
        assert_eq!(title(tangos[1].track), "Middle");
        let tracks = settings.db.prepare("SELECT track_id FROM tanda_tracks WHERE tanda_id = ?1 ORDER BY position")
            .unwrap().query_map([tanda], |row| row.get::<_, i64>(0)).unwrap()
            .collect::<Result<Vec<_>, _>>().unwrap();
        assert_eq!(tracks, [tangos[0].track, tangos[1].track, tangos[2].track]);
    }

    #[test]
    fn all_destinations_enforce_the_selected_category() {
        let temp = tempfile::tempdir().unwrap();
        let database = temp.path().join("catalog.sqlite");
        fs::write(&database, include_bytes!("../tandalibredb.sqlite")).unwrap();
        let (catalog, mut settings) = catalog::open(&database).unwrap();
        settings.set_local_ai(false).unwrap();
        settings
            .set_music_directory(temp.path().to_owned())
            .unwrap();
        let default_name: String = settings
            .db
            .query_row("SELECT date('now', 'localtime')", [], |row| row.get(0))
            .map(|date: String| format!("import-{date}"))
            .unwrap();
        let mut rt = rune::App::new(ui::spec())
            .init(move || App::new(Ok((catalog, settings))))
            .headless_runtime((640.0, 480.0), Env::default());
        rt.frame(0.3);

        for (file, from_cortinas, destination) in [
            ("Tango", false, Destination::NewTango),
            ("Vals", false, Destination::NewCortinas),
            ("Tango añadido", true, Destination::ExistingTango),
            ("Vals añadido", true, Destination::ExistingCortinas),
            ("Cortina sin lista", true, Destination::CortinasOnly),
            ("Tango sin lista", true, Destination::TangoOnly),
        ] {
            if from_cortinas && rt.state.active_tab != Tab::Cortinas {
                click(&mut rt, "t-cortinas");
            }
            let path = temp.path().join(format!("{file}.mp3"));
            if !path.exists() {
                fs::write(&path, []).unwrap();
            }
            rt.drop_files(vec![path], Some((320.0, 200.0)));
            wait_for(&mut rt, "track-import-section-trigger");
            assert!(
                matches!(&rt.state.track_import, Some(State::OfferModels(files, _)) if files.from_cortinas == from_cortinas)
            );
            if from_cortinas != destination.is_cortina() {
                click(&mut rt, "track-import-section-trigger");
                click(
                    &mut rt,
                    if destination.is_cortina() {
                        "option1"
                    } else {
                        "option0"
                    },
                );
            }
            classify_without_models(&mut rt);
            organize(&mut rt);
            wait_for(&mut rt, "track-import-destination-trigger");
            assert_eq!(
                review_mut(&mut rt.state).destination.is_cortina(),
                destination.is_cortina()
            );
            click(&mut rt, "track-import-destination-trigger");
            let option = Destination::ALL
                .iter()
                .filter(|value| value.is_cortina() == destination.is_cortina())
                .position(|&value| value == destination)
                .unwrap();
            click(&mut rt, &format!("option{option}"));
            assert!(review_mut(&mut rt.state).destination == destination);
            if destination.creates_playlist() {
                assert_eq!(review_mut(&mut rt.state).playlist_name.text, default_name);
                click(&mut rt, "track-import-playlist-name");
                rt.key(KeyEvent {
                    key: Key::End,
                    mods: Mods::default(),
                });
                rt.key(KeyEvent {
                    key: Key::Text(" - test".into()),
                    mods: Mods::default(),
                });
                rt.frame(0.3);
                assert_eq!(
                    review_mut(&mut rt.state).playlist_name.text,
                    format!("{default_name} - test")
                );
            }
            if destination.uses_existing_playlist() {
                assert_eq!(review_mut(&mut rt.state).playlist_choices().len(), 1);
                click(&mut rt, "track-import-confirm");
                assert!(matches!(rt.state.track_import, Some(State::Review(_))));
                click(&mut rt, "track-import-existing-playlist-trigger");
                click(&mut rt, "option0");
            }
            click(&mut rt, "track-import-confirm");
            wait_until(&mut rt, "completed import", |rt| {
                matches!(rt.state.track_import, Some(State::Complete { .. }))
            });
            click(&mut rt, "track-import-show-destination");
            assert_eq!(
                rt.state.active_tab,
                if destination.is_cortina() {
                    Tab::Cortinas
                } else {
                    Tab::Music
                },
            );
        }

        let (catalog, settings) = rt.state.catalog.as_mut().unwrap();
        let playlists = settings.playlists().unwrap().items;
        assert_eq!(playlists.len(), 2);
        for (title, is_cortina) in [("Cortina sin lista", true), ("Tango sin lista", false)] {
            let standalone = catalog
                .music_tracks
                .iter()
                .find(|track| track.title == title)
                .unwrap();
            assert_eq!(standalone.is_cortina, is_cortina);
        }
        for (playlist, is_cortina, titles) in [
            (&playlists[0], false, ["Tango", "Tango añadido"]),
            (&playlists[1], true, ["Vals", "Vals añadido"]),
        ] {
            assert_eq!(playlist.name, format!("{default_name} - test"));
            assert_eq!(playlist.is_cortina, is_cortina);
            assert_eq!(playlist.tracks.len(), titles.len());
            for (entry, title) in playlist.tracks.iter().zip(titles) {
                let track = catalog
                    .music_tracks
                    .iter()
                    .find(|t| t.id == entry.track)
                    .unwrap();
                assert_eq!(track.title, title);
                assert_eq!(track.is_cortina, is_cortina);
                assert_eq!(track.track_type, if is_cortina { "Other" } else { "Tango" });
            }
        }
    }

    #[test]
    fn renames_without_overwriting_and_saves_playlist_and_tanda_together() {
        let temp = tempfile::tempdir().unwrap();
        let database = temp.path().join("catalog.sqlite");
        fs::write(&database, catalog::SHIPPED_DATABASE).unwrap();
        let (_, mut settings) = catalog::open(&database).unwrap();
        let first = temp.path().join("A.mp3");
        let second = temp.path().join("B.mp3");
        let collision = temp.path().join("A - Inconnu - Tango - Instru - 1940.mp3");
        let renamed = temp
            .path()
            .join("A - Inconnu - Tango - Instru - 1940 - 2.mp3");
        fs::write(&first, "first").unwrap();
        fs::write(&second, "second").unwrap();
        fs::write(&collision, "existing").unwrap();
        let files = discover(temp.path(), &[first.clone(), second.clone()], false).unwrap();
        let mut review = Review::load(&settings.db, files, None).unwrap();
        review.destination = Destination::NewTango;
        review.playlist_name = TextEdit::new("Les deux morceaux");
        review.tanda_name = TextEdit::new("Tanda importée");
        review.rows[1].as_mut().unwrap().set_voice(false);
        let row = review.rows[0].as_mut().unwrap();
        assert!(!row.rename);
        row.rename = true;
        row.in_tanda = true;
        row.instrumental_override = Some(true);
        row.date = TextEdit::new("1940");
        row.bpm = TextEdit::new("120");
        row.genre = Some(TextEdit::new("Moyen · Instrumental"));
        row.rating = Some(5);

        fs::remove_file(&second).unwrap();
        assert!(review.save(&mut settings.db, Language::French).is_err());
        assert_eq!(fs::read_to_string(&first).unwrap(), "first");
        assert!(!renamed.exists());
        fs::write(&second, "second").unwrap();
        let saved = review.save(&mut settings.db, Language::French).unwrap();
        assert!(saved.tanda);
        assert_eq!(saved.added, 2);
        assert_eq!(fs::read_to_string(&collision).unwrap(), "existing");
        assert_eq!(fs::read_to_string(&renamed).unwrap(), "first");
        assert!(!first.exists());
        assert!(second.exists());
        let matches: (String, u8, String) = settings
            .db
            .query_row(
                "SELECT tracks.genre, tracks.rating, tracks.file_path
             FROM tandas JOIN tanda_tracks ON tanda_id = tandas.id
             JOIN tracks ON tracks.id = track_id WHERE tandas.title = 'Tanda importée'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!(matches.0, "Moyen · Instrumental");
        assert_eq!(matches.1, 5);
        assert_eq!(Path::new(&matches.2), renamed.canonicalize().unwrap());
        let playlists = settings.playlists().unwrap().items;
        assert_eq!(playlists.len(), 1);
        assert_eq!(playlists[0].tracks.len(), 2);
    }

    #[test]
    fn copying_a_tango_to_cortinas_keeps_the_original_track() {
        let temp=tempfile::tempdir().unwrap();
        let base=temp.path().canonicalize().unwrap();
        let db=base.join("test.sqlite");
        catalog::seed_user_tracks(&db,&[]).unwrap();
        let (_,mut settings)=catalog::open(&db).unwrap();
        let root=base.join("Breaks");
        fs::create_dir(&root).unwrap();
        settings.write("cortina_directory",root.to_str().unwrap()).unwrap();
        let path=base.join("Interlude.mp3");
        fs::write(&path,b"recording").unwrap();
        library::scan(&db,&base,Language::English).unwrap();
        let files=discover(&base,&[path.clone()],true).unwrap();
        let mut review=Review::load(&settings.db,files,None).unwrap();
        review.destination=Destination::CortinasOnly;
        review.rows[0].as_mut().unwrap().rename=true;
        review.save(&mut settings.db,Language::English).unwrap();
        review.save(&mut settings.db,Language::English).unwrap();
        assert!(path.exists());
        assert!(root.join("Interlude.mp3").exists());
        assert_eq!(fs::read_dir(&root).unwrap().count(),1);
        let (catalog,_)=catalog::open(&db).unwrap();
        assert_eq!(catalog.music_tracks.len(),2);
        assert_eq!(catalog.music_tracks.iter().filter(|t|t.is_cortina).count(),1);
    }

    #[test]
    fn saves_detected_genre_when_switching_to_cortinas_after_analysis() {
        let temp = tempfile::tempdir().unwrap();
        let database = temp.path().join("catalog.sqlite");
        catalog::seed_user_tracks(&database, &[]).unwrap();
        let (_, mut settings) = catalog::open(&database).unwrap();
        let path = temp.path().join("Interlude.mp3");
        fs::write(&path, "audio").unwrap();
        let files = discover(temp.path(), &[path], false).unwrap();
        let mut review = Review::load(&settings.db, files, None).unwrap();
        let (_, request) = review.analysis_requests().next().unwrap();
        review.apply_analysis(
            0,
            &request,
            models::MusicAnalysis {
                genre: Some("Hip-hop".into()),
                instrumental: Some(false),
                ..Default::default()
            },
        );
        let row = review.rows[0].as_ref().unwrap();
        assert!(!review
            .suggest_genre(row, Language::French)
            .contains("Hip-hop"));
        review.destination = Destination::CortinasOnly;
        review.save(&mut settings.db, Language::French).unwrap();
        let genre: String = settings
            .db
            .query_row("SELECT genre FROM tracks WHERE is_cortina = 1", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(genre, "Hip-hop");
    }

    #[test]
    fn catalog_recording_wins_over_competing_metadata_and_model_results() {
        let temp = tempfile::tempdir().unwrap();
        let database = temp.path().join("catalog.sqlite");
        catalog::seed_user_tracks(&database, &[]).unwrap();
        let (_, mut settings) = catalog::open(&database).unwrap();
        settings.db.execute_batch(
            "UPDATE builtin_tracks SET file_path = 'Reference test.mp3', title = 'Référence', date = '1940',
                 instrumental = 1, musical_type_id = (SELECT id FROM musical_types WHERE name = 'Milonga')
             WHERE id = 1;",
        ).unwrap();
        let path = temp.path().join("Reference test.mp3");
        fs::write(&path, include_bytes!("test_audio/tone.mp3")).unwrap();
        let files = Files {
            staged: Vec::new(),
            directory: temp.path().to_owned(),
            paths: vec![(
                path,
                TrackTags {
                    artist: Some("Aníbal Troilo".into()),
                    date: Some("1950".into()),
                    genre: Some("Tango".into()),
                    ..Default::default()
                },
            )],
            unreadable: 0,
            from_cortinas: false,
            target: None,
        };
        let mut review = Review::load(&settings.db, files, None).unwrap();
        let (_, request) = review.analysis_requests().next().unwrap();
        review.apply_analysis(
            0,
            &request,
            models::MusicAnalysis {
                kind: Some("Other".into()),
                instrumental: Some(false),
                female_voice: Some(true),
                ..Default::default()
            },
        );
        let row = review.rows[0].as_ref().unwrap();
        assert_eq!(review.type_name(row), "Milonga");
        assert_eq!(row.title.text, "Référence");
        assert_eq!(row.date.text, "1940");
        assert_eq!(row.voice(), Some(true));
        assert!(row.singers().next().is_none());
        assert_eq!(
            review.choices[Field::Orchestra as usize]
                [review.credit(row, Field::Orchestra).unwrap()]
            .id,
            Some(
                settings
                    .db
                    .query_row(
                        "SELECT primary_orchestra_id FROM builtin_tracks WHERE id = 1",
                        [],
                        |row| row.get::<_, i64>(0)
                    )
                    .unwrap()
            )
        );
        review.save(&mut settings.db, Language::French).unwrap();
        settings.db.execute_batch(
            "UPDATE tracks SET title = 'Incorrect', date = '1950',
                musical_type_id = (SELECT id FROM musical_types WHERE name = 'Tango')",
        ).unwrap();
        assert_eq!(library::guess_track_metadata(&database, Some(temp.path())).unwrap(), (1, 1));
        let restored: bool = settings.db.query_row(
            "SELECT t.title = b.title AND t.date = b.date AND t.musical_type_id = b.musical_type_id
                 AND t.primary_orchestra_id = b.primary_orchestra_id AND t.instrumental = 1
             FROM tracks t JOIN builtin_tracks b ON b.id = 1",
            [], |row| row.get(0),
        ).unwrap();
        assert!(restored);
        assert_eq!(library::guess_track_metadata(&database, Some(temp.path())).unwrap(), (0, 1));
    }

    #[test]
    fn troilo_import_uses_voice_to_disambiguate_catalog_dates_and_exposes_inline_fields() {
        let temp = tempfile::tempdir().unwrap();
        let database = temp.path().join("catalog.sqlite");
        fs::write(&database, catalog::SHIPPED_DATABASE).unwrap();
        let (catalog, settings) = catalog::open(&database).unwrap();
        let files = Files {
            staged: Vec::new(),
            directory: temp.path().to_owned(),
            paths: vec![
                (
                    temp.path().join("Anibal_Troilo_-_Mano_Brava_(mp3.pm).aac"),
                    TrackTags {
                        title: Some("Anibal Troilo - Mano Brava".into()),
                        ..Default::default()
                    },
                ),
                (
                    temp.path().join("Anibal_Troilo_-_Tinta_Verde_(mp3.pm).mp3"),
                    TrackTags::default(),
                ),
            ],
            unreadable: 0,
            from_cortinas: false,
            target: None,
        };
        let mut review = Review::load(&settings.db, files, None).unwrap();
        let requests: Vec<_> = review.analysis_requests().collect();
        assert!(requests[0].1.detect_voice);
        assert!(!requests[1].1.detect_voice);
        assert_eq!(
            review.rows[0].as_ref().unwrap().catalog_dates,
            ["1941-03-04", "1952-09-11"]
        );
        review.apply_analysis(
            0,
            &requests[0].1,
            models::MusicAnalysis {
                instrumental: Some(true),
                ..Default::default()
            },
        );
        let mano_brava = review.rows[0].as_ref().unwrap();
        let tinta_verde = review.rows[1].as_ref().unwrap();
        assert_eq!(mano_brava.title.text, "Mano Brava");
        assert_eq!(mano_brava.date.text, "1952-09-11");
        assert_eq!(tinta_verde.title.text, "Tinta Verde");
        assert!(tinta_verde.date.text.is_empty());
        assert_eq!(tinta_verde.catalog_dates, ["1938-03-07", "1970-11-23"]);

        let mut rt = rune::App::new(ui::spec())
            .init(move || {
                let mut app = App::new(Ok((catalog, settings)));
                app.track_import = Some(State::Review(review));
                app
            })
            .headless_runtime((1200.0, 1000.0), Env::default());
        rt.frame(0.3);
        assert!(rt.find("track-import-edit-0").is_none());
        assert!(rt.find("track-import-row-date").is_some());
        click(&mut rt, "track-import-date-choice-0-1941-03-04");
        assert_eq!(
            review_mut(&mut rt.state).rows[0]
                .as_ref()
                .unwrap()
                .date
                .text,
            "1941-03-04"
        );
        for index in 0..2 {
            assert!(rt
                .find(&format!("track-import-orchestra-{index}-trigger"))
                .is_some());
        }
        click(&mut rt, "track-import-orchestra-0-trigger");
        let unassigned = unassigned(rt.state.language());
        rt.key(KeyEvent {
            key: Key::Text(unassigned.into()),
            mods: Mods::default(),
        });
        rt.frame(0.3);
        click(&mut rt, "track-import-orchestra-0-option-0");
        assert!(review_mut(&mut rt.state).rows[0].as_ref().unwrap().credits
            [Field::Orchestra as usize]
            .is_none());
        assert!(review_mut(&mut rt.state).rows[1].as_ref().unwrap().credits
            [Field::Orchestra as usize]
            .is_some());
        click(&mut rt, "track-import-voice-0-trigger");
        click(&mut rt, "track-import-voice-0-option-1");
        assert_eq!(
            review_mut(&mut rt.state).rows[0].as_ref().unwrap().voice(),
            Some(false)
        );
    }
}
