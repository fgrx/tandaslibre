use super::*;

pub(crate) fn title(l: Language) -> &'static str {
    l.tr("Guided tour", "Visite guidée", "Visita guiada")
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
    Settings,
    Tab(Tab),
    Sound,
    Karaoke,
}

const STEPS: [Step; 8] = [
    Step::Settings,
    Step::Tab(Tab::Database),
    Step::Tab(Tab::Music),
    Step::Tab(Tab::Cortinas),
    Step::Tab(Tab::Tandas),
    Step::Tab(Tab::Broadcast),
    Step::Sound,
    Step::Karaoke,
];

impl Step {
    fn content(self, l: Language) -> (&'static str, &'static str) {
        match self {
            Self::Settings => (l.settings(), l.tr(
                "After the tour, choose your music and cortina folders. In Settings, you can change them and select your audio outputs.",
                "Après la visite, choisissez vos dossiers de musique et de cortinas. Dans les paramètres, vous pourrez les modifier et choisir vos sorties audio.",
                "Después de la visita, elige tus carpetas de música y cortinas. En los ajustes podrás cambiarlas y elegir las salidas de audio.")),
            Self::Tab(tab) => (tab_label(tab, l), match tab {
                Tab::Database => l.tr(
                    "Explore the repertoire of tango orchestras to find hidden gems for your tandas and DJ sets. Search by title or singer, even before adding your music.",
                    "Parcourez le répertoire des orchestres de tango pour dénicher des pépites qui compléteront vos tandas et vos sets de DJ. Recherchez un titre ou un chanteur, même sans avoir ajouté votre musique.",
                    "Explora el repertorio de las orquestas de tango y descubre joyas para tus tandas y sesiones de DJ. Busca un título o un cantante incluso antes de añadir tu música."),
                Tab::Music => l.tr(
                    "Tracks added here count as dance music, including tangos, valses, milongas, foxtrots and neo-tango. Rate your favourites and organise them into playlists. Click the headphones to preview a track.",
                    "Les morceaux ajoutés ici sont classés comme morceaux de danse : tangos, valses, milongas, foxtrots, néo-tango, etc. Notez vos favoris et classez-les en playlists. Cliquez sur le casque pour préécouter un titre.",
                    "Los temas que añadas aquí se clasifican como música para bailar: tangos, valses, milongas, foxtrots, neotango y más. Puntúa tus favoritos y organízalos en listas. Pulsa los auriculares para escuchar un tema en privado."),
                Tab::Cortinas => l.tr(
                    "Tracks added here are classified as cortinas, the music you play between tandas. You can also mark an existing track as a cortina to see it here.",
                    "Les morceaux ajoutés ici sont classés comme cortinas, la musique qui sépare les tandas. Vous pouvez aussi marquer un morceau existant comme cortina pour le retrouver ici.",
                    "Los temas que añadas aquí se clasifican como cortinas, la música que separa las tandas. También puedes marcar un tema existente como cortina para verlo aquí."),
                Tab::Tandas => l.tr(
                    "Select tracks in Tangos to create a tanda. Then build your milonga by fitting tandas together like LEGO bricks.",
                    "Sélectionnez des morceaux dans Tangos pour créer une tanda. Assemblez ensuite vos tandas comme des briques de LEGO pour construire votre bal.",
                    "Selecciona temas en Tangos para crear una tanda. Después, combina tus tandas como piezas de LEGO para armar tu milonga."),
                Tab::Broadcast => l.tr(
                    "Plan your milonga with individual tracks, tandas and cortinas. Drag tracks to change their order, then adjust fades and pauses in the side panel.",
                    "Créez ici le plan de votre bal à partir de morceaux, de tandas et de cortinas. Glissez les morceaux pour changer leur ordre, puis réglez le fondu et les pauses dans le panneau latéral.",
                    "Planifica tu milonga con temas sueltos, tandas y cortinas. Arrastra los temas para cambiar el orden y ajusta el fundido y las pausas en el panel lateral."),
            }),
            Self::Sound => (crate::track_edit::tour_labels(l)[0], l.tr(
                "Analyse the signal to improve the sound of your recordings and automatically reduce background noise.",
                "Analysez le signal pour améliorer la qualité sonore de vos morceaux et réduire automatiquement les bruits de fond.",
                "Analiza la señal para mejorar la calidad de tus grabaciones y reducir automáticamente el ruido de fondo.")),
            Self::Karaoke => (crate::track_edit::tour_labels(l)[1], l.tr(
                "AI automatically separates the vocals from the backing track. Transcribe and translate the lyrics, then show them in sync on a second screen.",
                "L’IA sépare automatiquement la voix de l’accompagnement. Transcrivez et traduisez les paroles, puis affichez-les en rythme sur un second écran.",
                "La IA separa automáticamente la voz del acompañamiento. Transcribe y traduce la letra y muéstrala sincronizada en una segunda pantalla.")),
        }
    }
}

