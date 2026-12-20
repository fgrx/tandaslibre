use super::{
    catalog, music_ui, recording_unit, search_bar, track_list, App, Button, IconButton, Role,
    BACK_ICON, TRACK_ROW_PADDING,
};
use crate::catalog::{
    review::{Recording, TYPES},
    Catalog, Settings,
};
use rune::{col, row, text, El, TextEdit, TextStyle, Tx};
use rune_kit::{ButtonVariant, ControlSize, Divider, IconButtonVariant, Kit};
use std::{
    borrow::Cow,
    hash::{DefaultHasher, Hash, Hasher},
    rc::Rc,
};

const SCROLL: &str = "review-recordings";
const SEARCH: &str = "review-search";

#[derive(Default)]
pub(super) struct State {
    pub(super) open: bool,
    query: TextEdit,
    last_query: String,
    choosing: Option<i64>,
}

pub(super) fn sync_search(app: &mut App, tx: &mut Tx) -> bool {
    if !app.review.open || app.review.last_query == app.review.query.text {
        return false;
    }
    app.review.last_query.clone_from(&app.review.query.text);
    app.review.choosing = None;
    if app
        .tab_offsets
        .borrow()
        .get(&(catalog::Tab::Database.id(), SCROLL))
        .is_some_and(|offset| offset[1] > 0.0)
    {
        tx.scroll_to_instant(SCROLL, 0.0, 0.0);
    }
    true
}

fn title(app: &App) -> &'static str {
    app.language()
        .tr("To classify", "À classer", "Por clasificar")
}

pub(super) fn requested(query: &str) -> bool {
    let query = query.trim();
    query.eq_ignore_ascii_case("classifier") || query.eq_ignore_ascii_case("classification")
}

pub(super) fn open_button(app: &App) -> El {
    Button::new(title(app))
        .variant(ButtonVariant::Outline)
        .on_press_tx(|app: &mut App, tx| {
            app.review = State {
                open: true,
                ..State::default()
            };
            app.open_select = None;
            app.forget_tab_scroll(catalog::Tab::Database, SCROLL);
            tx.focus(SEARCH, true);
        })
        .build(&app.kit)
        .key("open-review")
}

pub(super) fn view(app: &App, db: &Catalog) -> El {
    let kit = &app.kit;
    let lang = app.language();
    let back = lang.tr(
        "Back to catalog",
        "Retour au catalogue",
        "Volver al catálogo",
    );
    let words = catalog::search_words(&app.review.query.text);
    let matches: Rc<Vec<_>> = Rc::new(
        db.pending_review
            .iter()
            .copied()
            .filter(|recording| recording.matches(&words))
            .collect(),
    );
    let count = matches.len();
    let mut revision = DefaultHasher::new();
    app.results_revision.hash(&mut revision);
    app.review.choosing.hash(&mut revision);
    for recording in matches.iter() {
        recording.id.hash(&mut revision);
    }
    let heading = row()
        .center_y()
        .gap(8.0)
        .child(
            IconButton::new(&BACK_ICON)
                .variant(IconButtonVariant::Ghost)
                .control_size(ControlSize::Large)
                .label(back)
                .help(back)
                .on_press_tx(|app: &mut App, tx| {
                    app.review.open = false;
                    tx.focus("open-review", true);
                })
                .build(kit)
                .key("close-review"),
        )
        .child(
            text(title(app))
                .font(TextStyle::new(30.0, 670.0).tracking(-0.75))
                .color(app.main_title_color()),
        );
    let instructions = lang.tr(
        "Listen to a recording, then choose its type to add it to your catalog.",
        "Écoute un enregistrement, puis choisis son type pour l’ajouter à ton catalogue.",
        "Escucha una grabación y elige su tipo para añadirla a tu catálogo.",
    );
    let empty = if words.is_empty() {
        lang.tr(
            "All recordings are classified.",
            "Tous les enregistrements sont classés.",
            "Todas las grabaciones están clasificadas.",
        )
    } else {
        lang.tr(
            "No recordings to classify match this search.",
            "Aucun morceau à classer ne correspond à cette recherche.",
            "No hay grabaciones por clasificar que coincidan con esta búsqueda.",
        )
    };
    let content = if count == 0 {
        text(empty).font(kit.ty.body).color(kit.c.text_muted)
    } else {
        let keys = matches.clone();
        track_list(
            app,
            kit,
            SCROLL,
            |viewport| viewport,
            count,
            revision.finish(),
            move |_, index| Cow::Owned(format!("review-{}", keys[index].id)),
            move |app, index| {
                let (_, settings) = app.catalog.as_ref().expect("review requires a catalog");
                recording_row(app, settings, matches[index])
            },
        )
    };

    col()
        .key("review")
        .grow(1.0)
        .min_h(0.0)
        .px(24.0)
        .py(16.0)
        .gap(10.0)
        .child(heading)
        .child(text(instructions).font(kit.ty.body).color(kit.c.text_muted))
        .child(
            search_bar(
                app,
                SEARCH,
                &app.review.query,
                lang.tr(
                    "Search recordings to classify",
                    "Recherche des morceaux à classer",
                    "Buscar grabaciones por clasificar",
                ),
                lang.tr(
                    "Title, orchestra or release",
                    "Titre, orchestre ou parution",
                    "Título, orquesta o publicación",
                ),
                |app| &mut app.review.query,
            )
            .w_full(),
        )
        .child(
            text(format!("{count} {}", recording_unit(lang, count)))
                .font(kit.ty.ui)
                .color(kit.c.text_muted),
        )
        .child(app.divider(kit, Divider::horizontal()))
        .child(content)
}

