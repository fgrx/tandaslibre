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

pub(crate) enum State {
    ChooseSource(bool),
    PickingSource(bool),
    SettingsRequired(Request),
    WaitingForSettings(Request),
    Discovering(mpsc::Receiver<Result<Files, String>>),
    Outside(Files, Option<String>),
    PickingFolder(CopyFolderSource),
    OfferModels(Review),
    Analyzing {
        installing: bool,
        receiver: mpsc::Receiver<(Review, Result<(), String>)>,
    },
    Review(Review),
    Saving(mpsc::Receiver<(Review, Result<Saved, String>)>),
    Complete {
        added: usize,
        skipped: usize,
        tab: Tab,
        playlist: Option<i64>,
    },
    Notice(String),
}

pub(crate) enum CopyFolderSource {
    Outside(Files),
    Review(Review),
}

pub(crate) struct Request {
    paths: Vec<PathBuf>,
    from_cortinas: bool,
}

pub(crate) struct Files {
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
    const ALL: [Self; 3] = [Self::Type, Self::Orchestra, Self::Singer];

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

#[derive(Clone, Copy, PartialEq, Eq)]
enum ImportTag {
    SlowTempo,
    MediumTempo,
    FastTempo,
    PoorSoundQuality,
}

impl ImportTag {
    fn name(self) -> &'static str {
        match self {
            Self::SlowTempo => "slow tempo",
            Self::MediumTempo => "medium tempo",
            Self::FastTempo => "fast tempo",
            Self::PoorSoundQuality => "poor sound quality",
        }
    }

    fn label(self, lang: Language) -> &'static str {
        match self {
            Self::SlowTempo => lang.tr("Slow tempo", "Tempo lent", "Tempo lento"),
            Self::MediumTempo => lang.tr("Medium tempo", "Tempo moyen", "Tempo medio"),
            Self::FastTempo => lang.tr("Fast tempo", "Tempo rapide", "Tempo rápido"),
            Self::PoorSoundQuality => lang.tr(
                "Poor sound quality",
                "Son dégradé",
                "Mala calidad de sonido",
            ),
        }
    }
}

struct TrackRow {
    path: PathBuf,
    title: TextEdit,
    credits: [Option<usize>; 3],
    additional_singers: Vec<usize>,
    date: Option<String>,
    tagged_bpm: Option<f64>,
    bpm: TextEdit,
    detected_type: Option<usize>,
    instrumental_override: Option<bool>,
    analyzed: bool,
    accepted_tempo_tag: Option<ImportTag>,
    sound_tag: Option<bool>,
    selected: bool,
    existing: Option<ExistingTrack>,
}

impl TrackRow {
    fn voice(&self) -> Option<bool> {
        self.instrumental_override.or_else(|| {
            if self.singers().next().is_some() {
                Some(false)
            } else {
                (!self.analyzed).then_some(true)
            }
        })
    }

    fn is_instrumental(&self) -> bool {
        self.voice().unwrap_or(true)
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
}

struct NewName {
    field: Field,
    input: TextEdit,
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
}

pub(crate) struct Saved {
    catalog: Catalog,
    added: usize,
    skipped: usize,
    playlist: Option<i64>,
}

pub(crate) struct Review {
    rows: Vec<Option<TrackRow>>,
    choices: [Vec<Choice>; 3],
    default_type: Option<usize>,
    destination: Destination,
    directory: PathBuf,
    copy_to: Option<PathBuf>,
    playlists: [Vec<(i64, String)>; 2],
    playlist_id: Option<i64>,
    playlist_name: TextEdit,
    new_name: Option<NewName>,
    unreadable: usize,
    error: Option<String>,
}

pub(crate) fn accepts(path: &Path) -> bool {
    audio::is_audio(path) || path.is_dir()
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
            audio::AUDIO_EXTENSIONS,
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
                paths,
                from_cortinas,
            },
        ),
        Ok(_) => app.track_import = Some(State::ChooseSource(from_cortinas)),
        Err(error) => app.track_import = Some(State::Notice(error.to_string())),
    }
}

