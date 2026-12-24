use super::*;
use crate::{catalog, library::roots};
use std::{error::Error, fs};

struct Configured {
    root: PathBuf,
    outside: Vec<PathBuf>,
}

#[derive(Default)]
pub(super) struct State {
    pub(super) enabled: bool,
    draft: [Option<PathBuf>; 2],
    pending: Option<[bool; 2]>,
    worker: Option<Receiver<Result<Configured, String>>>,
    migration: Vec<PathBuf>,
}

impl State {
    pub(super) fn startup() -> Self {
        Self {
            enabled: true,
            pending: Some([false, false]),
            ..Default::default()
        }
    }
    pub(super) fn busy(&self) -> bool {
        self.worker.is_some() || !self.migration.is_empty()
    }
}

impl App {
    pub(crate) fn with_libraries(mut self) -> Self {
        self.audio.folders = State::startup();
        self
    }
}

fn configure(
    database: &Path,
    old: Option<PathBuf>,
    root: PathBuf,
) -> Result<Configured, Box<dyn Error>> {
    fs::read_dir(&root)?;
    let plan = old
        .as_ref()
        .map(|old| FolderPlan::prepare(database, old, &root))
        .transpose()?;
    let mut db = catalog::connect(database)?;
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    if roots::cortinas(&tx)? != old {
        return Err("Folder changed".into());
    }
    if let Some(plan) = plan {
        if !plan.current(&tx)? {
            return Err("Conflicting files".into());
        }
        plan.write(&tx)?;
    }
    let outside = if old.is_none() {
        roots::outside(&tx, &root)?
    } else {
        Vec::new()
    };
    tx.execute(
        "INSERT OR REPLACE INTO settings(key,value) VALUES ('cortina_directory',?1)",
        [root.to_str().ok_or("Invalid path")?],
    )?;
    tx.commit()?;
    Ok(Configured { root, outside })
}

fn run(app: &mut App, job: impl FnOnce() -> Result<Configured, Box<dyn Error>> + Send + 'static) {
    let (send, recv) = mpsc::channel();
    app.audio.folders.worker = Some(recv);
    let wake = app.audio.waker.clone();
    thread::spawn(move || {
        let _ = send.send(job().map_err(|e| e.to_string()));
        if let Some(wake) = wake {
            wake();
        }
    });
}

fn choose(app: &mut App, path: PathBuf, create: bool) {
    let Ok((_, s)) = &app.catalog else { return };
    let Some(music) = s.music_directory() else {
        return;
    };
    let result = (|| -> Result<PathBuf, Box<dyn Error>> {
        if create {
            fs::read_dir(music)?;
            if !path.exists() {
                fs::create_dir(&path)?;
            }
        }
        let root = path.canonicalize()?;
        s.validate_roots(music, &root)?;
        Ok(root)
    })();
    match result {
        Err(e) => app.error = Some((s.language().settings(), e.to_string())),
        Ok(root) => {
            let db = s.database_path().to_owned();
            let old = s.cortina_directory.clone();
            run(app, move || configure(&db, old, root));
        }
    }
}

fn pick(app: &mut App, tx: &mut Tx) {
    let Ok((_, s)) = &app.catalog else { return };
    tx.open_folder(
        FileDialogOptions {
            title: s
                .language()
                .tr(
                    "Cortina folder",
                    "Dossier de cortinas",
                    "Carpeta de cortinas",
                )
                .into(),
            directory: s
                .music_directory()
                .filter(|p| p.is_dir())
                .map(Path::to_owned),
            ..Default::default()
        },
        |app: &mut App, result, _| match result {
            Ok(Some(path)) => choose(app, path, false),
            Err(e) => app.error = Some((app.language().settings(), e.to_string())),
            _ => (),
        },
    );
}

