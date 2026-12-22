use super::*;
use crate::diagnostics;
use rusqlite::OptionalExtension;

const URL: &str = "https://ko-fi.com/fabiengrignoux";
pub(super) const HEARTS: Icon = Icon::svg(
    "support-hearts",
    r#"<svg viewBox="0 0 24 24">
        <path fill="currentColor" d="M9 22 2 15C-2 10 4 5 8 9L9 10 10 9C14 5 20 10 16 15Z"/>
        <path fill="currentColor" d="M19 10 15 6C12 3 16 0 18.5 2.5L19 3 19.5 2.5C22 0 26 3 23 6Z"/>
    </svg>"#,
);

#[derive(Default)]
pub(super) struct State {
    pub(super) open: bool,
    disabled: bool,
}

impl App {
    pub(crate) fn with_support_reminder(mut self) -> Self {
        if let Ok((_, settings)) = &self.catalog {
            match State::start(settings, self.release_notes.is_none() && self.tour.is_none()) {
                Ok(state) => self.support = state,
                Err(error) => diagnostics::failure("support", "Could not load reminder settings", &error),
            }
        }
        self
    }
}

impl State {
    fn start(settings: &Settings, allow_reminder: bool) -> rusqlite::Result<Self> {
        let db = &settings.db;
        let next: Option<String> = db
            .query_row(
                "SELECT value FROM settings WHERE key='support_next'",
                [],
                |row| row.get(0),
            )
            .optional()?;
        let disabled = next.as_deref() == Some("never");
        // Only the next calendar month suppresses this month's dialog.
        // Older versions saved a date up to six months in the future.
        let next_month = next_month(settings)?;
        let open = allow_reminder && !disabled && next.as_ref() != Some(&next_month);
        if open {
            settings.write("support_next", &next_month)?;
        }
        Ok(Self { open, disabled })
    }
}

fn next_month(settings: &Settings) -> rusqlite::Result<String> {
    settings.db.query_row(
        "SELECT date('now','localtime','start of month','+1 month')",
        [],
        |row| row.get(0),
    )
}

pub(super) fn title(lang: Language) -> &'static str {
    lang.tr(
        "Support Tandas Libre",
        "Soutenir Tandas Libre",
        "Apoyar a Tandas Libre",
    )
}

fn toggle_reminder(app: &mut App) {
    let Ok((_, settings)) = &app.catalog else { return };
    let result = if app.support.disabled {
        next_month(settings).and_then(|date| settings.write("support_next", &date))
    } else {
        settings.write("support_next", "never")
    };
    match result {
        Ok(()) => app.support.disabled = !app.support.disabled,
        Err(error) => app.error = Some((app.language().tr(
            "Could not save your preference",
            "Impossible d’enregistrer votre choix",
            "No se pudo guardar tu preferencia",
        ), error.to_string())),
    }
}

pub(super) fn button(lang: Language, kit: &Kit, background: Color) -> El {
    let mut hearts = kit.clone();
    hearts.c.text_base = crate::appearance::contrasting_tint(
        rune::color::hex("#E32242").unwrap(),
        background,
        3.0,
    );
    IconButton::new(&HEARTS)
        .variant(IconButtonVariant::Ghost)
        .control_size(ControlSize::Large)
        .label(title(lang))
        .on_press(|app: &mut App| app.support.open = true)
        .build(&hearts)
        .key("support")
}

pub(super) fn open_kofi(app: &mut App) {
    if webbrowser::open(URL).is_ok() {
        app.support.open = false;
    } else {
        app.error = Some((app.language().tr(
            "Open this link in your browser", "Ouvrez ce lien dans votre navigateur", "Abre este enlace en tu navegador"
        ), URL.into()));
    }
}

