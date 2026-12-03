use crate::{
    catalog::{Catalog, Settings},
    diagnostics,
    i18n::Language,
    library_repair::{self, Applied, Issue, Search},
    ui::{action, copy, App},
};
use rune::{col, row, text, El, FileDialogOptions, Tx, Waker};
use rune_kit::{ButtonVariant, ControlSize, Divider, Spinner};
use std::{
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
};

const PAGE_SIZE: usize = 20;

#[derive(Default)]
pub(crate) struct Repair {
    report: Option<Report>,
    job: Option<(Job, Receiver<Result<Outcome, String>>)>,
    error: Option<String>,
}

#[derive(Default)]
struct Report {
    items: Vec<Item>,
    searched: bool,
    search_skipped: usize,
    unreadable_roots: Vec<PathBuf>,
    applied: Option<(usize, usize)>,
    page: usize,
    reviewing: Option<usize>,
}

struct Item {
    issue: Issue,
    candidates: Vec<PathBuf>,
    selected: Option<usize>,
    manual: Option<PathBuf>,
    needs_choice: bool,
    probable: bool,
}

impl Item {
    fn new(issue: Issue) -> Self {
        Self {
            issue,
            candidates: Vec::new(),
            selected: None,
            manual: None,
            needs_choice: false,
            probable: false,
        }
    }

    fn replacement(&self) -> Option<&PathBuf> {
        self.selected.and_then(|index| self.candidates.get(index))
    }
}

#[derive(Clone, Copy)]
enum Job {
    Check,
    Search,
    Automatic,
    Apply,
}

enum Outcome {
    Checked(Vec<Issue>),
    Searched(Search),
    Automatic(Vec<Issue>, Search, Applied),
    Applied(Applied),
}

impl Job {
    fn running(self, lang: Language) -> &'static str {
        match self {
            Self::Check => lang.tr(
                "Checking files…",
                "Vérification des fichiers…",
                "Verificando archivos…",
            ),
            Self::Search => lang.tr(
                "Searching for files…",
                "Recherche des fichiers…",
                "Buscando archivos…",
            ),
            Self::Automatic => lang.tr(
                "Finding and repairing missing files…",
                "Recherche et réparation des fichiers manquants…",
                "Buscando y reparando archivos faltantes…",
            ),
            Self::Apply => lang.tr(
                "Updating file paths…",
                "Mise à jour des chemins…",
                "Actualizando rutas…",
            ),
        }
    }

    fn failed(self, lang: Language) -> &'static str {
        match self {
            Self::Check => lang.tr(
                "Could not check the files",
                "Impossible de vérifier les fichiers",
                "No se pudieron verificar los archivos",
            ),
            Self::Search => lang.tr(
                "Could not search for the files",
                "Impossible de rechercher les fichiers",
                "No se pudieron buscar los archivos",
            ),
            Self::Automatic => lang.tr(
                "Could not repair the files automatically",
                "Impossible de réparer les fichiers automatiquement",
                "No se pudieron reparar los archivos automáticamente",
            ),
            Self::Apply => lang.tr(
                "Could not update the file paths",
                "Impossible de mettre à jour les chemins",
                "No se pudieron actualizar las rutas",
            ),
        }
    }
}

impl Repair {
    pub(crate) fn busy(&self) -> bool {
        self.job.is_some()
    }

    fn start(
        &mut self,
        job: Job,
        wake: Option<Waker>,
        lang: Language,
        work: impl FnOnce() -> Result<Outcome, String> + Send + 'static,
    ) {
        self.error = None;
        if let Some(report) = &mut self.report {
            report.reviewing = None;
        }
        let (sender, receiver) = mpsc::channel();
        match thread::Builder::new()
            .name("library-repair".into())
            .spawn(move || {
                let _ = sender.send(work());
                if let Some(wake) = wake {
                    wake();
                }
            }) {
            Ok(_) => self.job = Some((job, receiver)),
            Err(error) => {
                diagnostics::failure("library", "Could not start the repair worker", &error);
                self.error = Some(format!("{}: {error}", job.failed(lang)));
            }
        }
    }