pub(super) struct Tour {
    origin: Tab,
    selection: Option<music_ui::TourSelection>,
    // Welcome, then the numbered steps, then the choice of a first action.
    page: usize,
    error: Option<String>,
}

pub(crate) fn open(app: &mut App) {
    if app.catalog.is_ok() && app.tour.is_none() {
        let mut tour = Tour::new(app.active_tab);
        tour.selection = Some(app.music.tour_selection());
        app.tour = Some(tour);
    }
}

// Keep editors and settings intact beneath the tour. Normal tab selection closes them.
fn show(app: &mut App, tab: Tab) {
    if app.active_tab != tab {
        app.active_tab = tab;
        if tab.is_music_library() {
            music_ui::load_playlists(app);
        } else if tab == Tab::Tandas {
            crate::tandas::load(app);
        }
    }
}

fn close(app: &mut App) {
    if let Some(tour) = app.tour.take() {
        show(app, tour.origin);
        if let Some(selection) = tour.selection {
            app.music.restore_tour_selection(selection);
        }
    }
}

fn navigate(app: &mut App, delta: isize) {
    if delta > 0 && app.tour.as_ref().is_some_and(|t| t.page == STEPS.len())
        && crate::audio_ui::folders::required(app)
    {
        close(app);
        return;
    }
    let Some(tour) = &mut app.tour else { return };
    tour.page = tour.page.saturating_add_signed(delta).min(STEPS.len() + 1);
    let tab = match tour.step() {
        Some(Step::Tab(tab)) => tab,
        Some(Step::Sound | Step::Karaoke) => Tab::Music,
        _ => tour.origin,
    };
    show(app, tab);
}

pub(super) fn key(app: &mut App, event: &KeyEvent, tx: &mut Tx) -> bool {
    if event.mods != Mods::default() {
        return event.is_command(',');
    }
    match event.key {
        Key::Escape => close(app),
        Key::Left | Key::Right => {
            if !tx.key_repeat() {
                navigate(app, if event.key == Key::Left { -1 } else { 1 });
            }
        }
        _ => return false,
    }
    true
}

fn language(app: &mut App, choice: Language) {
    let (Some(tour), Ok((_, settings))) = (&mut app.tour, &mut app.catalog) else {
        return;
    };
    tour.error = settings.set_language(choice).err().map(|e| e.to_string());
    if tour.error.is_none() {
        app.language_changed();
    }
}

fn button(label: &str, id: &str, variant: ButtonVariant, f: fn(&mut App), kit: &Kit) -> El {
    Button::new(label)
        .variant(variant)
        .on_press(f)
        .build(kit)
        .key(id)
}

fn heading(label: &str, kit: &Kit) -> El {
    text(label.to_owned())
        .font(TextStyle::new(21.0, 650.0))
        .color(kit.c.text_base)
        .wrap()
}

fn welcome(app: &App, kit: &Kit, compact: bool) -> El {
    let l = app.language();
    let size = if compact { 36. } else { 56. };
    col().key("tour-welcome").items_center().gap(if compact { 7. } else { 14. })
        .children(app.logo.iter().map(|logo| el().size(size, size)
            .pixels_fit(logo.pixels(), SurfaceFit::Fill).a11y_hidden()))
        .child(heading(l.tr("Welcome to Tanda Libre", "Bienvenue dans Tanda Libre", "Te damos la bienvenida a Tanda Libre"), kit))
        .child(copy(l.tr(
            "In eight steps, see how to explore the catalogue, build a tanda and prepare a milonga.",
            "En huit étapes, découvrez comment explorer le catalogue, composer une tanda et préparer une milonga.",
            "Descubre en ocho pasos cómo explorar el catálogo, crear una tanda y preparar una milonga."), kit))
        .child(row().gap(4.0).children(Language::ALL.map(|choice| {
            Button::new(choice.name())
                .variant(if choice == l { ButtonVariant::Outline } else { ButtonVariant::Ghost })
                .on_press(move |app: &mut App| language(app, choice))
                .build(kit).key(format!("tour-{}", choice.code()))
        })))
        .children(app.tour.iter().filter_map(|t| t.error.as_ref()).map(|e| copy(e,kit)))
        .child(button(l.tr("Start tour", "Commencer la visite", "Iniciar visita"), "tour-next", ButtonVariant::Submit, |s| navigate(s,1), kit))
        .child(button(l.tr("Explore on my own", "Explorer librement", "Explorar por mi cuenta"), "tour-quit", ButtonVariant::Ghost, close, kit))
}