pub(crate) fn drop_files(app: &mut App, paths: &[PathBuf], _: &mut Tx) {
    let from_cortinas = match app.track_import {
        Some(State::ChooseSource(from_cortinas)) => from_cortinas,
        None => app.active_tab == Tab::Cortinas,
        _ => return,
    };
    app.track_import = None;
    start(
        app,
        Request {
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
    let Some(directory) = settings.music_directory() else {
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
        directory,
        paths: Vec::new(),
        unreadable: 0,
        from_cortinas,
    };
    let mut seen = HashSet::new();
    for path in dropped {
        for entry in WalkDir::new(path).sort_by_file_name() {
            let Ok(entry) = entry else {
                files.unreadable += 1;
                continue;
            };
            if !audio::is_audio(entry.path())
                || !(entry.file_type().is_file() || entry.path().is_file())
            {
                continue;
            }
            match entry.path().canonicalize() {
                Ok(path) if path.to_str().is_some() => {
                    if seen.insert(path.clone()) {
                        let tags = audio::track_tags(&path);
                        files.paths.push((path, tags));
                    }
                }
                _ => files.unreadable += 1,
            }
        }
    }
    Ok(files)
}

pub(crate) fn poll(app: &mut App) -> bool {
    if let Some(State::Analyzing { receiver, .. }) = &app.track_import {
        match receiver.try_recv() {
            Ok((mut review, result)) => {
                if let Err(error) = result {
                    diagnostics::error("import.local_models", error);
                    review.error = Some(app.language().tr(
                        "Local analysis failed. You can continue with tags and classic BPM detection.",
                        "L’analyse locale a échoué. Tu peux continuer avec les tags et le calcul classique du BPM.",
                        "Falló el análisis local. Puedes continuar con las etiquetas y el cálculo clásico de BPM.",
                    ).into());
                }
                app.track_import = Some(State::Review(review));
            }
            Err(mpsc::TryRecvError::Empty) => return false,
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
        Ok(files)
            if files
                .paths
                .iter()
                .any(|(path, _)| !path.starts_with(&files.directory)) =>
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
                .retain(|(path, _)| path.starts_with(&files.directory));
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
    let Ok((_, settings)) = &app.catalog else {
        unreachable!();
    };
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
    let apply_ai = !files.from_cortinas && settings.local_ai() != Some(false);
    match Review::load(&settings.db, files, copy_to) {
        Ok(review) if apply_ai && review.analysis_requests().next().is_some() => {
            if settings.local_ai() == Some(true) && models::music_installed() {
                analyze_review(app, review, false)
            } else {
                State::OfferModels(review)
            }
        }
        Ok(review) => State::Review(review),
        Err(error) => State::Notice(error.to_string()),
    }
}

fn analyze_review(app: &App, mut review: Review, install: bool) -> State {
    let (sender, receiver) = mpsc::channel();
    let wake = app.audio.waker.clone();
    let worker = thread::Builder::new()
        .name("track-import-analysis".into())
        .spawn(move || {
            let result = (|| {
                if install {
                    models::install_music()?;
                }
                review.analyze()?;
                Ok::<_, anyhow::Error>(())
            })();
            let _ = sender.send((review, result.map_err(|error| format!("{error:#}"))));
            if let Some(wake) = wake {
                wake();
            }
        });
    match worker {
        Ok(_) => State::Analyzing {
            installing: install,
            receiver,
        },
        Err(error) => State::Notice(error.to_string()),
    }
}

fn model_choice(app: &mut App, enabled: Option<bool>) {
    if !matches!(app.track_import, Some(State::OfferModels(_))) {
        return;
    }
    if let Some(enabled) = enabled {
        let Ok((_, settings)) = &app.catalog else {
            return;
        };
        if let Err(error) = settings.set_local_ai(enabled) {
            diagnostics::error("import.local_models", error);
            return;
        }
    }
    if let Some(State::OfferModels(review)) = app.track_import.take() {
        app.track_import = Some(if enabled == Some(true) {
            analyze_review(app, review, !models::music_installed())
        } else {
            State::Review(review)
        });
    }
}

fn existing_paths(db: &Connection) -> rusqlite::Result<HashMap<PathBuf, ExistingTrack>> {
    let mut statement = db.prepare(
        "SELECT path, CASE WHEN is_user_track THEN id END, is_cortina FROM
         (SELECT file_path AS path, * FROM tracks WHERE file_path IS NOT NULL
          UNION ALL SELECT restored_file_path, * FROM tracks WHERE restored_file_path IS NOT NULL)
         ORDER BY is_user_track DESC, is_local DESC, id",
    )?;
    let mut paths = HashMap::new();
    for row in statement.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            ExistingTrack {
                user_id: row.get(1)?,
                is_cortina: row.get(2)?,
            },
        ))
    })? {
        let (path, track) = row?;
        let path = PathBuf::from(path);
        paths
            .entry(path.canonicalize().unwrap_or(path))
            .or_insert(track);
    }
    Ok(paths)
}

fn track_title(stem: &str) -> &str {
    let stem = stem.trim();
    let digits = stem.bytes().take_while(u8::is_ascii_digit).count();
    if digits > 0 {
        let rest = stem[digits..].trim_start();
        if let Some(title) = rest.strip_prefix(['-', '–', '—', '.', '_']) {
            let title = title.trim_start();
            if !title.is_empty() {
                return title;
            }
        }
    }
    stem
}