    // Some reports a finished operation; true also asks the app to invalidate its library views.
    pub(crate) fn poll(&mut self, settings: &Settings, catalog: &mut Catalog) -> Option<bool> {
        let (job, receiver) = self.job.as_ref()?;
        let job = *job;
        let lang = settings.language();
        let result = match receiver.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => Err(lang
                .tr(
                    "The operation was interrupted.",
                    "L’opération a été interrompue.",
                    "La operación se interrumpió.",
                )
                .into()),
        };
        self.job = None;
        match result {
            Ok(Outcome::Checked(issues)) => {
                self.report = Some(Report {
                    items: issues.into_iter().map(Item::new).collect(),
                    ..Report::default()
                });
            }
            Ok(Outcome::Searched(search)) => {
                if let Some(report) = &mut self.report {
                    report.set_candidates(search);
                }
            }
            Ok(outcome @ (Outcome::Applied(_) | Outcome::Automatic(..))) => {
                let applied = match outcome {
                    Outcome::Applied(applied) => applied,
                    Outcome::Automatic(issues, search, applied) => {
                        let mut report = Report {
                            items: issues.into_iter().map(Item::new).collect(),
                            ..Report::default()
                        };
                        report.set_candidates(search);
                        self.report = Some(report);
                        applied
                    }
                    _ => unreachable!(),
                };
                let changed = !applied.repaired.is_empty();
                if let Some(report) = &mut self.report {
                    report
                        .items
                        .retain(|item| !applied.repaired.contains(&item.issue.path));
                    report.applied = Some((applied.repaired.len(), applied.skipped));
                    report.page = report.page.min(report.pages() - 1);
                }
                if changed {
                    if let Err(error) = settings.refresh_local_tracks(catalog) {
                        diagnostics::failure(
                            "library",
                            "Catalog refresh after repair failed",
                            &error,
                        );
                        self.error = Some(format!("{}: {error}", lang.tr(
                            "Paths saved. Restart the app to refresh the library",
                            "Chemins enregistrés. Relancez l’application pour actualiser la bibliothèque",
                            "Rutas guardadas. Reinicia la aplicación para actualizar la biblioteca",
                        )));
                    }
                }
                return Some(changed);
            }
            Err(error) => {
                diagnostics::error("library", format_args!("File maintenance failed: {error}"));
                self.error = Some(format!("{}: {error}", job.failed(lang)));
            }
        }
        Some(false)
    }

    pub(crate) fn view(&self, app: &App, settings: &Settings, can_run: bool) -> El {
        let kit = &app.kit;
        let lang = settings.language();
        let mut body = col().w_full().gap(8.0)
            .child(text(lang.tr("Missing files", "Fichiers manquants", "Archivos faltantes"))
                .font(kit.ty.body_medium).color(kit.c.text_base))
            .child(copy(lang.tr(
                "Check the audio paths saved in the library and broadcast queue.",
                "Vérifiez les chemins audio enregistrés dans la bibliothèque et la file de diffusion.",
                "Verifica las rutas de audio guardadas en la biblioteca y en la cola de difusión.",
            ), kit))
            .child(row().gap(8.0).flex_wrap().child(
                action(lang.tr("Check files", "Vérifier les fichiers", "Verificar archivos"))
                    .disabled(!can_run).on_press(check).build(kit).key("repair-check")
            ).child(
                action(lang.tr("Repair automatically", "Réparer automatiquement", "Reparar automáticamente"))
                    .variant(ButtonVariant::Outline)
                    .disabled(!can_run).on_press(automatic).build(kit).key("repair-automatic")
            ));
        if let Some((job, _)) = &self.job {
            body = body.child(
                row()
                    .gap(8.0)
                    .center_y()
                    .child(Spinner::new().build(kit))
                    .child(copy(job.running(lang), kit)),
            );
        }
        if let Some(error) = &self.error {
            body = body.child(copy(error, kit).color(kit.c.danger.fg));
        }
        if let Some(report) = &self.report {
            body = body.child(report.view(app, settings, can_run));
        }
        body.into()
    }
}

impl Report {
    fn set_candidates(&mut self, search: Search) {
        let unique: std::collections::HashSet<_> = search.unique().map(|(old, _)| old).collect();
        for item in &mut self.items {
            let manual_selected = item
                .manual
                .as_ref()
                .is_some_and(|path| item.replacement() == Some(path));
            item.probable = search.has_probable_match(&item.issue.path);
            item.candidates = search
                .suggestions(&item.issue.path)
                .into_iter()
                .flatten()
                .cloned()
                .collect();
            item.selected = unique.contains(&item.issue.path).then_some(0);
            if let Some(path) = &item.manual {
                if !item.candidates.contains(path) {
                    item.candidates.push(path.clone());
                }
                if manual_selected {
                    item.selected = item
                        .candidates
                        .iter()
                        .position(|candidate| candidate == path);
                }
            }
            item.needs_choice = !item.candidates.is_empty()
                && (item.probable
                    || item.candidates.len() > 1
                    || !unique.contains(&item.issue.path) && item.manual.is_none());
        }
        self.searched = true;
        self.search_skipped = search.skipped;
        self.unreadable_roots = search.unreadable_roots;
        self.page = 0;
    }