pub(crate) fn poll(app: &mut App, tx: &mut Tx) -> bool {
    let state = &mut app.audio.folders;
    let Ok((catalog, s)) = &mut app.catalog else {
        return false;
    };
    if let Some(worker) = &state.worker {
        let result = match worker.try_recv() {
            Ok(r) => r,
            Err(TryRecvError::Empty) => {
                tx.wake_after(Duration::from_millis(100));
                return false;
            }
            Err(e) => Err(e.to_string()),
        };
        state.worker = None;
        match result {
            Ok(done) => {
                s.cortina_directory = Some(done.root);
                state.migration = done.outside;
                state.pending = Some([state.pending.is_some() && s.startup_scans[0], true]);
                if let Err(e) = s.refresh_local_tracks(catalog) {
                    app.error = Some((s.language().settings(), e.to_string()));
                }
                app.tracks_imported();
                tx.wake_after(Duration::ZERO);
            }
            Err(message) => app.error = Some((s.language().settings(), message)),
        }
        return true;
    }
    if state.busy() || state.pending.is_none() {
        return false;
    }
    let (Some(music), Some(cortinas)) = (s.music_directory(), s.cortina_directory.as_deref())
    else {
        return false;
    };
    let mut selected = state.pending.take().unwrap();
    if selected == [false, false] {
        selected = s.startup_scans;
    }
    for (i, p) in [music, cortinas].into_iter().enumerate() {
        if fs::read_dir(p).is_err() {
            selected[i] = false;
            app.audio.operation_notices.push_notice(
                s.language()
                    .tr(
                        "Folder unavailable",
                        "Dossier indisponible",
                        "Carpeta no disponible",
                    )
                    .into(),
                Some(p.display().to_string()),
                ui::NoticeKind::Warning,
            );
        }
    }
    if selected.contains(&true) {
        scan_selected(app, tx, selected);
    }
    true
}

pub(super) fn controls(app: &App, s: &Settings, kit: &Kit) -> El {
    let l = s.language();
    let toggle = |index: usize| {
        Switch::new(s.startup_scans[index])
            .label(l.tr(
                "Scan at startup",
                "Analyser au démarrage",
                "Analizar al iniciar",
            ))
            .standard()
            .on_toggle(move |app: &mut App| {
                if let Ok((_, s)) = &mut app.catalog {
                    if let Err(e) = s.toggle_scan(index) {
                        app.error = Some((l.settings(), e.to_string()));
                    }
                }
            })
            .build(kit)
    };
    let progress = |index| match &app.audio.scan {
        Some(LibraryScan::Running { folder, progress, .. }) if *folder == index => {
            Some(library_scan_progress(index, *progress, l, kit))
        }
        _ => None,
    };
    col()
        .gap(8.0)
        .child(toggle(0))
        .children(progress(0))
        .child(app.divider(kit, Divider::horizontal()))
        .child(
            text(l.tr(
                "Cortina library folder",
                "Dossier de la bibliothèque de cortinas",
                "Carpeta de la biblioteca de cortinas",
            ))
            .font(kit.ty.body_medium)
            .color(kit.c.text_base),
        )
        .children(
            s.cortina_directory
                .as_ref()
                .map(|p| copy(p.display().to_string(), kit).wrap_anywhere()),
        )
        .child(
            row().child(
                action(l.tr(
                    "Change cortina folder",
                    "Changer de dossier de cortinas",
                    "Cambiar carpeta de cortinas",
                ))
                .disabled(!app.audio.can_pick_folder(app) || s.music_directory().is_none())
                .on_press_tx(pick)
                .build(kit),
            ),
        )
        .child(toggle(1))
        .children(progress(1))
}

pub(crate) fn required(app: &App) -> bool {
    let state = &app.audio.folders;
    state.enabled
        && (state.busy()
            || app
                .catalog
                .as_ref()
                .is_ok_and(|(_, s)| match (s.music_directory(), &s.cortina_directory) {
                    (None, None) => !s.folders_deferred,
                    (Some(_), Some(_)) => false,
                    _ => true,
                }))
}

fn pick_initial(app: &mut App, tx: &mut Tx, index: usize, title: &'static str) {
    tx.open_folder(
        FileDialogOptions {
            title: title.into(),
            directory: app.audio.folders.draft[index].clone(),
            ..Default::default()
        },
        move |app: &mut App, result, _| {
            let path = match result {
                Ok(None) => return,
                Ok(Some(p)) => p.canonicalize(),
                Err(e) => {
                    app.error = Some((title, e.to_string()));
                    return;
                }
            };
            let Ok((_, s)) = &app.catalog else { return };
            let mut draft = app.audio.folders.draft.clone();
            let result = (|| -> Result<(), Box<dyn Error>> {
                let path = path?;
                fs::read_dir(&path)?;
                draft[index] = Some(path);
                if let [Some(music), Some(cortinas)] = &draft {
                    s.validate_roots(music, cortinas)?;
                }
                Ok(())
            })();
            match result {
                Ok(()) => app.audio.folders.draft = draft,
                Err(e) => app.error = Some((title, e.to_string())),
            }
        },
    );
}

