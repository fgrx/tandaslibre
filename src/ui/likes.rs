use super::{App, Button, ButtonVariant, Card, El, Icon, IconButton, IconButtonVariant, Kit};

const THUMB: Icon = Icon::svg(
    "catalog-thumb",
    r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linejoin="round">
        <path d="M7 10H3v11h4zm0 0 4-5V2c2-1 4 1 4 3l-1 4h5a2 2 0 0 1 2 2.5l-1.6 7.8A2.2 2.2 0 0 1 17.2 21H7z"/>
    </svg>"#,
);
const FILLED: Icon = Icon::svg(
    "catalog-thumb-filled",
    r#"<svg viewBox="0 0 24 24" fill="currentColor">
        <path d="M2 9h4v13H2zm6 0 3-4V2c2-2 5 0 5 3l-1 3h4a3 3 0 0 1 3 3.5l-1.6 7.8A3.2 3.2 0 0 1 17.2 22H8z"/>
    </svg>"#,
);

impl App {
    pub(super) fn show_liked_tracks(&mut self, liked_only: bool) {
        self.liked_only = liked_only;
        self.query.clear();
        self.browsed_orchestra = None;
        self.open_select = None;
        self.reset_filters();
        self.last = None;
        self.results_dirty = true;
    }

    fn toggle_like(&mut self, id: i64) {
        let Ok((db, settings)) = &mut self.catalog else {
            return;
        };
        let liked = !db.liked_tracks.contains(&id);
        if let Err(error) = settings.set_liked(id, liked) {
            self.error = Some((title(self), error.to_string()));
            return;
        }
        if liked {
            db.liked_tracks.insert(id);
            self.liked_feedback = Some((id, std::time::Instant::now()));
        } else {
            db.liked_tracks.remove(&id);
            self.liked_feedback = None;
        }
        self.results_revision += 1;
        self.results_dirty |= self.liked_only;
    }
}

pub(super) fn title(app: &App) -> &'static str {
    app.language()
        .tr("Liked tracks", "Morceaux likés", "Temas que me gustan")
}

pub(super) fn open_button(app: &App) -> El {
    let button = if app.liked_only {
        Button::new(app.language().tr("Catalog", "Catalogue", "Catálogo")).icon(&super::BACK_ICON)
    } else {
        Button::new(title(app)).icon(&THUMB)
    };
    button
        .variant(ButtonVariant::Neutral)
        .on_press(|app: &mut App| app.show_liked_tracks(!app.liked_only))
        .build(&app.kit)
        .key("open-likes")
}

pub(super) fn toggle(app: &App, kit: &Kit, id: i64, liked: bool) -> El {
    let lang = app.language();
    let mut kit = kit.clone();
    let (icon, label) = if liked {
        kit.c.text_base =
            crate::appearance::contrasting_tint(kit.c.bg_button_neutral, kit.c.layer_01, 3.0);
        (
            &FILLED,
            lang.tr("Unlike track", "Ne plus aimer ce morceau", "Ya no me gusta"),
        )
    } else {
        kit.c.text_base = kit.c.icon_muted;
        (
            &THUMB,
            lang.tr("Like track", "Aimer ce morceau", "Me gusta"),
        )
    };
    let button = IconButton::new(icon)
        .variant(IconButtonVariant::Ghost)
        .label(label)
        .help(label)
        .on_press(move |app: &mut App| app.toggle_like(id))
        .build(&kit)
        .key(format!("like-{id}"));
    if kit.motion.control == rune::Spring::NONE {
        button
    } else if liked {
        if app.liked_feedback.is_some_and(|(track, time)| {
            track == id && time.elapsed() < std::time::Duration::from_millis(260)
        }) {
            crate::motion::feedback(button, false)
        } else {
            button
        }
    } else {
        button.press_scale(0.85)
            .press_motion(crate::motion::ease(0.07), rune::Spring::new(0.25, 0.45))
    }
}

pub(super) fn empty(app: &App, kit: &Kit) -> El {
    let lang = app.language();
    Card::new()
        .title(
            lang.tr(
                "No liked tracks yet",
                "Aucun morceau liké",
                "Aún no hay temas que te gusten",
            ),
            None,
        )
        .description(lang.tr(
            "Click the thumb next to a title in the catalog to add it here.",
            "Cliquez sur le pouce à gauche d’un titre du catalogue pour le retrouver ici.",
            "Pulsa el pulgar junto a un título del catálogo para añadirlo aquí.",
        ))
        .build(kit)
        .fill(kit.c.layer_01)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog;
    use rune::{Env, TextEdit};

    #[test]
    fn likes_survive_reopening_and_can_be_removed_from_filtered_results() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("catalogue.sqlite");
        std::fs::write(&path, catalog::SHIPPED_DATABASE).unwrap();
        let mut rt = rune::App::new(super::super::spec())
            .init({
                let path = path.clone();
                move || App::new(catalog::open(&path))
            })
            .headless_runtime((1024.0, 680.0), Env::default());
        rt.frame(0.0);
        let click = |rt: &mut rune::Runtime<App>, key: &str| {
            let (x, y) = rt
                .find(key)
                .unwrap_or_else(|| panic!("Missing element: {key}"));
            rt.pointer_move(x, y);
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.3);
        };
        click(&mut rt, "t-database");
        rt.update(|app, _| app.query = TextEdit::new("tango"));
        rt.frame(0.3);
        let index = rt.state.results[0];
        let id = rt.state.catalog.as_ref().unwrap().0.tracks[index].id;
        let thumb = format!("track-{index}/like-{id}");
        click(&mut rt, &thumb);
        assert!(catalog::open(&path).unwrap().0.liked_tracks.contains(&id));
        click(&mut rt, "open-likes");
        assert!(rt.state.query.text.is_empty());
        assert_eq!(rt.state.results, [index]);
        rt.update(|app, _| app.query = TextEdit::new("zzz-no-match"));
        rt.frame(0.3);
        assert!(rt.state.results.is_empty());
        rt.update(|app, _| app.query.clear());
        rt.frame(0.3);
        click(&mut rt, &thumb);
        assert!(rt.state.results.is_empty());
        assert!(!rt.state.gallery_active());
        assert!(catalog::open(&path).unwrap().0.liked_tracks.is_empty());
        click(&mut rt, "back-to-orchestras");
        assert!(rt.state.gallery_active());
    }
}