    fn pages(&self) -> usize {
        self.items.len().div_ceil(PAGE_SIZE).max(1)
    }

    fn view(&self, app: &App, settings: &Settings, can_run: bool) -> El {
        let kit = &app.kit;
        let lang = settings.language();
        let mut body = col().gap(8.0).w_full();
        if let Some((repaired, skipped)) = self.applied {
            let summary = match lang {
                Language::English => {
                    format!("Repaired paths: {repaired} · Changes not applied: {skipped}")
                }
                Language::French => format!(
                    "Chemins réparés : {repaired} · Modifications non appliquées : {skipped}"
                ),
                Language::Spanish => {
                    format!("Rutas reparadas: {repaired} · Cambios no aplicados: {skipped}")
                }
            };
            body = body.child(copy(summary, kit));
            if skipped > 0 {
                body = body.child(copy(lang.tr(
                    "Some paths changed or became unavailable. Check the files again to update the report.",
                    "Certains chemins ont changé ou sont devenus inaccessibles. Relancez la vérification pour actualiser le rapport.",
                    "Algunas rutas cambiaron o dejaron de estar disponibles. Vuelve a verificar los archivos para actualizar el informe.",
                ), kit));
            }
        }
        if self.items.is_empty() && self.applied.is_none() {
            return body
                .child(copy(
                    lang.tr(
                        "No missing or inaccessible files.",
                        "Aucun fichier manquant ou inaccessible parmi les chemins enregistrés.",
                        "No hay archivos faltantes ni inaccesibles.",
                    ),
                    kit,
                ))
                .into();
        }
        let unavailable = self
            .items
            .iter()
            .filter(|item| item.issue.unavailable)
            .count();
        let missing = self.items.len() - unavailable;
        let pending = self
            .items
            .iter()
            .filter(|item| item.replacement().is_some())
            .count();
        let summary = match lang {
            Language::English => {
                format!("Missing paths: {missing} · Inaccessible paths: {unavailable}")
            }
            Language::French => {
                format!("Chemins manquants : {missing} · Chemins inaccessibles : {unavailable}")
            }
            Language::Spanish => {
                format!("Rutas faltantes: {missing} · Rutas inaccesibles: {unavailable}")
            }
        };
        body = body.child(
            text(summary)
                .wrap()
                .font(kit.ty.body_medium)
                .color(kit.c.text_base),
        );
        if missing > 0 {
            body = body.child(
                row()
                    .gap(8.0)
                    .flex_wrap()
                    .child(
                        action(lang.tr(
                            "Search the library",
                            "Rechercher dans la bibliothèque",
                            "Buscar en la biblioteca",
                        ))
                        .variant(ButtonVariant::Outline)
                        .disabled(!can_run)
                        .on_press(|app: &mut App| search(app, None))
                        .build(kit)
                        .key("repair-search-library"),
                    )
                    .child(
                        action(lang.tr(
                            "Search another folder…",
                            "Rechercher dans un autre dossier…",
                            "Buscar en otra carpeta…",
                        ))
                        .variant(ButtonVariant::Outline)
                        .disabled(!can_run)
                        .on_press_tx(pick_search_folder)
                        .build(kit)
                        .key("repair-search-folder"),
                    ),
            );
        }
        if self.searched && missing > 0 {
            body = body.child(copy(lang.tr(
                "A similar title and orchestra in the filename can suggest a replacement. Confirm these suggestions before applying them.",
                "Un titre et un orchestre similaires dans le nom du fichier peuvent indiquer un remplacement. Vérifiez ces suggestions avant de les appliquer.",
                "Un título y una orquesta similares en el nombre del archivo pueden sugerir un reemplazo. Confirma estas sugerencias antes de aplicarlas.",
            ), kit));
        }
        if self.searched {
            for root in &self.unreadable_roots {
                let label = lang.tr(
                    "Folder unavailable",
                    "Dossier inaccessible",
                    "Carpeta inaccesible",
                );
                body =
                    body.child(copy(format!("{label}: {}", root.display()), kit).wrap_anywhere());
            }
            if self.search_skipped > 0 {
                let label = lang.tr(
                    "Entries skipped during search",
                    "Entrées ignorées pendant la recherche",
                    "Entradas omitidas durante la búsqueda",
                );
                body = body.child(copy(format!("{label}: {}", self.search_skipped), kit));
            }
        }
        if pending > 0 {
            let label = match lang {
                Language::English => format!("Apply repairs ({pending})"),
                Language::French => format!("Appliquer les réparations ({pending})"),
                Language::Spanish => format!("Aplicar las reparaciones ({pending})"),
            };
            body = body.child(
                row().child(
                    action(&label)
                        .disabled(!can_run)
                        .on_press(apply)
                        .build(kit)
                        .key("repair-apply"),
                ),
            );
        }
        if self.pages() > 1 {
            let page = self.page + 1;
            let pages = self.pages();
            let position = match lang {
                Language::English => format!("Page {page} of {pages}"),
                Language::French => format!("Page {page} sur {pages}"),
                Language::Spanish => format!("Página {page} de {pages}"),
            };
            body = body.child(
                row()
                    .gap(8.0)
                    .center_y()
                    .flex_wrap()
                    .child(
                        small_button(lang.tr("Previous", "Précédente", "Anterior"))
                            .disabled(self.page == 0)
                            .on_press(move |app: &mut App| change_page(app, page.saturating_sub(2)))
                            .build(kit),
                    )
                    .child(text(position).font(kit.ty.ui).color(kit.c.text_muted))
                    .child(
                        small_button(lang.tr("Next", "Suivante", "Siguiente"))
                            .disabled(page == pages)
                            .on_press(move |app: &mut App| change_page(app, page))
                            .build(kit),
                    ),
            );
        }
        body.children(
            self.items
                .iter()
                .enumerate()
                .skip(self.page * PAGE_SIZE)
                .take(PAGE_SIZE)
                .map(|(index, item)| self.item_view(app, item, index, can_run)),
        )
        .into()
    }