fn finish(l: Language, kit: &Kit, shortcuts: bool) -> El {
    let mut body = col()
        .key("tour-end")
        .gap(12.0)
        .items_center()
        .child(heading(
            l.tr("Your turn!", "À vous de jouer !", "¡Te toca!"),
            kit,
        ));
    if shortcuts {
        body = body
            .child(copy(
                l.tr(
                    "Open Settings to choose your music folder and audio outputs, or explore the catalogue.",
                    "Ouvrez les paramètres pour choisir votre dossier de musique et vos sorties audio, ou explorez le catalogue.",
                    "Abre los ajustes para elegir tu carpeta de música y las salidas de audio, o explora el catálogo.",
                ),
                kit,
            ))
            .child(button(
                l.tr(
                    "Open settings",
                    "Ouvrir les paramètres",
                    "Abrir los ajustes",
                ),
                "tour-library",
                ButtonVariant::Submit,
                |app| {
                    close(app);
                    app.open_settings_section(Some(
                        crate::reference_ui::SettingsSection::Management,
                    ));
                },
                kit,
            ))
            .child(button(
                l.tr(
                    "Explore the catalogue",
                    "Explorer le catalogue",
                    "Explorar el catálogo",
                ),
                "tour-catalogue",
                ButtonVariant::Outline,
                |app| {
                    close(app);
                    app.select_tab(Tab::Database);
                },
                kit,
            ));
    } else {
        body = body.child(copy(
            l.tr(
                "Return to where you left off.",
                "Reprenez là où vous en étiez.",
                "Vuelve a donde lo dejaste.",
            ),
            kit,
        ));
    }
    body.child(button(
        l.tr("Finish", "Terminer", "Terminar"),
        "tour-quit",
        ButtonVariant::Ghost,
        close,
        kit,
    ))
}

fn preview(step: Step, l: Language, kit: &Kit) -> El {
    let accent = kit.c.text_accent;
    let example = if step == Step::Sound {
        row()
            .center_y()
            .gap(3.0)
            .children((0..40).map(|i| {
                let amplitude = [7., 13., 23., 16., 31., 18., 9., 14., 21., 11., 6.][i % 11];
                el().grow(1.0).h(amplitude).radius(1.5).fill(if i < 20 {
                    kit.c.text_muted
                } else {
                    accent
                })
            }))
            .a11y_hidden()
    } else {
        row()
            .center()
            .gap(5.0)
            .child(text("Baila conmigo").font(kit.ty.body_medium).color(accent))
            .child(
                text("esta noche")
                    .font(kit.ty.body_medium)
                    .color(kit.c.text_muted),
            )
    };
    col()
        .key("tour-preview")
        .gap(8.0)
        .child(
            row()
                .center_y()
                .gap(8.)
                .child(
                    el().key("tour-actions-icon")
                        .size(28., 28.)
                        .center()
                        .radius(7.)
                        .border(1.5, accent)
                        .label(l.tr("Track actions", "Actions de la piste", "Acciones del tema"))
                        .child(icon(&music_ui::TRACK_ACTIONS_ICON, 18.).color(accent)),
                )
                .child(text("→").font(kit.ty.body).color(accent))
                .child(
                    text(crate::track_edit::label(l))
                        .font(kit.ty.body_medium)
                        .color(kit.c.text_base)
                        .grow(1.)
                        .wrap(),
                ),
        )
        .child(
            row().gap(6.0).children(
                crate::track_edit::tour_labels(l)
                    .into_iter()
                    .enumerate()
                    .map(|(i, name)| {
                        let active = (i == 0) == (step == Step::Sound);
                        col()
                            .grow(1.0)
                            .w(0.0)
                            .gap(5.0)
                            .child(text(name).font(kit.ty.body_medium).wrap().color(if active {
                                accent
                            } else {
                                kit.c.text_muted
                            }))
                            .child(el().h(2.0).w_full().fill(if active {
                                accent
                            } else {
                                kit.c.border_muted
                            }))
                    }),
            ),
        )
        .child(example.h(34.0).w_full())
}

