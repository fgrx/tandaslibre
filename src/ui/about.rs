use super::*;

pub(super) fn title(lang: Language) -> &'static str {
    lang.tr(
        "About Tanda Libre",
        "À propos de Tanda Libre",
        "Acerca de Tanda Libre",
    )
}

pub(super) fn open(app: &mut App) {
    app.release_notes = None;
    app.about_open = true;
}

#[cfg(target_os = "macos")]
impl App {
    pub(crate) fn install_app_menu(&mut self, runtime: rune::App<App>) -> rune::App<App> {
        self.menu_handle = Some(runtime.handle());
        runtime
            .menu_item(self.about_item())
            .menu_item(self.notes_item())
            .menu_item(self.statistics_item())
            .menu_item(self.tour_item())
            .menu_item(self.tour_dock_item())
    }

    fn tour_item(&self) -> rune::MenuItem<App> {
        rune::MenuItem::new(tour::title(self.language()), |app, _| tour::open(app))
            .id("guided-tour")
            .menu(self.language().tr("Help", "Aide", "Ayuda"))
    }

    fn tour_dock_item(&self) -> rune::MenuItem<App> {
        rune::MenuItem::new(tour::title(self.language()), |app, _| tour::open(app))
            .id("dock-guided-tour")
            .dock()
    }

    fn notes_item(&self) -> rune::MenuItem<App> {
        rune::MenuItem::new(release_notes::title(self.language()), |app, _| {
            release_notes::open(app)
        })
        .id("release-notes")
        .after("about")
    }

    fn about_item(&self) -> rune::MenuItem<App> {
        rune::MenuItem::about(title(self.language()), |app, _| open(app)).id("about")
    }

    fn statistics_item(&self) -> rune::MenuItem<App> {
        rune::MenuItem::new(statistics::title(self.language()), |app, _| statistics::open(app))
            .id("statistics")
            .after("release-notes")
    }

    pub(super) fn update_app_menu(&self) {
        let Some(handle) = &self.menu_handle else {
            return;
        };
        if let Err(error) = handle.set_menu([
            self.about_item(), self.notes_item(), self.statistics_item(), self.tour_item(), self.tour_dock_item(),
        ]) {
            crate::diagnostics::failure("menu", "Could not install application menu", &error);
        }
    }
}

fn link(label: &str, url: &'static str, kit: &Kit) -> El {
    Button::new(label)
        .variant(ButtonVariant::Outline)
        .on_press(move |app: &mut App| {
            if webbrowser::open(url).is_err() {
                app.error = Some((
                    app.language().tr(
                        "Open this link in your browser",
                        "Ouvrez ce lien dans votre navigateur",
                        "Abre este enlace en tu navegador",
                    ),
                    url.into(),
                ));
            }
        })
        .build(kit)
}

pub(super) fn dialog(app: &App, layers: &mut Vec<El>) {
    let lang = app.language();
    let kit = &app.dialog_kit();
    let version = lang.tr("Version", "Version", "Versión");
    let source = lang.tr("Source code", "Code source", "Código fuente");
    let license = lang.tr(
        "GNU GPL v3 or later",
        "GNU GPL v3 ou ultérieure",
        "GNU GPL v3 o posterior",
    );
    let body = col()
        .px(20.0)
        .pb(16.0)
        .gap(8.0)
        .child(
            row()
                .center_y()
                .gap(16.0)
                .pb(8.0)
                .children(app.logo.iter().map(|logo| {
                    el().size(72.0, 72.0)
                        .pixels_fit(logo.pixels(), SurfaceFit::Fill)
                        .a11y_hidden()
                }))
                .child(
                    col()
                        .gap(4.0)
                        .child(
                            text(crate::APP_NAME)
                                .font(TextStyle::new(22.0, 650.0))
                                .color(kit.c.text_base),
                        )
                        .child(
                            text(format!("{version} {}", env!("CARGO_PKG_VERSION")))
                                .font(kit.ty.body)
                                .color(kit.c.text_base),
                        )
                        .child(
                            text(concat!("© 2026 ", env!("CARGO_PKG_AUTHORS")))
                                .font(kit.ty.body)
                                .color(kit.c.text_base),
                        ),
                ),
        )
        .child(
            Button::new(release_notes::title(lang))
                .variant(ButtonVariant::Outline)
                .on_press(release_notes::open)
                .build(kit)
                .key("about-release-notes"),
        )
        .child(
            link(
                &format!("{source} · fgrx/tandaslibre"),
                env!("CARGO_PKG_REPOSITORY"),
                kit,
            )
            .key("about-source"),
        )
        .child(link(license, "https://www.gnu.org/licenses/gpl-3.0.html", kit).key("about-license"))
        .child(
            Button::new(support::title(lang))
                .icon(&support::HEARTS)
                .variant(ButtonVariant::Ghost)
                .on_press(support::open_kofi)
                .build(kit)
                .key("about-support"),
        );
    Dialog::new("about-dialog", title(lang))
        .open(true)
        .width(400.0)
        .fit()
        .close_label(lang.close())
        .child(body)
        .on_close(|app: &mut App| app.about_open = false)
        .build(kit, layers);
}