    fn item_view(&self, app: &App, item: &Item, index: usize, can_run: bool) -> El {
        let kit = &app.kit;
        let lang = app.language();
        let issue = &item.issue;
        let status = if issue.unavailable {
            lang.tr(
                "Path inaccessible",
                "Chemin inaccessible",
                "Ruta inaccesible",
            )
        } else {
            lang.tr("Missing path", "Chemin manquant", "Ruta faltante")
        };
        let mut body = col()
            .key(format!("repair-file-{index}"))
            .gap(4.0)
            .w_full()
            .child(Divider::horizontal().build(kit));
        if !issue.titles.is_empty() {
            let titles = issue
                .titles
                .iter()
                .take(3)
                .map(String::as_str)
                .collect::<Vec<_>>()
                .join(" · ");
            let label = if issue.titles.len() > 3 {
                format!("{titles} (+{})", issue.titles.len() - 3)
            } else {
                titles
            };
            body = body.child(
                text(label)
                    .wrap_anywhere()
                    .font(kit.ty.body_medium)
                    .color(kit.c.text_base),
            );
        }
        body = body.child(copy(format!("{status}: {}", issue.path), kit).wrap_anywhere());
        if issue.unavailable {
            return body.into();
        }
        if self.searched && item.candidates.is_empty() {
            body = body.child(copy(
                lang.tr(
                    "File not found",
                    "Fichier introuvable",
                    "Archivo no encontrado",
                ),
                kit,
            ));
        }
        if let Some(path) = item.replacement() {
            let label = lang.tr("New path", "Nouveau chemin", "Nueva ruta");
            body = body.child(copy(format!("{label}: {}", path.display()), kit).wrap_anywhere());
        } else if item.needs_choice {
            body = body.child(copy(
                if item.probable {
                    lang.tr(
                        "Probable match based on the title and orchestra in the filename.",
                        "Correspondance probable d’après le titre et l’orchestre dans le nom du fichier.",
                        "Coincidencia probable según el título y la orquesta en el nombre del archivo.",
                    )
                } else {
                    lang.tr(
                        "Choose the matching file to include it in the repair.",
                        "Choisissez le fichier correspondant pour l’inclure dans la réparation.",
                        "Elige el archivo correspondiente para incluirlo en la reparación.",
                    )
                },
                kit,
            ));
        }
        let old_path = issue.path.clone();
        let mut controls = row().gap(8.0).flex_wrap().child(
            small_button(lang.tr(
                "Choose replacement file…",
                "Choisir le fichier de remplacement…",
                "Elegir el archivo de reemplazo…",
            ))
            .disabled(!can_run)
            .on_press_tx(move |app: &mut App, tx| pick_replacement(app, tx, old_path.clone()))
            .build(kit),
        );
        if item.needs_choice {
            let label = lang.tr(
                "View suggestions…",
                "Voir les suggestions…",
                "Ver sugerencias…",
            );
            controls = controls.child(
                small_button(label)
                    .disabled(!can_run)
                    .on_press_tx(move |app: &mut App, tx| {
                        if let Some(report) = &mut app.audio.repair.report {
                            report.reviewing = (report.reviewing != Some(index)).then_some(index);
                            if report.reviewing.is_some() {
                                tx.scroll_into_view("repair-candidate-0");
                            }
                        }
                    })
                    .build(kit)
                    .key(format!("repair-review-{index}")),
            );
        }
        if item.selected.is_some() {
            controls = controls.child(
                small_button(lang.tr("Exclude", "Exclure", "Excluir"))
                    .disabled(!can_run)
                    .on_press(move |app: &mut App| select_match(app, index, None))
                    .build(kit),
            );
        } else if !item.needs_choice && !item.candidates.is_empty() {
            controls = controls.child(
                small_button(lang.tr("Include", "Inclure", "Incluir"))
                    .disabled(!can_run)
                    .on_press(move |app: &mut App| select_match(app, index, Some(0)))
                    .build(kit),
            );
        }
        body = body.child(controls);
        if self.reviewing == Some(index) && can_run {
            body = body.children(item.candidates.iter().enumerate().map(|(choice, path)| {
                let selected = item.selected == Some(choice);
                let label = if selected {
                    lang.tr("Selected", "Sélectionné", "Seleccionado")
                } else {
                    lang.tr("Use this file", "Choisir ce fichier", "Elegir este archivo")
                };
                row()
                    .gap(8.0)
                    .center_y()
                    .w_full()
                    .key(format!("repair-candidate-{choice}"))
                    .child(
                        copy(path.display().to_string(), kit)
                            .wrap_anywhere()
                            .grow(1.0)
                            .min_w(0.0),
                    )
                    .child(
                        small_button(label)
                            .disabled(selected)
                            .on_press(move |app: &mut App| select_match(app, index, Some(choice)))
                            .build(kit)
                            .key(format!("repair-choose-{choice}")),
                    )
            }));
        }
        body.into()
    }
}