pub(super) fn dialog(app: &App, layers: &mut Vec<El>) {
    let kit = &app.dialog_kit();
    let lang = app.language();
    let suggestions = [
        (lang.tr("🍻 A beer", "🍻 Une bière", "🍻 Una cerveza"), 5),
        (lang.tr("🕺 A milonga", "🕺 Une milonga", "🕺 Una milonga"), 10),
        (lang.tr("🙏 My eternal gratitude", "🙏 Ma reconnaissance éternelle", "🙏 Mi gratitud eterna"), 20),
    ];
    let body = col().px(16.0).pb(16.0).gap(12.0)
        .child(copy(lang.tr(
            "If Tandas Libre helps you prepare your milongas and discover wonderful music, your support gives me more time to develop it.",
            "Si Tandas Libre vous aide à préparer vos milongas et à découvrir de merveilleux morceaux, votre soutien me permet de consacrer plus de temps à son développement.",
            "Si Tandas Libre te ayuda a preparar tus milongas y a descubrir temas maravillosos, tu apoyo me permite dedicar más tiempo a su desarrollo."
        ), kit))
        .child(col().gap(4.0)
            .child(text(lang.tr("Thank you! 🐣", "Merci ! 🐣", "¡Gracias! 🐣")).font(kit.ty.body).color(kit.c.text_base))
            .child(text("Fabien").font(kit.ty.body_medium).color(kit.c.text_base)))
        .child(col().gap(6.0)
            .child(text(lang.tr("I’ll chip in for:", "Je participe pour :", "Quiero aportar para:")).font(kit.ty.body_medium).color(kit.c.text_base))
            .children(suggestions.into_iter().map(|(label, amount)| {
                let price = if lang == Language::English { format!("€{amount}") } else { format!("{amount} €") };
                row().w_full().gap(8.0)
                    .child(text(label).font(kit.ty.body).color(kit.c.text_base).grow(1.0).wrap())
                    .child(text(price).font(kit.ty.body_medium).color(kit.c.text_base))
            })))
        .child(copy(lang.tr(
            "Tandas Libre will stay free for everyone.",
            "Tandas Libre restera gratuit pour tous·tes.",
            "Tandas Libre seguirá siendo gratis para todo el mundo."
        ), kit))
        .child(Button::new(lang.tr("Support on Ko-fi","Soutenir sur Ko-fi","Apoyar en Ko-fi"))
                .on_press(open_kofi).build(kit).key("support-kofi"))
        .child(Checkbox::new(app.support.disabled)
            .label(lang.tr("Don’t show at startup", "Ne plus afficher au démarrage", "No mostrar al iniciar"))
            .on_toggle(toggle_reminder)
            .build(kit)
            .key("support-opt-out"));
    Dialog::new("support-dialog", format!("♡  {}", title(lang)))
        .open(true)
        .width(500.0)
        .fit()
        .close_label(lang.close())
        .child(body)
        .on_close(|app: &mut App| app.support.open = false)
        .build(kit, layers);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn monthly_reminder_respects_opt_out_and_reactivation() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("support.sqlite");
        std::fs::write(&path, catalog::SHIPPED_DATABASE).unwrap();
        let (catalog, settings) = catalog::open(&path).unwrap();
        let mut app = App::new(Ok((catalog, settings))).with_support_reminder();
        assert!(app.support.open);
        app = app.with_support_reminder();
        assert!(!app.support.open);
        app.catalog.as_ref().unwrap().1.db.execute(
            "UPDATE settings SET value=date('now','localtime','start of month') WHERE key='support_next'", []
        ).unwrap();
        app = app.with_support_reminder();
        assert!(app.support.open);
        toggle_reminder(&mut app);
        app = app.with_support_reminder();
        assert!(app.support.disabled && !app.support.open);
        toggle_reminder(&mut app);
        app = app.with_support_reminder();
        assert!(!app.support.disabled && !app.support.open);
    }

    #[test]
    fn support_dialog_is_accessible_on_small_windows() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dialog.sqlite");
        std::fs::write(&path, catalog::SHIPPED_DATABASE).unwrap();
        for lang in Language::ALL {
            let (catalog, mut settings) = catalog::open(&path).unwrap();
            settings.set_language(lang).unwrap();
            let mut rt = rune::App::new(spec())
                .init(move || App::new(Ok((catalog, settings))))
                .headless_runtime((640.0, 480.0), rune::Env::default());
            rt.frame(0.0);
            let (x, y) = rt.find("support").unwrap();
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.3);
            assert!(rt.find("support-kofi").unwrap().1 < 480.0);
            assert!(rt.find("support-opt-out").unwrap().1 < 480.0);
            rt.key(KeyEvent {
                key: Key::Escape,
                mods: Mods::default(),
            });
            rt.frame(0.3);
            assert!(!rt.state.support.open);
        }
    }
}