fn recording_row(app: &App, settings: &Settings, recording: &'static Recording) -> El {
    let lang = app.language();
    let kit = &app.panel_kit(Role::Cards);
    let id = recording.id;
    let details = format!(
        "{} · {} · {}",
        recording.orchestra, recording.release, recording.date
    );
    let choosing = app.review.choosing == Some(id);
    let actions = if choosing {
        let cancel = lang.tr(
            "Cancel classification",
            "Annuler le classement",
            "Cancelar la clasificación",
        );
        row()
            .center_y()
            .gap(4.0)
            .children(TYPES.map(|style| {
                Button::new(style)
                    .variant(ButtonVariant::Outline)
                    .control_size(ControlSize::Small)
                    .on_press_tx(move |app: &mut App, tx| classify(app, tx, recording, style))
                    .build(kit)
                    .key(format!("review-type-{id}-{style}"))
            }))
            .child(
                IconButton::new(kit.glyph.close)
                    .variant(IconButtonVariant::Ghost)
                    .control_size(ControlSize::Small)
                    .label(cancel)
                    .help(cancel)
                    .on_press_tx(move |app: &mut App, tx| {
                        app.review.choosing = None;
                        tx.focus(format!("classify-{id}"), true);
                    })
                    .build(kit)
                    .key("cancel-classification"),
            )
    } else {
        row()
            .center_y()
            .gap(4.0)
            .children(listening_links(app, settings, kit, recording))
            .child(
                Button::new(lang.tr("Classify", "Classer", "Clasificar"))
                    .variant(ButtonVariant::Outline)
                    .on_press_tx(move |app: &mut App, tx| {
                        app.review.choosing = Some(id);
                        tx.focus(format!("review-type-{id}-Tango"), true);
                    })
                    .build(kit)
                    .key(format!("classify-{id}")),
            )
    };
    col()
        .w_full()
        .h(super::TRACK_ROW_HEIGHT)
        .child(
            row()
                .w_full()
                .grow(1.0)
                .center_y()
                .px(TRACK_ROW_PADDING)
                .gap(8.0)
                .fill(kit.c.layer_01)
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(3.0)
                        .child(
                            text(recording.title)
                                .font(kit.ty.body_medium)
                                .color(kit.c.text_base)
                                .truncate()
                                .help(recording.title),
                        )
                        .child(
                            text(&details)
                                .font(kit.ty.ui)
                                .color(kit.c.text_muted)
                                .truncate()
                                .help(details),
                        ),
                )
                .child(actions),
        )
        .child(app.divider(kit, Divider::horizontal()))
}