fn small_button(label: &str) -> rune_kit::Button {
    action(label)
        .control_size(ControlSize::Small)
        .variant(ButtonVariant::Outline)
}

fn change_page(app: &mut App, page: usize) {
    if let Some(report) = &mut app.audio.repair.report {
        report.page = page.min(report.pages() - 1);
        report.reviewing = None;
        app.open_select = None;
    }
}

fn select_match(app: &mut App, index: usize, choice: Option<usize>) {
    if let Some(report) = &mut app.audio.repair.report {
        if let Some(item) = report.items.get_mut(index) {
            item.selected = choice.filter(|choice| *choice < item.candidates.len());
        }
        report.reviewing = None;
    }
    app.open_select = None;
}

fn check(app: &mut App) {
    if !app.audio.can_reset(app) {
        return;
    }
    let Ok((_, settings)) = &app.catalog else {
        return;
    };
    let database = settings.database_path().to_owned();
    app.open_select = None;
    app.audio.repair.start(
        Job::Check,
        app.audio.waker.clone(),
        settings.language(),
        move || {
            library_repair::check(&database)
                .map(Outcome::Checked)
                .map_err(|error| error.to_string())
        },
    );
}

fn automatic(app: &mut App) {
    if !app.audio.can_reset(app) {
        return;
    }
    let Ok((_, settings)) = &app.catalog else {
        return;
    };
    let database = settings.database_path().to_owned();
    let roots = settings
        .music_directory()
        .map(Path::to_owned)
        .into_iter()
        .collect();
    app.open_select = None;
    app.audio.repair.start(
        Job::Automatic,
        app.audio.waker.clone(),
        settings.language(),
        move || {
            library_repair::automatic(&database, roots)
                .map(|(issues, search, applied)| Outcome::Automatic(issues, search, applied))
                .map_err(|error| error.to_string())
        },
    );
}