fn motion(el: El) -> El {
    el.animate_layout()
        .animated_changes()
        .frame_motion(rune::Curve::tween(0.22, rune::Easing::EASE_OUT))
}

// Only rendered rows have a layout in the virtual list. Skip a clipped first row.
fn track_button(cx: &Cx<App>) -> Option<[f32; 4]> {
    // Subscribe to the row on the first frame, before the viewport has settled.
    let viewport = cx.window_layout(music_ui::TRACK_SCROLL);
    let list = cx.window_layout("track-list");
    let first = viewport.zip(list).map_or(0, |(view, rows)| {
        ((view[1] - rows[1]) / TRACK_ROW_HEIGHT).floor() as usize
    });
    (first..=first + 1).find_map(|row| {
        cx.window_layout(&format!("music-track-actions-{row}-trigger"))
            .filter(|[_, y, _, h]| {
                viewport.is_some_and(|[_, top, _, height]| *y >= top && y + h <= top + height)
            })
    })
}

impl Tour {
    pub(super) fn new(origin: Tab) -> Self {
        Self {
            origin,
            selection: None,
            page: 0,
            error: None,
        }
    }

    fn step(&self) -> Option<Step> {
        STEPS.get(self.page.checked_sub(1)?).copied()
    }

    fn bubble(&self, step: Step, l: Language, kit: &Kit, compact: bool) -> El {
        let (name, body) = step.content(l);
        col()
            .key("tour-step")
            .gap(if compact { 6. } else { 12. })
            .child(
                row()
                    .center_y()
                    .gap(12.0)
                    .child(
                        text(format!("{} / {}", self.page, STEPS.len()))
                            .font(kit.ty.body_medium)
                            .color(kit.c.text_accent),
                    )
                    .child(row().grow(1.0).gap(4.0).children((0..STEPS.len()).map(|i| {
                        el().grow(1.0).h(4.0).radius(2.0).fill(if i < self.page {
                            kit.c.text_accent
                        } else {
                            kit.c.border_muted
                        })
                    }))),
            )
            .child(heading(name, kit))
            .children(matches!(step, Step::Sound | Step::Karaoke).then(|| preview(step, l, kit)))
            .child(copy(body, kit))
            .child(
                row()
                    .center_y()
                    .gap(6.0)
                    .child(button(
                        l.tr("Quit", "Quitter", "Salir"),
                        "tour-quit",
                        ButtonVariant::Ghost,
                        close,
                        kit,
                    ))
                    .child(el().grow(1.0))
                    .child(button(
                        l.tr("Back", "Retour", "Atrás"),
                        "tour-back",
                        ButtonVariant::Outline,
                        |s| navigate(s, -1),
                        kit,
                    ))
                    .child(button(
                        l.tr("Next", "Suivant", "Siguiente"),
                        "tour-next",
                        ButtonVariant::Submit,
                        |s| navigate(s, 1),
                        kit,
                    )),
            )
    }