fn clean_import_stem(stem: &str) -> String {
    let mut cleaned = String::with_capacity(stem.len());
    let mut depth = 0;
    let mut group_start = 0;
    for ch in stem.chars() {
        match ch {
            '(' => {
                if depth == 0 {
                    group_start = cleaned.len();
                }
                depth += 1;
            }
            ')' if depth > 0 => {
                depth -= 1;
                if depth == 0 {
                    cleaned.truncate(group_start);
                    continue;
                }
            }
            _ => {}
        }
        cleaned.push(if ch == '_' { ' ' } else { ch });
    }
    let cleaned = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    if cleaned.is_empty() {
        return "Audio".to_owned();
    }
    cleaned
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
            library::named_ids(
                db,
                &format!(
                    "SELECT id, name FROM {} WHERE trim(name) != ?1 COLLATE NOCASE
                     ORDER BY name COLLATE NOCASE, id",
                    field.table()
                ),
                [excluded],
            )
            .map(|values| {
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
            let (stem, suggestion, _) =
                credits.identify_known(&path, Some(&files.directory), &[&tags], false);
            let mut singers = suggestion
                .singers
                .into_iter()
                .filter_map(|id| choice_index(Field::Singer, Some(id)));
            rows.push(Some(TrackRow {
                title: TextEdit::new(clean_import_stem(track_title(stem))),
                credits: [
                    None,
                    choice_index(Field::Orchestra, suggestion.orchestra),
                    singers.next(),
                ],
                additional_singers: singers.collect(),
                date: suggestion.date,
                tagged_bpm: tags.bpm,
                bpm: TextEdit::new(tags.bpm.map(|value| value.to_string()).unwrap_or_default()),
                detected_type: choice_index(Field::Type, suggestion.track_type),
                instrumental_override: suggestion.instrumental_override,
                analyzed: false,
                accepted_tempo_tag: None,
                sound_tag: None,
                selected: false,
                existing: existing.get(&path).copied(),
                path,
            }));
        }
        Ok(Self {
            rows,
            choices,
            default_type,
            destination: if files.from_cortinas {
                Destination::CortinasOnly
            } else {
                Destination::TangoOnly
            },
            directory: files.directory,
            copy_to,
            playlists: [
                playlists::import_choices(db, false)?,
                playlists::import_choices(db, true)?,
            ],
            playlist_id: None,
            playlist_name: TextEdit::new(playlist_name),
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
                        detect_type: row.detected_type.is_none(),
                        detect_bpm: row.tagged_bpm.is_none(),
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
        if let Some(bpm) = result
            .bpm
            .filter(|bpm| request.detect_bpm && bpm.is_finite() && *bpm > 0.0)
        {
            row.bpm = TextEdit::new(bpm.to_string());
        }
        if let Some(kind) = result.kind.filter(|_| request.detect_type) {
            row.detected_type = self.choices[Field::Type as usize]
                .iter()
                .position(|choice| choice.name.eq_ignore_ascii_case(&kind));
        }
        if request.detect_voice {
            row.instrumental_override = result.instrumental;
        }
        row.sound_tag = result.poor_sound_quality.then_some(false);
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

    fn needs_review(&self) -> bool {
        self.rows.iter().flatten().any(|row| {
            row.existing.is_none()
                && row.analyzed
                && (row.voice().is_none()
                    || (!self.destination.is_cortina() && self.credit(row, Field::Type).is_none()))
        })
    }

    fn tempo_tag(&self, row: &TrackRow, lang: Language) -> Option<ImportTag> {
        if !row.analyzed || self.destination.is_cortina() {
            return None;
        }
        let type_index = self.credit(row, Field::Type)?;
        let name = &self.choices[Field::Type as usize][type_index].name;
        let style = TempoStyle::from_type_name(name, false);
        let relative = crate::track_edit::parse_bpm(&row.bpm, lang).ok()?? / style.reference_bpm();
        if !(0.75..=1.4).contains(&relative) {
            None
        } else if relative < 0.9 {
            Some(ImportTag::SlowTempo)
        } else if relative > 1.1 {
            Some(ImportTag::FastTempo)
        } else {
            Some(ImportTag::MediumTempo)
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

    fn assign(&mut self, field: Field, value: Option<usize>) {
        for row in self.rows.iter_mut().flatten().filter(|row| {
            row.selected
                && row.existing.is_none()
                && !(field == Field::Singer && row.instrumental_override == Some(true))
        }) {
            row.credits[field as usize] = value;
            match field {
                Field::Singer => row.additional_singers.clear(),
                Field::Type => row.accepted_tempo_tag = None,
                Field::Orchestra => {}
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
            row.instrumental_override = Some(instrumental);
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
        if self.needs_review() {
            return Err(analysis_review_label(lang).into());
        }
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
        let copy_to = self
            .copy_to
            .as_ref()
            .map(|folder| copy_folder(&self.directory, folder, lang))
            .transpose()?;
        let is_cortina = self.destination.is_cortina();
        let existing_before_analysis = existing_paths(db)?;
        let bpms: HashMap<_, _> = self
            .rows
            .iter()
            .flatten()
            .filter(|row| {
                existing_before_analysis
                    .get(&row.path)
                    .is_none_or(|&track| {
                        track.user_id.is_none() && self.destination.accepts_existing(track)
                    })
            })
            .map(|row| {
                let supplied = if is_cortina || row.existing.is_some() {
                    row.tagged_bpm
                } else {
                    crate::track_edit::parse_bpm(&row.bpm, lang)?
                };
                let type_name = self
                    .credit(row, Field::Type)
                    .map_or(library::TANGO_TYPE, |index| {
                        self.choices[Field::Type as usize][index].name.as_str()
                    });
                let style = TempoStyle::from_type_name(type_name, is_cortina);
                Ok(FileBpm::detect(&row.path, supplied).map(|bpm| (&row.path, bpm.value(style))))
            })
            .collect::<Result<Vec<_>, &'static str>>()?
            .into_iter()
            .flatten()
            .collect();
        let fingerprints: HashMap<_, _> = self
            .rows
            .iter()
            .flatten()
            .map(|row| (&row.path, crate::library_repair::fingerprint(&row.path)))
            .collect();
        // Each copy is removed on error until the database transaction has committed.
        let mut copies = Vec::new();
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let existing = existing_paths(&tx)?;
        let mut writer = TrackWriter::default();
        let mut added = Vec::new();
        let mut skipped = 0;
        for row in self.rows.iter().flatten() {
            let already = existing.get(&row.path).copied();
            if already.is_some_and(|track| !self.destination.accepts_existing(track)) {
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
            let path = if let Some(base) = copy_to
                .as_ref()
                .filter(|_| !row.path.starts_with(&self.directory))
            {
                let subfolder = self.copy_subfolder(row);
                let copy = copy_track(&row.path, &row.title.text, base, &subfolder, &existing)
                    .map_err(|error| {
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
                    })?;
                copies.push(copy);
                &**copies.last().unwrap()
            } else {
                row.path.as_path()
            };
            let path = path.to_str().expect("validated import path");
            crate::library_repair::save_fingerprint(&tx, path, fingerprints[&row.path])?;
            if let Some(id) = already.and_then(|track| track.user_id) {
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
            let orchestra = if is_cortina {
                None
            } else {
                self.choice_id(&tx, Field::Orchestra, orchestra)?
            };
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
                    date: row.date.clone(),
                    is_cortina,
                    instrumental_override: row.instrumental_override,
                },
                bpms.get(&row.path).copied(),
            )?;
            let tempo = self
                .tempo_tag(row, lang)
                .filter(|tag| Some(*tag) == row.accepted_tempo_tag);
            let sound = (row.sound_tag == Some(true)).then_some(ImportTag::PoorSoundQuality);
            for tag in tempo.into_iter().chain(sound) {
                tx.prepare_cached(
                    "INSERT OR IGNORE INTO track_tags (track_id, tag_id)
                     SELECT ?1, id FROM tags WHERE name = ?2 COLLATE NOCASE
                     ORDER BY is_builtin DESC, id LIMIT 1",
                )?
                .execute(rusqlite::params![id, tag.name()])?;
            }
            added.push(id);
        }
        let playlist = target
            .filter(|_| !added.is_empty())
            .map(|target| playlists::add_imported_tracks(&tx, target, is_cortina, &added))
            .transpose()?;
        let catalog = catalog::read(&tx)?;
        tx.commit()?;
        for copy in &mut copies {
            copy.disable_cleanup(true);
        }
        Ok(Saved {
            catalog,
            added: added.len(),
            skipped,
            playlist,
        })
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
    let title = title.trim().replace(invalid_path_character, "-");
    let stem = title.trim_end_matches(['.', ' ']);
    let stem = if stem.is_empty() {
        "Audio".to_owned()
    } else if is_windows_device_name(stem) {
        format!("Audio {stem}")
    } else {
        stem.to_owned()
    };
    let suffix = source
        .extension()
        .map_or_else(String::new, |ext| format!(".{}", ext.to_string_lossy()));
    let names = std::iter::once(format!("{stem}{suffix}"))
        .chain((2..).map(|index| format!("{stem} - {index}{suffix}")));
    for name in names {
        let path = folder.join(name);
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
            catalog: updated,
            added,
            skipped,
            playlist,
        }) => {
            diagnostics::info(
                "import.tracks",
                format_args!("Import complete: added={added}, skipped={skipped}"),
            );
            if let Ok((catalog, _)) = &mut app.catalog {
                *catalog = updated;
            }
            app.tracks_imported();
            if playlist.is_some() {
                music_ui::load_playlists(app);
            }
            app.open_select = None;
            app.track_import = Some(State::Complete {
                added,
                skipped,
                tab: if review.destination.is_cortina() {
                    Tab::Cortinas
                } else {
                    Tab::Music
                },
                playlist,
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
                .filter(|(path, _)| path.starts_with(&files.directory))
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
        State::OfferModels(_) => {
            let missing = models::missing_music_bytes();
            let (description, activate) = if models::music_installed() {
                (
                    lang.tr(
                        "The local models can detect musical type, singing and BPM, and suggest tags.",
                        "Les modèles locaux peuvent détecter le type musical, le chant et le BPM, et suggérer des étiquettes.",
                        "Los modelos locales pueden detectar el tipo musical, el canto y el BPM, y sugerir etiquetas.",
                    )
                    .to_owned(),
                    lang.tr("Use local AI", "Utiliser l’IA locale", "Usar IA local"),
                )
            } else {
                let size = crate::audio_ui::local_models::size(missing, lang);
                let details = if missing == 0 {
                    lang.tr(
                        "Python dependencies required",
                        "Dépendances Python requises",
                        "Se requieren dependencias de Python",
                    )
                    .to_owned()
                } else {
                    format!(
                        "{size} · {}",
                        lang.tr(
                            "plus Python dependencies",
                            "hors dépendances Python",
                            "más las dependencias de Python"
                        )
                    )
                };
                (format!("{}\n{details}", lang.tr(
                    "Install the local models to classify tracks and suggest tags. Audio stays on this device.",
                    "Installe les modèles locaux pour classer les morceaux et suggérer des étiquettes. L’audio reste sur cet appareil.",
                    "Instala los modelos locales para clasificar los temas y sugerir etiquetas. El audio se queda en este dispositivo.",
                )), lang.tr("Download models", "Télécharger les modèles", "Descargar modelos"))
            };
            dialog
                .fit()
                .description(description)
                .child(
                    row()
                        .padding(12.0)
                        .gap(8.0)
                        .flex_wrap()
                        .child(
                            ui::action(activate)
                                .variant(ButtonVariant::Submit)
                                .on_press(|app| model_choice(app, Some(true)))
                                .build(kit)
                                .key("track-import-use-ai"),
                        )
                        .child(
                            ui::action(lang.tr(
                                "Continue without AI",
                                "Continuer sans IA",
                                "Continuar sin IA",
                            ))
                            .on_press(|app| model_choice(app, None))
                            .build(kit)
                            .key("track-import-skip-ai"),
                        )
                        .child(
                            ui::action(lang.tr(
                                "Turn off local AI",
                                "Désactiver l’IA locale",
                                "Desactivar IA local",
                            ))
                            .on_press(|app| model_choice(app, Some(false)))
                            .build(kit)
                            .key("track-import-disable-ai"),
                        ),
                )
                .build(kit, layers)
        }
        State::Analyzing { installing, .. } => dialog
            .fit()
            .click_outside(false)
            .description(if *installing {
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
            .build(kit, layers),
        State::Review(review) => review_view(app, review, dialog, layers),
        State::Saving(_) => dialog
            .fit()
            .click_outside(false)
            .description(lang.tr(
                "Analyzing BPM and importing tracks",
                "Analyse des BPM et import des morceaux",
                "Análisis de BPM e importación de temas",
            ))
            .build(kit, layers),
        &State::Complete {
            added,
            skipped,
            tab,
            playlist,
        } => {
            let label = if playlist.is_some() {
                lang.tr("Open playlist", "Ouvrir la playlist", "Abrir la lista")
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
                .child(
                    row().padding(12.0).justify_end().child(
                        ui::action(label)
                            .variant(ButtonVariant::Submit)
                            .on_press(move |app| {
                                dismiss(app);
                                music_ui::show_recent_imports(app, tab, playlist);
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

fn analysis_review_label(lang: Language) -> &'static str {
    lang.tr(
        "Select the tracks marked To review and choose their type or voice before importing.",
        "Sélectionne les morceaux marqués À vérifier et choisis leur type ou leur voix avant de les importer.",
        "Selecciona los temas marcados Por revisar y elige su tipo o voz antes de importarlos.",
    )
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

fn metadata_select(app: &App, review: &Review, field: Field, layers: &mut Vec<El>) -> El {
    let lang = app.language();
    let kit = &app.dialog_kit();
    let label = field.label(lang);
    let options = &review.choices[field as usize];
    let can_create = field != Field::Type;
    let mut names = Vec::with_capacity(1 + options.len() + usize::from(can_create));
    names.push(if field == Field::Type {
        lang.tr("Automatic", "Automatique", "Automático").into()
    } else {
        unassigned(lang).into()
    });
    if can_create {
        names.push(field.create_label(lang).into());
    }
    let first_choice = names.len();
    names.extend(options.iter().map(|choice| {
        if field == Field::Type {
            type_label(lang, &choice.name).to_owned()
        } else {
            choice.name.clone()
        }
    }));
    let mut selected = review
        .selected()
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
    let disabled = first.is_none() || (field != Field::Singer && review.destination.is_cortina());
    let choose = move |app: &mut App, index: usize| {
        let review = review_mut(app);
        if can_create && index == 1 {
            review.new_name = Some(NewName {
                field,
                input: TextEdit::default(),
            });
        } else {
            review.assign(field, index.checked_sub(first_choice));
        }
    };
    let control = if can_create {
        ui::search_select(app, field.key(), label, names, current, placeholder, choose)
            .fill()
            .disabled(disabled)
            .build(kit, layers)
    } else {
        ui::select(app, field.key(), label, names, current, placeholder, choose)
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
    let label = lang.tr("Destination", "Destination", "Destino");
    let destination = ui::select(
        app,
        "track-import-destination",
        label,
        Destination::ALL
            .iter()
            .map(|destination| destination.label(lang).to_owned())
            .collect(),
        Destination::ALL
            .iter()
            .position(|&destination| destination == review.destination),
        "",
        |app, index| {
            let review = review_mut(app);
            let destination = Destination::ALL[index];
            if review.destination == destination {
                return;
            }
            review.destination = destination;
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
                    review.playlist_id = Some(review.playlist_choices()[index].0);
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

fn review_view(app: &App, review: &Review, dialog: Dialog, layers: &mut Vec<El>) {
    let lang = app.language();
    let kit = &app.dialog_kit();
    let editable = review
        .rows
        .iter()
        .flatten()
        .filter(|row| row.can_import(review.destination))
        .count();
    let selected = review.selected().count();
    let all_selected = editable > 0 && editable == selected;
    let needs_review = review.needs_review();
    let mut select_layers = Vec::new();
    let controls = col()
        .padding(12.0)
        .gap(8.0)
        .child(destination_controls(app, review, &mut select_layers))
        .children(review.copy_to.as_ref().map(|folder| {
            row()
                .gap(8.0)
                .items_center()
                .child(
                    text(format!(
                        "{}: {}",
                        lang.tr("Copy into", "Copier dans", "Copiar a"),
                        folder.display(),
                    ))
                    .font(kit.ty.body.lh(20.0))
                    .color(kit.c.text_muted)
                    .wrap_anywhere()
                    .grow(1.0)
                    .min_w(0.0),
                )
                .child(
                    ui::action(lang.tr(
                        "Change folder",
                        "Changer de dossier",
                        "Cambiar de carpeta",
                    ))
                    .on_press_tx(pick_copy_folder)
                    .build(kit)
                    .key("track-import-change-folder"),
                )
        }))
        .child(app.divider(kit, Divider::horizontal()))
        .child(text(lang.tr("Track classification", "Classification des morceaux", "Clasificación de los temas"))
            .font(kit.ty.ui_medium).color(kit.c.text_base).wrap().w_full())
        .child(ui::copy(lang.tr(
            "Select rows to edit them together. All remaining tracks will be considered for import.",
            "Coche les morceaux à modifier ensemble. L’import traite toute la liste restante.",
            "Selecciona los temas que quieras editar juntos. La importación procesa toda la lista restante.",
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
                                row.selected = !all_selected && row.can_import(review.destination);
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
                    .key("track-import-remove"),
                ),
        )
        .child(
            row()
                .gap(10.0)
                .child(metadata_select(app, review, Field::Type, &mut select_layers))
                .child(metadata_select(app, review, Field::Orchestra, &mut select_layers))
                .child({
                    let mut voices = review
                        .selected()
                        .filter(|row| row.existing.is_none())
                        .map(TrackRow::voice);
                    let first = voices.next();
                    let current = first
                        .filter(|first| voices.all(|voice| voice == *first))
                        .flatten();
                    crate::track_edit::voice_field(
                        app,
                        "track-import-voice",
                        current,
                        first.is_none(),
                        |app, instrumental| review_mut(app).assign_voice(instrumental),
                        &mut select_layers,
                    )
                })
                .children(
                    review.selected().any(|row| {
                        row.existing.is_none() && row.instrumental_override != Some(true)
                    }).then(|| metadata_select(app, review, Field::Singer, &mut select_layers)),
                ),
        );
    let viewport = col()
        .key("track-import-scroll")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec::default())
        .child(col().w_full().padding(12.0).gap(8.0).children(
            review.rows.iter().enumerate().filter_map(|(index, track)| {
                track
                    .as_ref()
                    .map(|track| track_row(app, review, index, track))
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
                        .children(needs_review.then(|| ui::copy(analysis_review_label(lang), kit)))
                        .child(
                            row()
                                .justify_end()
                                .gap(8.0)
                                .child(ui::action(lang.cancel()).on_press(dismiss).build(kit))
                                .child(
                                    ui::action(lang.tr("Import", "Importer", "Importar"))
                                        .variant(ButtonVariant::Submit)
                                        .disabled(
                                            editable == 0
                                                || needs_review
                                                || (review.destination.creates_playlist()
                                                    && review.playlist_name.text.trim().is_empty())
                                                || (review.destination.uses_existing_playlist()
                                                    && review.playlist_id.is_none()),
                                        )
                                        .on_press(save)
                                        .build(kit)
                                        .key("track-import-confirm"),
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

fn track_row(app: &App, review: &Review, index: usize, track: &TrackRow) -> El {
    let kit = &app.dialog_kit();
    let lang = app.language();
    let title_label = lang.tr("Title", "Titre", "Título");
    let path = track.path.to_string_lossy();
    let cortinas_only = review.destination.is_cortina();
    let details = if track.existing.is_some() && cortinas_only {
        lang.tr(
            "Already in the database · add to Cortinas",
            "Déjà en base · ajouter aux cortinas",
            "Ya está en la base de datos · añadir a cortinas",
        )
        .into()
    } else if track.existing.is_some() && track.can_import(review.destination) {
        lang.tr(
            "Already in the database · add to the playlist",
            "Déjà en base · ajouter à la playlist",
            "Ya está en la base de datos · añadir a la lista",
        )
        .into()
    } else if track.existing.is_some() {
        lang.tr(
            "Already in the database · skipped",
            "Déjà en base · ignoré",
            "Ya está en la base de datos · omitido",
        )
        .into()
    } else {
        Field::ALL
            .iter()
            .filter(|&&field| !cortinas_only || field != Field::Orchestra)
            .map(|field| {
                let name = match field {
                    Field::Type if cortinas_only => {
                        type_label(lang, library::OTHER_TYPE).to_owned()
                    }
                    Field::Type => review
                        .credit(track, Field::Type)
                        .map(|choice| review.choices[Field::Type as usize][choice].name.as_str())
                        .map_or_else(
                            || {
                                if track.analyzed {
                                    to_review(lang)
                                } else {
                                    unassigned(lang)
                                }
                            },
                            |name| type_label(lang, name),
                        )
                        .to_owned(),
                    Field::Singer if track.voice().is_none() => {
                        return format!("{}: {}", lang.tr("Voice", "Voix", "Voz"), to_review(lang));
                    }
                    Field::Singer if track.is_instrumental() => {
                        return crate::catalog::voice_label(lang, true).to_owned();
                    }
                    Field::Singer if !track.additional_singers.is_empty() => track
                        .singers()
                        .map(|choice| review.choices[*field as usize][choice].name.as_str())
                        .collect::<Vec<_>>()
                        .join(", "),
                    Field::Singer if track.singers().next().is_none() => {
                        return format!(
                            "{} ({})",
                            crate::catalog::voice_label(lang, false),
                            crate::catalog::unknown_singer(lang),
                        );
                    }
                    _ => review
                        .credit(track, *field)
                        .map(|choice| review.choices[*field as usize][choice].name.as_str())
                        .unwrap_or_else(|| unassigned(lang))
                        .to_owned(),
                };
                format!("{}: {name}", field.label(lang))
            })
            .chain(
                track
                    .date
                    .as_ref()
                    .map(|date| format!("{}: {date}", lang.tr("Date", "Date", "Fecha"))),
            )
            .collect::<Vec<_>>()
            .join(" · ")
    };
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
        .child(col().grow(1.0).min_w(0.0).child(title))
        .children((!cortinas_only && track.existing.is_none()).then(|| {
            TextInput::new(&track.bpm)
                .label("BPM")
                .placeholder("Auto")
                .width(Some(90.0))
                .on_edit(move |app: &mut App| {
                    &mut review_mut(app).rows[index].as_mut().unwrap().bpm
                })
                .build(&app.field_kit(kit, Role::Form))
                .key(format!("track-import-bpm-{index}"))
        }));
    let tempo_tag = review.tempo_tag(track, lang);
    let suggestions = [
        tempo_tag.map(|tag| (tag, track.accepted_tempo_tag == Some(tag))),
        track
            .sound_tag
            .map(|checked| (ImportTag::PoorSoundQuality, checked)),
    ];
    row()
        .key(format!("track-import-row-{index}"))
        .w_full()
        .gap(8.0)
        .items_start()
        .child(
            Checkbox::new(track.selected)
                .disabled(!track.can_import(review.destination))
                .on_toggle(move |app: &mut App| {
                    if let Some(track) = &mut review_mut(app).rows[index] {
                        track.selected = !track.selected;
                    }
                })
                .build(kit)
                .label(path.as_ref())
                .key(format!("track-import-select-{index}")),
        )
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(3.0)
                .child(fields)
                .child(ui::copy(details, kit))
                .children(suggestions.iter().any(Option::is_some).then(|| {
                    row()
                        .gap(8.0)
                        .items_center()
                        .flex_wrap()
                        .child(ui::copy(
                            lang.tr(
                                "Suggested tags",
                                "Étiquettes suggérées",
                                "Etiquetas sugeridas",
                            ),
                            kit,
                        ))
                        .children(suggestions.into_iter().flatten().map(|(tag, checked)| {
                            Checkbox::new(checked)
                                .label(tag.label(lang))
                                .on_toggle(move |app: &mut App| {
                                    if let Some(track) = &mut review_mut(app).rows[index] {
                                        match tag {
                                            ImportTag::PoorSoundQuality => {
                                                track.sound_tag = Some(!checked)
                                            }
                                            _ => {
                                                track.accepted_tempo_tag = (!checked).then_some(tag)
                                            }
                                        }
                                    }
                                })
                                .build(kit)
                                .key(format!("track-import-tag-{index}-{}", tag.name()))
                        }))
                }))
                .child(ui::copy(path.as_ref(), kit)),
        )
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
        review.assign(draft.field, None);
        return;
    }
    let options = &mut review.choices[draft.field as usize];
    let index = options
        .iter()
        .position(|choice| choice.name.trim().eq_ignore_ascii_case(name))
        .unwrap_or_else(|| {
            let index = options.len();
            options.push(Choice {
                id: None,
                name: name.into(),
            });
            index
        });
    review.assign(draft.field, Some(index));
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
        fs::write(&database, include_bytes!("../tangodb.sqlite")).unwrap();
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
        click(&mut rt, "track-import-skip-ai");
        assert_eq!(rt.state.catalog.as_ref().unwrap().1.local_ai(), None);
        wait_for(&mut rt, "track-import-confirm");
        review_mut(&mut rt.state).rows[0].as_mut().unwrap().bpm = TextEdit::new("120,5");
        let edited = review_mut(&mut rt.state).rows[0]
            .as_ref()
            .unwrap()
            .path
            .clone();
        click(&mut rt, "track-import-confirm");
        wait_for(&mut rt, "track-import-show-destination");
        assert!(matches!(
            rt.state.track_import,
            Some(State::Complete {
                added: 5,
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
        fs::write(&database, include_bytes!("../tangodb.sqlite")).unwrap();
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
            wait_for(&mut rt, "track-import-confirm");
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
        wait_for(&mut rt, "track-import-confirm");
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
        wait_for(&mut rt, "track-import-confirm");
        assert!(review_mut(&mut rt.state).destination == Destination::CortinasOnly);
        click(&mut rt, "track-import-confirm");
        wait_until(&mut rt, "completed import", |rt| {
            matches!(rt.state.track_import, Some(State::Complete { .. }))
        });

        let destination = cortina_destination.canonicalize().unwrap();
        let copied = destination.join("Cortina - 2.wav");
        assert_eq!(fs::read(&copied).unwrap(), audio);
        assert_eq!(
            fs::read_to_string(destination.join("Cortina.wav")).unwrap(),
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
        fs::write(&database, include_bytes!("../tangodb.sqlite")).unwrap();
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
        let collision = track_folder.join("External.mp3");
        let copied = track_folder.join("External - 2.mp3");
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
        wait_for(&mut rt, "track-import-change-folder");

        review_mut(&mut rt.state).rows[3] = None;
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
        for path in [inside, copied, track_folder.join("Second take.AAC")] {
            assert!(tracks
                .iter()
                .any(|track| track.file_path == Some(path.canonicalize().unwrap())));
        }
    }

    #[test]
    fn imports_a_mixed_drop_from_explore_and_saves_new_credits_for_the_batch() {
        let temp = tempfile::tempdir().unwrap();
        let database = temp.path().join("catalog.sqlite");
        fs::write(&database, include_bytes!("../tangodb.sqlite")).unwrap();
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
        let Some(State::Review(review)) = &rt.state.track_import else {
            panic!("Expected a review");
        };
        let rows: Vec<_> = review.rows.iter().flatten().collect();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].title.text, "La cumparsita");
        assert_eq!(rows[1].title.text, "9 de julio");
        let [Some(kind), Some(orchestra), None] =
            Field::ALL.map(|field| review.credit(rows[0], field))
        else {
            panic!("Expected type and orchestra suggestions");
        };
        assert_eq!(review.choices[Field::Type as usize][kind].name, "Vals");
        assert_eq!(
            review.choices[Field::Orchestra as usize][orchestra].id,
            Some(7)
        );
        assert!(rt.state.catalog.as_ref().unwrap().0.music_tracks.is_empty());

        click(&mut rt, "track-import-select-all");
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
        wait_for(&mut rt, "track-import-confirm");
        click(&mut rt, "track-import-confirm");
        let Some(State::Review(review)) = &rt.state.track_import else {
            panic!("Expected duplicate review");
        };
        assert!(review.rows[0].as_ref().unwrap().existing.is_some());
        assert_eq!(rt.state.catalog.as_ref().unwrap().0.music_tracks.len(), 2);
    }

    #[test]
    fn reviews_unresolved_analysis_and_saves_only_accepted_tags() {
        let temp = tempfile::tempdir().unwrap();
        let database = temp.path().join("catalog.sqlite");
        fs::write(&database, catalog::SHIPPED_DATABASE).unwrap();
        let (catalog, mut settings) = catalog::open(&database).unwrap();
        let paths = ["Test A.wav", "Test B.wav", "Test C (Instrumental).wav"]
            .map(|name| temp.path().join(name));
        for path in &paths {
            fs::write(path, []).unwrap();
        }
        let files = Files {
            directory: temp.path().into(),
            paths: paths
                .iter()
                .map(|path| (path.clone(), audio::track_tags(path)))
                .collect(),
            unreadable: 0,
            from_cortinas: false,
        };
        let mut review = Review::load(&settings.db, files, None).unwrap();
        let requests: Vec<_> = review.analysis_requests().collect();
        review.apply_analysis(
            0,
            &requests[0].1,
            models::MusicAnalysis {
                kind: Some(library::OTHER_TYPE.into()),
                bpm: Some(132.0),
                instrumental: Some(false),
                poor_sound_quality: true,
            },
        );
        review.apply_analysis(1, &requests[1].1, models::MusicAnalysis::default());
        assert!(review.needs_review());
        assert!(review.save(&mut settings.db, Language::French).is_err());
        let row = review.rows[1].as_mut().unwrap();
        assert!(row.voice().is_none());
        row.selected = true;
        review.assign(Field::Type, review.default_type);
        review.assign_voice(true);
        review.apply_analysis(
            2,
            &requests[2].1,
            models::MusicAnalysis {
                kind: Some("Vals".into()),
                instrumental: Some(false),
                ..Default::default()
            },
        );
        assert!(!review.needs_review());
        assert!(review.rows[2].as_ref().unwrap().is_instrumental());
        let mut rt = rune::App::new(ui::spec())
            .init(move || {
                let mut app = App::new(Ok((catalog, settings)));
                app.track_import = Some(State::Review(review));
                app
            })
            .headless_runtime((1100.0, 900.0), Env::default());
        rt.frame(0.3);
        assert!(rt.find("track-import-tag-0-poor sound quality").is_some());
        click(&mut rt, "track-import-tag-0-medium tempo");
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
        assert_eq!(track.tags, ["medium tempo"]);
    }

    #[test]
    fn imports_filename_credits_and_keeps_instrumentals_without_a_singer() {
        let temp = tempfile::tempdir().unwrap();
        let database = temp.path().join("catalog.sqlite");
        fs::write(&database, include_bytes!("../tangodb.sqlite")).unwrap();
        let (_, mut settings) = catalog::open(&database).unwrap();
        let paths = [
            "D’Arienzo CON Fiorentíno - Vals.mp3",
            "Biagi_Milonga_Fiorentíno_(INSTRUMENTAL).flac",
            "Piste sans indications.mp3",
            "Tanturi - Dos que se aman (1948-06-25).mp3",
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
        } = review.save(&mut settings.db, Language::French).unwrap();
        assert!(playlist.is_none());
        assert_eq!((added, skipped), (4, 0));
        let library = library.canonicalize().unwrap();
        let folders = [
            "Juan D'ARIENZO/Vals",
            "Rodolfo BIAGI/Milonga",
            "Orchestre _ invité/Tango",
            "Ricardo TANTURI/Vals",
        ];
        let names = [
            "D’Arienzo CON Fiorentíno - Vals.mp3",
            "Biagi Milonga Fiorentíno.flac",
            "Titre corrigé - prise 2.mp3",
            "Tanturi - Dos que se aman.mp3",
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
        assert_eq!(tracks[3].primary, "Ricardo TANTURI");
        assert_eq!(tracks[3].track_type, "Vals");
        assert_eq!(tracks[3].date, "1948-06-25");
        assert_eq!(tracks[3].singers.len(), 2);
        assert!(tracks[3]
            .singers
            .iter()
            .any(|singer| singer == "Osvaldo Ribo"));
        assert!(tracks[3]
            .singers
            .iter()
            .any(|singer| singer == "Roberto Videla"));
    }

    #[test]
    fn all_destinations_enforce_the_selected_category() {
        let temp = tempfile::tempdir().unwrap();
        let database = temp.path().join("catalog.sqlite");
        fs::write(&database, include_bytes!("../tangodb.sqlite")).unwrap();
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
            wait_for(&mut rt, "track-import-destination-trigger");
            assert_eq!(
                review_mut(&mut rt.state).destination.is_cortina(),
                from_cortinas
            );
            click(&mut rt, "track-import-destination-trigger");
            let option = Destination::ALL
                .iter()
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
}