fn defer(app: &mut App) {
    let Ok((_, s)) = &mut app.catalog else { return };
    match s.write("folders_deferred", "true") {
        Ok(()) => {
            s.folders_deferred = true;
            app.audio.folders.draft = [None, None];
        }
        Err(e) => app.error = Some((s.language().settings(), e.to_string())),
    }
}

fn start(app: &mut App, tx: &mut Tx) {
    let [Some(music), Some(cortinas)] = app.audio.folders.draft.clone() else { return };
    let Ok((_, s)) = &mut app.catalog else { return };
    if let Err(e) = s.initialize_folders(music, cortinas) {
        app.error = Some((s.language().settings(), e.to_string()));
        return;
    }
    app.audio.folders.draft = [None, None];
    app.audio.folders.pending = Some([true, true]);
    app.discovery_files_changed();
    tx.wake_after(Duration::ZERO);
}

const FLOW: Icon = Icon::svg("folder-to-library", r#"<svg viewBox="0 0 32 32">
    <path d="M3 16h26m-6-6 6 6-6 6"
        fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/>
</svg>"#);

fn initial_dialog(app: &App, kit: &Kit, layers: &mut Vec<El>) {
    let l = app.language();
    let title = l.tr("Where is your music?", "Où se trouve votre musique ?", "¿Dónde está tu música?");
    let draft = &app.audio.folders.draft;
    let mut body = col().gap(10.).padding(16.)
        .child(text(title).font(rune::TextStyle::new(21., 650.)).color(kit.c.text_base).wrap())
        .child(copy(l.tr(
            "Choose both folders. Tandas Libre also scans their subfolders.",
            "Choisissez les deux dossiers. Tandas Libre analyse aussi leurs sous-dossiers.",
            "Elige las dos carpetas. Tandas Libre también analiza sus subcarpetas.",
        ), kit).wrap());
    for (index, (name, example, tab)) in [
        (l.tr("Music library", "Bibliothèque musicale", "Biblioteca musical"),
         "Tangos, valses, milongas", "Tangos"),
        (l.tr("Cortina folder", "Dossier de cortinas", "Carpeta de cortinas"),
         l.tr("Music between tandas", "Musique entre les tandas", "Música entre tandas"), "Cortinas"),
    ].into_iter().enumerate() {
        let (label, color) = if draft[index].is_some() {
            (l.tr("Change", "Modifier", "Cambiar"), Color::srgb(0x208447))
        } else {
            (l.tr("Choose", "Choisir", "Elegir"), Color::srgb(0xb56321))
        };
        let ink = contrasting_tint(color, kit.c.layer_01, 4.5);
        body = body.child(app.divider(kit, Divider::horizontal()))
            .child(row().center_y().gap(8.)
                .child(icon(&FOLDER_ICON, 26.).color(ink))
                .child(col().grow(1.).min_w(0.).gap(2.)
                    .child(text(name).font(kit.ty.body_medium).color(kit.c.text_base).wrap())
                    .child(copy(example, kit).wrap()))
                .child(icon(&FLOW, 24.).color(ink))
                .child(text(tab).font(kit.ty.body_medium).color(ink).w(66.))
                .child(action(label).variant(ButtonVariant::Outline)
                    .on_press_tx(move |app, tx| pick_initial(app, tx, index, name))
                    .build(kit).label(format!("{label} : {name}")).key(["setup-music", "setup-cortinas"][index])))
            .children(draft[index].as_ref().map(|p| copy(p.display().to_string(), kit)
                .wrap_anywhere().key(["setup-music-path", "setup-cortinas-path"][index])));
    }
    body = body.child(copy(l.tr(
        "The cortina folder can also be inside your music folder. Its tracks will appear under Cortinas.",
        "Le dossier de cortinas peut aussi se trouver dans le dossier musical. Ses morceaux apparaîtront dans Cortinas.",
        "La carpeta de cortinas también puede estar dentro de la carpeta musical. Sus temas aparecerán en Cortinas.",
    ), kit).wrap());
    let actions = row().gap(8.).flex_wrap()
        .child(action(l.tr("Set up later", "Configurer plus tard", "Configurar más tarde"))
            .variant(ButtonVariant::Ghost).on_press(defer).build(kit).key("setup-later"))
        .child(action(l.tr("Scan my library", "Analyser ma bibliothèque", "Analizar mi biblioteca"))
            .variant(ButtonVariant::Submit).disabled(draft.iter().any(Option::is_none))
            .on_press_tx(start).build(kit).default_button().key("setup-scan"));
    Dialog::new("library-setup", title).open(true).header(false).width(564.).fit().click_outside(false)
        .body_scrollable(true).child(body).footer(actions).on_close(defer).build(kit, layers);
}

pub(crate) fn dialog(app: &App, layers: &mut Vec<El>) {
    let state = &app.audio.folders;
    let Ok((_, s)) = &app.catalog else { return };
    let l = s.language();
    let kit = &app.dialog_kit();
    if !state.busy() && s.music_directory().is_none() && s.cortina_directory.is_none() {
        return initial_dialog(app, kit, layers);
    }
    let title = l.tr(
        "Library setup",
        "Configuration des bibliothèques",
        "Configuración de bibliotecas",
    );
    let mut body = col()
        .gap(12.0)
        .padding(16.0)
        .child(text(title).font(kit.ty.body_medium).color(kit.c.text_base));
    let mut actions = row().gap(8.0).flex_wrap();
    if state.worker.is_some() {
        body = body.child(crate::loading::dancers(kit)).child(copy(
            l.tr(
                "Checking files",
                "Vérification des fichiers",
                "Verificando archivos",
            ),
            kit,
        ));
    } else if !state.migration.is_empty() {
        let count = state.migration.len();
        body = body.child(
            copy(
                format!(
                    "{} : {count}. {}",
                    l.tr(
                        "Cortinas outside the folder",
                        "Cortinas hors du dossier",
                        "Cortinas fuera de la carpeta"
                    ),
                    l.tr(
                        "Move available files and keep their subfolders?",
                        "Déplacer les fichiers disponibles en conservant leurs sous-dossiers ?",
                        "¿Mover los archivos disponibles conservando las subcarpetas?"
                    )
                ),
                kit,
            )
            .wrap(),
        );
        actions = actions
            .child(
                action(l.tr(
                    "Keep in place",
                    "Conserver les emplacements",
                    "Mantener ubicaciones",
                ))
                .on_press(|app: &mut App| app.audio.folders.migration.clear())
                .build(kit),
            )
            .child(
                action(l.tr("Move cortinas", "Déplacer les cortinas", "Mover cortinas"))
                    .variant(ButtonVariant::Outline)
                    .on_press(|app: &mut App| {
                        let Ok((_, s)) = &app.catalog else { return };
                        let (Some(music), Some(root)) = (
                            s.music_directory().map(Path::to_owned),
                            s.cortina_directory.clone(),
                        ) else {
                            return;
                        };
                        let db = s.database_path().to_owned();
                        let paths = std::mem::take(&mut app.audio.folders.migration);
                        run(app, move || {
                            roots::migrate(&db, &music, &root, paths)?;
                            Ok(Configured {
                                root,
                                outside: vec![],
                            })
                        });
                    })
                    .build(kit),
            );
    } else if let Some(music) = s.music_directory() {
        if s.cortina_directory.is_some() {
            return;
        }
        let path = music.join("Cortinas");
        body = body.child(copy(l.tr(
            "Choose a cortina folder or create one here. Audio files in subfolders will also be added.",
            "Choisissez un dossier de cortinas ou créez-le ici. Les fichiers audio des sous-dossiers seront aussi ajoutés.",
            "Elige una carpeta de cortinas o créala aquí. También se añadirán los archivos de audio de las subcarpetas.",
        ),kit).wrap()).child(copy(path.display().to_string(),kit).wrap_anywhere());
        actions = actions
            .child(
                action(l.tr(
                    "Choose existing folder",
                    "Choisir un dossier existant",
                    "Elegir carpeta existente",
                ))
                .on_press_tx(pick)
                .build(kit),
            )
            .child(
                action(l.tr(
                    "Create Cortinas folder",
                    "Créer un dossier Cortinas",
                    "Crear carpeta Cortinas",
                ))
                .variant(ButtonVariant::Outline)
                .on_press(move |app: &mut App| choose(app, path.clone(), true))
                .build(kit)
                .key("create-cortinas"),
            );
    } else {
        actions = actions.child(
            action(l.tr(
                "Choose music folder",
                "Choisir le dossier musical",
                "Elegir carpeta musical",
            ))
            .on_press_tx(pick_folder)
            .build(kit)
            .key("setup-music"),
        );
    }
    Dialog::new("library-setup", title)
        .open(true)
        .header(false)
        .width(536.0)
        .fit()
        .child(body.child(actions))
        .build(kit, layers);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::Language;

    #[test]
    fn setup_and_restart_scan_only_enabled_roots() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let db = base.join("test.sqlite");
        catalog::seed_user_tracks(&db, &[]).unwrap();
        let launch = || {
            let app = App::new(catalog::open(&db)).with_libraries();
            rune::App::new(ui::spec())
                .init(move || app)
                .headless_runtime((640., 480.), rune::Env::default())
        };
        let click = |rt: &mut rune::Runtime<App>, key: &str| {
            let (x, y) = rt.find(key).unwrap();
            rt.pointer_move(x, y);
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.3);
        };
        let finish = |rt: &mut rune::Runtime<App>| {
            let start = Instant::now();
            for _ in 0..500 {
                rt.frame(0.1);
                if matches!(rt.state.audio.scan, Some(LibraryScan::Finished(Ok(_)))) {
                    return;
                }
                thread::sleep(Duration::from_millis(10));
            }
            panic!("scan failed after {:?}", start.elapsed());
        };
        let mut rt = launch();
        rt.frame(0.);
        click(&mut rt, "setup-music");
        rt.resolve_file_dialog(Some(base.clone())).unwrap();
        rt.frame(0.3);
        click(&mut rt, "setup-scan");
        assert!(rt.state.catalog.as_ref().unwrap().1.music_directory().is_none());
        fs::create_dir(base.join("Cortinas")).unwrap();
        fs::write(base.join("Cortinas/intro.mp3"), b"intro").unwrap();
        fs::write(base.join("tango.mp3"), b"tango").unwrap();
        click(&mut rt, "setup-cortinas");
        rt.resolve_file_dialog(Some(base.join("Cortinas"))).unwrap();
        rt.frame(0.3);
        click(&mut rt, "setup-scan");
        finish(&mut rt);
        assert!(!required(&rt.state));
        let tracks = &rt.state.catalog.as_ref().unwrap().0.music_tracks;
        assert_eq!(tracks.len(), 2);
        assert_eq!(tracks.iter().filter(|t| t.is_cortina).count(), 1);
        assert!(matches!(rt.state.audio.bpm_scan, bpm::Scan::Offered));
        click(&mut rt, "toast-region/bpm-offer/bpm-later");
        assert!(matches!(rt.state.audio.bpm_scan, bpm::Scan::Idle));
        drop(rt);
        fs::write(base.join("Cortinas/test.mp3"), b"clip").unwrap();
        fs::write(base.join("other.mp3"), b"music").unwrap();
        let mut rt = launch();
        rt.frame(0.3);
        assert!(rt.state.audio.scan.is_none());
        assert_eq!(rt.state.catalog.as_ref().unwrap().0.music_tracks.len(), 2);
        rt.update(|app, _| app.catalog.as_mut().unwrap().1.toggle_scan(1).unwrap());
        drop(rt);
        let mut rt = launch();
        finish(&mut rt);
        let tracks = &rt.state.catalog.as_ref().unwrap().0.music_tracks;
        assert_eq!(tracks.len(), 3);
        assert_eq!(tracks.iter().filter(|t| t.is_cortina).count(), 2);
        click(&mut rt, "toast-region/bpm-offer/bpm-missing");
        assert!(rt.state.audio.management_open());
        assert!(matches!(rt.state.audio.bpm_scan,
            bpm::Scan::Running { operation: bpm::Operation::Missing, .. }
            | bpm::Scan::Finished { operation: bpm::Operation::Missing, .. }));
        drop(rt);
        fs::rename(base.join("Cortinas"), base.join("offline")).unwrap();
        let mut rt = launch();
        rt.frame(0.3);
        assert!(!required(&rt.state));
        assert_eq!(rt.state.catalog.as_ref().unwrap().0.music_tracks.len(), 3);
    }

    #[test]
    fn nested_roots_keep_separate_copies_and_manual_choices() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let db = base.join("test.sqlite");
        catalog::seed_user_tracks(&db, &[]).unwrap();
        let music = base.join("music");
        let root = music.join("Breaks");
        fs::create_dir_all(root.join("Jazz")).unwrap();
        let file = root.join("Jazz/a.mp3");
        fs::write(&file, b"same audio").unwrap();
        let (_, mut settings) = catalog::open(&db).unwrap();
        settings.set_music_directory(music.clone()).unwrap();
        assert!(settings.validate_roots(&music, &music).is_err());
        assert_eq!(settings.startup_scans, [false, false]);
        settings.toggle_scan(0).unwrap();
        settings.toggle_scan(1).unwrap();
        let scan = |p: &Path| library::scan(&db, p, Language::English).unwrap();
        assert_eq!(scan(&music).added, 1);
        configure(&db, None, root.clone()).unwrap();
        fs::copy(&file, music.join("a.mp3")).unwrap();
        assert_eq!(scan(&music).added, 1);
        assert_eq!(scan(&root).existing, 1);
        let (catalog, mut s) = catalog::open(&db).unwrap();
        assert_eq!(s.startup_scans, [true, true]);
        assert_eq!(catalog.music_tracks.len(), 2);
        let track = catalog.music_tracks.iter().find(|t| t.is_cortina).unwrap();
        assert_eq!(track.file_path.as_deref(), Some(file.as_path()));
        crate::track_edit::set_cortina_status(&mut s.db, &[track.id], false, Language::English)
            .unwrap();
        assert_eq!(scan(&root).existing, 1);
        let moved = base.join("moved");
        fs::rename(&music, &moved).unwrap();
        s.relocate_music(FolderPlan::prepare(&db,&music,&moved).unwrap()).unwrap();
        let root = moved.join("Breaks");
        assert_eq!(s.cortina_directory.as_ref(),Some(&root));
        assert_eq!(scan(&moved).existing,1);
        let other = base.join("External");
        fs::rename(&root, &other).unwrap();
        configure(&db, Some(root), other.clone()).unwrap();
        assert_eq!(scan(&other).existing, 1);
        fs::remove_file(other.join("Jazz/a.mp3")).unwrap();
        assert_eq!(scan(&other).missing, 1);
        let (updated, _) = catalog::open(&db).unwrap();
        assert_eq!(updated.music_tracks.len(), 2);
        assert!(
            !updated
                .music_tracks
                .iter()
                .find(|t| t.id == track.id)
                .unwrap()
                .is_cortina
        );
    }

    #[test]
    fn migration_requires_confirmation_and_never_overwrites() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let db = base.join("test.sqlite");
        catalog::seed_user_tracks(&db, &[]).unwrap();
        let music = base.join("music");
        let root = base.join("Breaks");
        let relative = "Cortinas/Jazz/a.mp3";
        let old = music.join(relative);
        let new = root.join(relative);
        fs::create_dir_all(old.parent().unwrap()).unwrap();
        fs::create_dir_all(new.parent().unwrap()).unwrap();
        fs::write(&old, b"original").unwrap();
        let (_, mut settings) = catalog::open(&db).unwrap();
        settings.set_music_directory(music.clone()).unwrap();
        library::scan(&db, &music, Language::English).unwrap();
        let proposal = configure(&db, None, root.clone()).unwrap();
        assert_eq!(proposal.outside, vec![old.clone()]);
        fs::write(&new, b"other").unwrap();
        assert!(roots::migrate(&db, &music, &root, proposal.outside.clone()).is_err());
        assert_eq!(fs::read(&new).unwrap(), b"other");
        assert!(old.is_file());
        fs::remove_file(&new).unwrap();
        roots::migrate(&db, &music, &root, proposal.outside).unwrap();
        assert!(!old.exists());
        assert_eq!(fs::read(&new).unwrap(), b"original");
        assert_eq!(
            library::scan(&db, &root, Language::English)
                .unwrap()
                .existing,
            1
        );
    }
}