fn pick_replacement(app: &mut App, tx: &mut Tx, old_path: String) {
    let Ok((_, settings)) = &app.catalog else {
        return;
    };
    let lang = settings.language();
    let directory = Path::new(&old_path)
        .parent()
        .filter(|parent| parent.is_absolute() && parent.is_dir())
        .or_else(|| settings.music_directory())
        .map(Path::to_owned);
    tx.open_file(
        FileDialogOptions {
            title: lang
                .tr(
                    "Choose the replacement file",
                    "Choisir le fichier de remplacement",
                    "Elegir el archivo de reemplazo",
                )
                .into(),
            directory,
            ..Default::default()
        },
        move |app: &mut App, result, _| {
            if !app.audio.can_reset(app) {
                return;
            }
            match result {
                Ok(Some(path))
                    if crate::audio::is_audio(&path)
                        && path.is_file()
                        && path.to_str().is_some() =>
                {
                    let repair = &mut app.audio.repair;
                    if let Some(report) = &mut repair.report {
                        if let Some(item) = report
                            .items
                            .iter_mut()
                            .find(|item| item.issue.path == old_path)
                        {
                            let selected = item
                                .candidates
                                .iter()
                                .position(|candidate| *candidate == path)
                                .unwrap_or_else(|| {
                                    item.candidates.push(path.clone());
                                    item.candidates.len() - 1
                                });
                            item.manual = Some(path);
                            item.selected = Some(selected);
                            item.needs_choice = item.probable || item.candidates.len() > 1;
                        }
                    }
                    repair.error = None;
                }
                Ok(Some(_)) => {
                    app.audio.repair.error = Some(
                        lang.tr(
                            "Choose an accessible audio file.",
                            "Choisissez un fichier audio accessible.",
                            "Elige un archivo de audio accesible.",
                        )
                        .into(),
                    )
                }
                Ok(None) => {}
                Err(error) => {
                    app.audio.repair.error = Some(format!(
                        "{}: {error}",
                        lang.tr(
                            "Could not choose a file",
                            "Impossible de choisir un fichier",
                            "No se pudo elegir un archivo",
                        )
                    ))
                }
            }
        },
    );
}

fn pick_search_folder(app: &mut App, tx: &mut Tx) {
    let Ok((_, settings)) = &app.catalog else {
        return;
    };
    let lang = settings.language();
    tx.open_folder(
        FileDialogOptions {
            title: lang
                .tr(
                    "Choose a folder to search",
                    "Choisir un dossier où rechercher",
                    "Elegir una carpeta para buscar",
                )
                .into(),
            directory: settings.music_directory().map(Path::to_owned),
            ..Default::default()
        },
        move |app: &mut App, result, _| match result {
            Ok(Some(folder)) => search(app, Some(folder)),
            Ok(None) => {}
            Err(error) => {
                let label = lang.tr(
                    "Could not choose a folder",
                    "Impossible de choisir un dossier",
                    "No se pudo elegir una carpeta",
                );
                app.audio.repair.error = Some(format!("{label}: {error}"));
            }
        },
    );
}

fn search(app: &mut App, folder: Option<PathBuf>) {
    if !app.audio.can_reset(app) {
        return;
    }
    let (Ok((_, settings)), Some(report)) = (&app.catalog, &app.audio.repair.report) else {
        return;
    };
    let issues: Vec<_> = report.items.iter().map(|item| item.issue.clone()).collect();
    let roots = settings
        .music_directory()
        .map(Path::to_owned)
        .into_iter()
        .chain(folder)
        .collect::<Vec<_>>();
    app.open_select = None;
    app.audio.repair.start(
        Job::Search,
        app.audio.waker.clone(),
        settings.language(),
        move || Ok(Outcome::Searched(library_repair::search(roots, &issues))),
    );
}

fn apply(app: &mut App) {
    if !app.audio.can_reset(app) {
        return;
    }
    let (Ok((_, settings)), Some(report)) = (&app.catalog, &app.audio.repair.report) else {
        return;
    };
    let replacements = report
        .items
        .iter()
        .filter_map(|item| Some((item.issue.path.clone(), item.replacement()?.clone())))
        .collect::<Vec<_>>();
    if replacements.is_empty() {
        return;
    }
    let database = settings.database_path().to_owned();
    app.open_select = None;
    app.audio.repair.start(
        Job::Apply,
        app.audio.waker.clone(),
        settings.language(),
        move || {
            library_repair::apply(&database, replacements)
                .map(Outcome::Applied)
                .map_err(|error| error.to_string())
        },
    );
}