    pub(super) fn view(&self, app: &App, cx: &Cx<App>, shortcuts: bool) -> El {
        let kit = &app.dialog_kit();
        let l = app.language();
        let [w, h] = cx.layout_size("app-page").unwrap_or([640., 480.]);
        let mut width = (w - 24.).min(420.);
        let compact = h < 380.;
        let track_step = matches!(self.step(), Some(Step::Sound | Step::Karaoke));
        let target = match self.step() {
            Some(Step::Settings) => cx.window_layout("settings"),
            Some(Step::Tab(tab)) => cx.window_layout(&format!("t-{}", tab.id())),
            Some(Step::Sound | Step::Karaoke) => {
                track_button(cx).filter(|[x, _, _, _]| *x >= 370. && !compact)
            }
            _ => None,
        };
        if let (true, Some([x, ..])) = (track_step, target) {
            width = width.min(x - 30.);
        }
        let shade = Color::BLACK.alpha(if kit.dark { 0.64 } else { 0.48 });
        let mut layer = col()
            .key("tour")
            .role("dialog")
            .label(title(l))
            .pin(Some(0.), Some(0.), Some(0.), Some(0.))
            .modal(false, close)
            .on_key(key);
        let mut card = col()
            .key("tour-card")
            .w(width)
            .padding(if compact { 12. } else { 20. })
            .fill(kit.c.layer_01)
            .radius(16.)
            .border(1., kit.c.border_muted)
            .shadow(8., 24., Color::BLACK.alpha(0.28))
            .child(match self.step() {
                Some(step) => self.bubble(step, l, kit, compact),
                None if self.page == 0 => welcome(app, kit, compact),
                None => finish(l, kit, shortcuts),
            });
        if let Some([x, y, tw, th]) = target {
            // Four adjacent panes keep the actual control visible through the veil.
            let left = (x - 2.).max(0.);
            let right = (x + tw + 2.).min(w);
            let top = (y - 2.).max(0.);
            let bottom = (y + th + 2.).min(h);
            for (id, x, y, w, h) in [
                ("tour-top", 0., 0., w, top),
                ("tour-left", 0., top, left, bottom - top),
                ("tour-right", right, top, w - right, bottom - top),
                ("tour-bottom", 0., bottom, w, h - bottom),
            ] {
                layer = layer.child(motion(
                    el().key(id).absolute(x, y).size(w, h).fill(shade).inert(),
                ));
            }
            let mut focus = el()
                .key("tour-focus")
                .absolute(left, top)
                .size(right - left, bottom - top)
                .inert();
            for (x, y) in [(0., 0.), (0., 9.), (9., 0.), (9., 9.)] {
                let (left, right) = if x == 0. {
                    (None, Some(0.))
                } else {
                    (Some(0.), None)
                };
                let (top, bottom) = if y == 0. {
                    (None, Some(0.))
                } else {
                    (Some(0.), None)
                };
                focus = focus.child(
                    el().pin(left, top, right, bottom)
                        .size(9., 9.)
                        .fill(shade)
                        .cutout_circle([x, y], 8., 9.),
                );
            }
            layer = layer.child(motion(
                focus.child(
                    el().pin(Some(0.), Some(0.), Some(0.), Some(0.))
                        .radius(9.)
                        .border(2., kit.c.text_accent),
                ),
            ));
            if track_step {
                let height = cx.layout_size("tour-card").map_or(320., |size| size[1]);
                let y = (y + (th - height) * 0.5).clamp(10., (h - height - 10.).max(10.));
                card = motion(card.absolute(left - width - 16., y));
            } else {
                let x = (x + tw * 0.5 - width * 0.5).clamp(12., (w - width - 12.).max(12.));
                card = motion(card.absolute(x, bottom + 14.));
            }
        } else {
            layer = layer.fill(shade).center();
        }
        layer.child(card)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn click(rt: &mut rune::Runtime<App>, id: &str) {
        let (x, y) = rt.find(id).unwrap_or_else(|| panic!("missing {id}"));
        assert!(x > 0. && x < 640. && y > 0. && y < 480., "{id}: {x}, {y}");
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.3);
        rt.frame(0.3);
    }