fn listening_links(app: &App, settings: &Settings, kit: &Kit, recording: &Recording) -> Vec<El> {
    let lang = app.language();
    let mut links: Vec<_> = settings
        .listening_links_for(recording.title, Some(recording.orchestra))
        .map(|(service, url)| music_ui::listening_button(kit, lang, service, url))
        .collect();
    let source = recording.note.split_whitespace().find_map(|word| {
        url::Url::parse(word)
            .ok()
            .filter(|url| matches!(url.scheme(), "https" | "http"))
    });
    if let Some(url) = source {
        links.push(
            Button::new(lang.tr("Source", "Source", "Fuente"))
                .variant(ButtonVariant::Outline)
                .control_size(ControlSize::Small)
                .help(recording.note)
                .on_press(move |app: &mut App| app.open_in_browser(&url))
                .build(kit)
                .key("review-source"),
        );
    }
    links
}

fn classify(app: &mut App, tx: &mut Tx, recording: &Recording, style: &str) {
    let Ok((_, settings)) = &mut app.catalog else {
        return;
    };
    match settings.classify_recording(recording, style) {
        Ok(catalog) => {
            app.review.choosing = None;
            app.reference_data_changed(catalog);
            app.notify_tracks_saved(1);
            tx.focus(SEARCH, true);
        }
        Err(error) => {
            app.error = Some((
                app.language().tr(
                    "Could not classify the recording",
                    "Impossible de classer l’enregistrement",
                    "No se pudo clasificar la grabación",
                ),
                error.to_string(),
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::ListeningService;
    use rune::Env;

    #[test]
    fn classifies_a_pending_recording_in_discover_and_keeps_it_after_reopening() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("catalogue.sqlite");
        std::fs::write(&path, catalog::SHIPPED_DATABASE).unwrap();
        let (_, mut settings) = catalog::open(&path).unwrap();
        for service in ListeningService::ALL {
            settings
                .set_listening_service(service, service != ListeningService::Deezer)
                .unwrap();
        }
        settings
            .set_custom_listening_url(Some(
                url::Url::parse("https://example.com/search?q=").unwrap(),
            ))
            .unwrap();
        let mut rt = rune::App::new(super::super::spec())
            .init({
                let path = path.clone();
                move || App::new(catalog::open(&path))
            })
            .headless_runtime((640.0, 480.0), Env::default());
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
        let id = -1_032_006;
        click(&mut rt, "t-database");
        assert!(rt.find("open-review").is_none());
        assert!(rt.find("open-likes").is_some());
        for (query, visible) in [
            ("Classifier", true),
            ("classifier tango", false),
            (" classification ", true),
        ] {
            rt.update(|app, _| app.query = TextEdit::new(query));
            rt.frame(0.3);
            assert_eq!(rt.find("open-review").is_some(), visible);
            assert_eq!(rt.find("open-likes").is_some(), !visible);
        }
        click(&mut rt, "open-review");
        assert!(rt.state.review.query.text.is_empty());
        rt.update(|app, _| app.review.query = TextEdit::new("tipica messiez bochinche"));
        rt.frame(0.3);
        for service in ["youtube", "spotify", "apple-music", "custom"] {
            assert!(rt.find(&format!("review-{id}/listen-{service}")).is_some());
        }
        assert!(rt.find(&format!("review-{id}/listen-deezer")).is_none());
        click(&mut rt, &format!("classify-{id}"));
        click(&mut rt, &format!("review-type-{id}-Tango"));
        assert!(rt.find(&format!("classify-{id}")).is_none());
        let (db, _) = rt.state.catalog.as_ref().unwrap();
        let track = db.tracks.iter().find(|track| track.id == id).unwrap();
        assert_eq!(
            (&*track.title, &*track.track_type, &*track.primary),
            ("Bochinche", "Tango", "Típica Messiez")
        );
        assert_eq!(track.orchestras, [track.primary_orchestra_id]);
        assert!(!track.is_local);
        assert!(!db.pending_review.iter().any(|recording| recording.id == id));
        click(&mut rt, "close-review");
        assert!(rt.find("open-review").is_some());

        let (db, _) = catalog::open(&path).unwrap();
        assert!(db
            .tracks
            .iter()
            .any(|track| track.id == id && track.track_type == "Tango"));
        assert!(!db.pending_review.iter().any(|recording| recording.id == id));
    }
}