    #[test]
    fn tour_highlights_track_actions() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("music.sqlite");
        catalog::seed_user_tracks(&path, &[1]).unwrap();
        catalog::connect(&path)
            .unwrap()
            .execute_batch("UPDATE tracks SET is_local=1 WHERE id=1")
            .unwrap();
        let mut rt = rune::App::new(spec())
            .init(move || App::new(catalog::open(&path)))
            .headless_runtime((640., 480.), rune::Env::default());
        rt.frame(0.);
        rt.update(|app, _| {
            open(app);
            navigate(app, 6);
        });
        rt.frame(0.3);
        for _ in 0..2 {
            click(&mut rt, "tour-next");
            let (x, y) = rt.find("music-track-actions-0-trigger").unwrap();
            let (fx, fy) = rt.find("tour-focus").unwrap();
            assert!((x - fx).abs() < 2. && (y - fy).abs() < 2.);
            assert!(rt.find("tour-actions-icon").is_some());
        }
    }

    #[test]
    fn first_launch_folder_setup_after_tour_or_skip() {
        for skip in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("setup.sqlite");
            catalog::seed_user_tracks(&path, &[]).unwrap();
            let (db, mut settings) = catalog::open(&path).unwrap();
            settings.first_launch = true;
            settings.set_language(Language::French).unwrap();
            if skip {
                settings.set_interface_zoom(150).unwrap();
                settings.set_dark_mode(true).unwrap();
            }
            let mut rt = rune::App::new(spec())
                .init(move || App::new(Ok((db, settings))).with_libraries())
                .headless_runtime((640., 480.), rune::Env::default());
            rt.frame(0.);
            assert!(rt.find("setup-music").is_none());
            if skip {
                click(&mut rt, "tour-quit");
            } else {
                for _ in 0..=STEPS.len() {
                    click(&mut rt, "tour-next");
                }
            }
            assert!(rt.state.tour.is_none());
            assert!(rt.find("setup-cortinas").is_some());
            click(&mut rt, "setup-music");
            rt.resolve_file_dialog(Some(dir.path().to_owned())).unwrap();
            rt.frame(0.3);
            click(&mut rt, "setup-later");
            assert!(rt.find("setup-music").is_none());
            let next = App::new(catalog::open(&path)).with_libraries();
            assert!(!crate::audio_ui::folders::required(&next));
            assert!(next.catalog.unwrap().1.music_directory().is_none());
        }
    }

    #[test]
    fn first_launch_tour_and_replay() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tour.sqlite");
        std::fs::write(&path, include_bytes!("../../tandalibredb.sqlite")).unwrap();
        let (db, mut settings) = catalog::open(&path).unwrap();
        settings.first_launch = true;
        settings.move_tab(Tab::Database, 0).unwrap();
        let mut rt = rune::App::new(spec())
            .init(move || App::new(Ok((db, settings))).with_support_reminder())
            .headless_runtime((640., 480.), rune::Env::default());
        rt.frame(0.);
        assert!(!rt.state.support.open);
        click(&mut rt, "tour-fr");
        assert_eq!(rt.state.language(), Language::French);
        for (i, step) in STEPS.iter().enumerate() {
            click(&mut rt, "tour-next");
            assert_eq!(rt.state.tour.as_ref().unwrap().page, i + 1);
            if let Step::Tab(tab) = step {
                assert_eq!(rt.state.active_tab, *tab);
                let (x, y) = rt.find("tour-focus").unwrap();
                let (tx, ty) = rt.find(&format!("t-{}", tab.id())).unwrap();
                assert!(
                    (x - tx).abs() < 2. && (y - ty).abs() < 2.,
                    "{x} {y} vs {tx} {ty}"
                );
            }
        }
        click(&mut rt, "tour-next");
        click(&mut rt, "tour-catalogue");
        assert!(rt.state.tour.is_none());
        assert_eq!(rt.state.active_tab, Tab::Database);
        click(&mut rt, "settings");
        click(&mut rt, "settings-tour");
        for key in [Key::Right, Key::Right, Key::Right, Key::Left] {
            rt.key(KeyEvent {
                key,
                mods: Mods::default(),
            });
            rt.frame(0.3);
        }
        assert_eq!(rt.state.tour.as_ref().unwrap().page, 2);
        click(&mut rt, "tour-next");
        assert_eq!(rt.state.active_tab, Tab::Music);
        rt.key(KeyEvent {
            key: Key::Escape,
            mods: Mods::default(),
        });
        rt.frame(0.3);
        assert!(rt.state.tour.is_none());
        assert_eq!(rt.state.active_tab, Tab::Database);
        assert!(rt.find("settings-tour").is_some());
        let next = App::new(catalog::open(&path)).with_support_reminder();
        assert!(next.tour.is_none() && next.support.open);
        assert_eq!(next.language(), Language::French);
    }

    #[test]
    fn compact_dark_tour_can_be_skipped_and_completed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tour.sqlite");
        std::fs::write(&path, include_bytes!("../../tandalibredb.sqlite")).unwrap();
        let (db, mut settings) = catalog::open(&path).unwrap();
        settings.set_interface_zoom(150).unwrap();
        settings.set_dark_mode(true).unwrap();
        settings.set_language(Language::Spanish).unwrap();
        let mut rt = rune::App::new(spec())
            .init(move || App::new(Ok((db, settings))))
            .headless_runtime((640., 480.), rune::Env::default());
        rt.frame(0.);
        assert!(rt.state.tour.is_none());
        rt.update(|app, _| open(app));
        rt.frame(0.3);
        click(&mut rt, "tour-quit");
        assert!(rt.state.tour.is_none());
        rt.update(|app, _| open(app));
        rt.frame(0.3);
        for i in 0..=STEPS.len() {
            click(&mut rt, "tour-next");
            assert_eq!(rt.state.tour.as_ref().unwrap().page, i + 1);
        }
        click(&mut rt, "tour-library");
        assert!(rt.state.tour.is_none());
        assert!(matches!(
            rt.state.audio.reference_panel_mut().unwrap().section,
            crate::reference_ui::SettingsSection::Management
        ));
    }
}
