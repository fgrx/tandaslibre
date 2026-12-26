use super::{optional, SettingsTab, TrackForm, FIELDS_PADDING};
use crate::{
    appearance::Button,
    catalog::{self, Track},
    i18n::Language,
    library::UNKNOWN_ORCHESTRA,
    ui::{self, App},
};
use rune::{col, row, text, El, Icon, ScrollSpec, TextEdit};
use rune_kit::{ButtonVariant, Dialog, Kit, ScrollBar, ScrollBarStyle};

mod title;

pub(super) const ICON: Icon = Icon::svg(
    "track-database",
    r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><ellipse cx="12" cy="5" rx="8" ry="3"/><path d="M4 5v14a8 3 0 0 0 16 0V5M4 12a8 3 0 0 0 16 0"/></svg>"#,
);

pub(super) fn search_button(lang: Language, kit: &Kit) -> El {
    ui::action(lang.tr(
        "Search catalog",
        "Chercher dans le catalogue",
        "Buscar en el catálogo",
    ))
    .icon(&rune_kit::glyphs::SEARCH)
    .variant(ButtonVariant::Neutral)
    .on_press(|app: &mut App| {
        app.open_select = None;
        if let Some(form) = &mut app.music.track_form {
            form.database_selection = None;
            form.database_dialog = true;
        }
    })
    .build(kit)
    .key("track-catalog-search")
}

fn dismiss(app: &mut App) {
    if let Some(form) = &mut app.music.track_form {
        form.database_dialog = false;
        form.database_selection = None;
    }
}

pub(super) fn dialog(app: &App, form: &TrackForm, layers: &mut Vec<El>) {
    let kit = &app.dialog_kit();
    let lang = app.language();
    let (content, selection) = results(app, form);
    let track_id = form.id;
    let mut actions = row().justify_end().flex_wrap().gap(8.).child(
        ui::action(lang.cancel())
            .variant(ButtonVariant::Outline)
            .on_press(dismiss)
            .build(kit)
            .key("track-catalog-cancel"),
    );
    if let Some(id) = selection {
        actions = actions.child(
            ui::action(lang.tr("Replace data", "Remplacer les données", "Reemplazar datos"))
                .on_press(move |app| apply(app, track_id, id))
                .build(kit)
                .no_press_on_return()
                .key("track-catalog-confirm"),
        );
    }
    Dialog::new("track-catalog-dialog", lang.tr(
        "Catalog search", "Recherche dans le catalogue", "Búsqueda en el catálogo",
    ))
    .open(true)
    .width(540.)
    .fit()
    .close_label(lang.cancel())
    .on_close(dismiss)
    .child(
        col().key("track-catalog-results").w_full().max_h(400.).shrink().min_h(0.)
            .scroll(ScrollSpec::default())
            .child(content)
            .scroll_bar_styled(ScrollBarStyle::from_kit(kit)),
    )
    .child(col().padding(FIELDS_PADDING).gap(10.)
        .children(selection.map(|_| ui::copy(lang.tr(
            "Replace the corresponding fields in the form with this recording’s details?",
            "Remplacer les champs correspondants du formulaire par les données de cet enregistrement ?",
            "¿Reemplazar los campos correspondientes del formulario con los datos de esta grabación?",
        ), kit).wrap()))
        .child(actions))
    .build(kit, layers);
}

pub(super) fn fields(app: &App, form: &TrackForm) -> El {
    results(app, form).0
}

fn results(app: &App, form: &TrackForm) -> (El, Option<i64>) {
    let kit = &app.dialog_kit();
    let lang = app.language();
    let content = col().w_full().padding(FIELDS_PADDING).gap(16.0);
    if form.is_cortina {
        return (
            content.child(
                ui::copy(
                    lang.tr(
                        "The built-in catalog does not contain cortinas.",
                        "Le catalogue intégré ne contient pas de cortinas.",
                        "El catálogo integrado no contiene cortinas.",
                    ),
                    kit,
                )
                .wrap(),
            ),
            None,
        );
    }

    let title = optional(&form.title);
    let orchestra = form
        .orchestra_draft
        .as_ref()
        .and_then(optional)
        .or_else(|| {
            form.orchestra
                .map(|index| form.orchestras[index].1.as_str())
        });
    let orchestra_key = catalog::key(orchestra.unwrap_or_default());
    if title.is_none()
        || orchestra_key.is_empty()
        || orchestra_key == catalog::key(UNKNOWN_ORCHESTRA)
    {
        return (content.child(ui::copy(lang.tr(
            "Enter a title and an orchestra in Information to search the built-in catalog.",
            "Renseignez le titre et l’orchestre dans Informations pour chercher dans le catalogue intégré.",
            "Indica el título y la orquesta en Información para buscar en el catálogo integrado.",
        ), kit).wrap()), None);
    }

    let Ok((catalog, _)) = &app.catalog else {
        return (
            content.child(
                ui::copy(
                    lang.tr(
                        "The built-in catalog is unavailable.",
                        "Le catalogue intégré est indisponible.",
                        "El catálogo integrado no está disponible.",
                    ),
                    kit,
                )
                .wrap(),
            ),
            None,
        );
    };
    let orchestras: Vec<_> = form
        .orchestras
        .iter()
        .filter_map(|(id, name)| id.filter(|_| catalog::key(name) == orchestra_key))
        .collect();
    let recordings: Vec<_> = catalog
        .tracks
        .iter()
        .filter(|track| !track.is_cortina && orchestras.contains(&track.primary_orchestra_id))
        .collect();
    let credited_singers = form
        .singers
        .selected
        .iter()
        .map(String::as_str)
        .chain(form.singers.draft.as_ref().and_then(optional))
        .chain(
            recordings
                .iter()
                .flat_map(|track| track.singers.iter().map(String::as_str)),
        );
    let search = title::Search::new(
        title.unwrap_or_default(),
        orchestra.unwrap_or_default(),
        form.singers
            .available
            .iter()
            .map(String::as_str)
            .chain(optional(&form.artist)),
        credited_singers,
    );
    let matches: Vec<_> = recordings
        .into_iter()
        .filter(|track| search.matches(&track.title))
        .collect();
    let content = content.child(
        text(format!(
            "{} · {}",
            title.unwrap_or_default(),
            orchestra.unwrap_or_default()
        ))
        .font(kit.ty.body_medium)
        .color(kit.c.text_strong)
        .wrap(),
    );
    if matches.is_empty() {
        return (content.child(ui::copy(lang.tr(
            "No recording found in the built-in catalog. You can adjust the title or orchestra in Information.",
            "Aucun enregistrement trouvé dans le catalogue intégré. Vous pouvez ajuster le titre ou l’orchestre dans Informations.",
            "No se encontró ninguna grabación en el catálogo integrado. Puedes ajustar el título o la orquesta en Información.",
        ), kit).wrap()), None);
    }

    let track_id = form.id;
    let selected = match matches.as_slice() {
        [track] => Some(*track),
        _ => matches
            .iter()
            .copied()
            .find(|track| Some(track.id) == form.database_selection),
    };
    let mut content = content;
    if matches.len() > 1 {
        content = content.child(
            col()
                .w_full()
                .gap(8.0)
                .child(
                    ui::copy(
                        lang.tr(
                            "Choose a recording version.",
                            "Choisissez une version de l’enregistrement.",
                            "Elige una versión de la grabación.",
                        ),
                        kit,
                    )
                    .wrap(),
                )
                .children(matches.into_iter().map(|track| {
                    let id = track.id;
                    let is_selected = Some(id) == form.database_selection;
                    let date = date(track, lang).to_owned();
                    let mut details =
                        format!("{} · {}", track.track_type, track.singer_credit(lang));
                    if catalog::key(&track.title) != catalog::key(title.unwrap_or_default()) {
                        details = format!("{} · {details}", track.title);
                    }
                    let choice =
                        rune_kit::RadioItem::new(format!("{date} · {details}"), is_selected)
                            .key(format!("track-database-recording-{id}"))
                            .content(
                                row()
                                    .gap(12.)
                                    .center_y()
                                    .child(
                                        text(date)
                                            .font(kit.ty.ui_medium)
                                            .color(kit.c.text_strong)
                                            .min_w(94.),
                                    )
                                    .child(
                                        text(details)
                                            .font(kit.ty.ui)
                                            .color(kit.c.text_base)
                                            .shrink()
                                            .min_w(0.)
                                            .wrap(),
                                    ),
                            )
                            .on_select(move |app: &mut App| {
                                if let Some(form) = app
                                    .music
                                    .track_form
                                    .as_mut()
                                    .filter(|form| form.id == track_id)
                                {
                                    form.database_selection = Some(id);
                                }
                            })
                            .build(kit)
                            .w_full()
                            .px(10.)
                            .py(8.)
                            .radius(6.)
                            .focus_selected(is_selected);
                    if is_selected {
                        choice
                            .fill(kit.c.text_base.alpha(0.10))
                            .border(1., kit.c.text_base)
                    } else {
                        choice.border(1., kit.c.text_base.alpha(0.22))
                    }
                })),
        );
    }
    if let Some(track) = selected {
        let id = track.id;
        content = content.child(recording_fields(track, lang, kit));
        if form.database_dialog {
            return (content, Some(id));
        }
        content = content.child(
            row()
                .w_full()
                .flex_wrap()
                .gap(8.0)
                .center_y()
                .child(
                    Button::new(lang.tr(
                        "Use this information",
                        "Utiliser ces informations",
                        "Usar estos datos",
                    ))
                    .variant(ButtonVariant::Outline)
                    .on_press(move |app: &mut App| apply(app, track_id, id))
                    .build(kit)
                    .key("track-database-apply"),
                )
                .child(
                    ui::copy(
                        lang.tr(
                            "Review the changes in Information before saving.",
                            "Relisez les modifications dans Informations avant d’enregistrer.",
                            "Revisa los cambios en Información antes de guardar.",
                        ),
                        kit,
                    )
                    .wrap(),
                ),
        );
    }
    (content, None)
}

fn date(track: &Track, lang: Language) -> &str {
    if track.date.is_empty() {
        lang.tr("Unknown date", "Date inconnue", "Fecha desconocida")
    } else {
        &track.date
    }
}

fn recording_fields(track: &Track, lang: Language, kit: &Kit) -> El {
    col().w_full().gap(8.0).children(
        [
            (lang.tr("Title", "Titre", "Título"), track.title.clone()),
            (
                lang.tr("Orchestra", "Orchestre", "Orquesta"),
                track.primary.clone(),
            ),
            (
                lang.tr(
                    "Recording date",
                    "Date d’enregistrement",
                    "Fecha de grabación",
                ),
                date(track, lang).into(),
            ),
            (
                lang.tr("Musical type", "Type musical", "Tipo musical"),
                track.track_type.clone(),
            ),
            (lang.tr("Voice", "Voix", "Voz"), track.singer_credit(lang)),
        ]
        .into_iter()
        .map(|(label, value)| {
            col().gap(2.0).child(ui::copy(label, kit)).child(
                text(value)
                    .font(kit.ty.body)
                    .color(kit.c.text_strong)
                    .wrap(),
            )
        }),
    )
}

fn apply(app: &mut App, track_id: i64, recording_id: i64) {
    let (Some(form), Ok((catalog, _))) = (&mut app.music.track_form, &app.catalog) else {
        return;
    };
    if form.id != track_id
        || !(form.tab == SettingsTab::Database
            || (form.tab == SettingsTab::Information && form.database_dialog))
    {
        return;
    }
    let Some(recording) = catalog.tracks.iter().find(|track| track.id == recording_id) else {
        return;
    };
    let Some(orchestra) = form
        .orchestras
        .iter()
        .position(|(id, _)| *id == Some(recording.primary_orchestra_id))
    else {
        return;
    };
    form.title = TextEdit::new(&recording.title);
    form.date = TextEdit::new(&recording.date);
    form.track_type.clone_from(&recording.track_type);
    form.type_draft = None;
    form.orchestra = Some(orchestra);
    form.orchestra_draft = None;
    form.singers.selected.clone_from(&recording.singers);
    form.singers.draft = None;
    form.instrumental_override = recording.singers.is_empty().then_some(recording.is_instrumental());
    form.database_selection = None;
    form.database_dialog = false;
    form.tab = SettingsTab::Information;
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Env, Runtime};

    fn click(runtime: &mut Runtime<App>, key: &str) {
        let (x, y) = runtime.find(key).unwrap_or_else(|| panic!("missing {key}"));
        runtime.pointer_move(x, y);
        runtime.pointer_down(x, y);
        runtime.pointer_up(x, y);
        runtime.frame(0.3);
    }

    #[test]
    fn looks_up_mala_junta_from_information() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("lookup.sqlite");
        catalog::seed_user_tracks(&path, &[1]).unwrap();
        let (_, mut settings) = catalog::open(&path).unwrap();
        settings.set_language(Language::French).unwrap();
        settings
            .db
            .execute_batch(
                "BEGIN;
                UPDATE track_orchestras SET orchestra_id = (SELECT id FROM orchestras WHERE name = 'Osvaldo PUGLIESE')
                WHERE track_id = 1;
                DELETE FROM track_singers WHERE track_id = 1;
                UPDATE tracks SET is_local = 1, title = 'Mala Junta', date = NULL,
                primary_orchestra_id = (SELECT id FROM orchestras WHERE name = 'Osvaldo PUGLIESE'),
                bpm = 119, rating = 4 WHERE id = 1;
                COMMIT;",
            )
            .unwrap();
        let mut runtime = rune::App::new(ui::spec())
            .init(move || {
                let mut app = App::new(catalog::open(&path));
                super::super::open(&mut app, 1);
                app
            })
            .headless_runtime((760.0, 740.0), Env::default());
        runtime.frame(0.3);
        click(&mut runtime, "track-catalog-search");
        assert!(runtime.find("track-catalog-confirm").is_none());
        let rows: Vec<_> = runtime.elements().into_iter()
            .filter(|el| el.key.as_deref().is_some_and(|key| key.starts_with("track-database-recording-")))
            .map(|el| el.rect)
            .collect();
        assert_eq!(rows.len(), 4);
        assert!(rows.iter().all(|[_, _, w, h]| *w > 400. && *h < 48.), "{rows:?}");
        click(&mut runtime, "track-database-recording--2021990");
        click(&mut runtime, "track-catalog-cancel");
        assert!(runtime
            .state
            .music
            .track_form
            .as_ref()
            .unwrap()
            .date
            .text
            .is_empty());
        click(&mut runtime, "track-catalog-search");
        assert!(runtime.find("track-catalog-confirm").is_none());
        click(&mut runtime, "track-database-recording--2021857");
        click(&mut runtime, "track-catalog-confirm");
        let form = runtime.state.music.track_form.as_ref().unwrap();
        assert!(!form.database_dialog);
        assert_eq!(form.date.text, "1943-08-27");
        assert_eq!(form.bpm.text, "119");
        assert_eq!(form.rating, Some(4));
        assert!(TrackForm::read(&settings, 1).unwrap().date.text.is_empty());
        click(&mut runtime, "music-track-save");
        assert_eq!(
            TrackForm::read(&settings, 1).unwrap().date.text,
            "1943-08-27"
        );
    }

    #[test]
    fn selects_a_builtin_recording_and_waits_for_save() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("database-tab.sqlite");
        crate::catalog::seed_user_tracks(&path, &[3682]).unwrap();
        let (_, settings) = catalog::open(&path).unwrap();
        settings
            .db
            .execute_batch(
                "UPDATE tracks SET is_local = 1,
                     title = '04 - Juan D-Arienzo con Alberto Echague - Paciéncia_Instrumental_1951-09-14 (remaster (HQ))',
                     date = '1950', bpm = 120, rating = 4, comments = 'Keep this comment'
                 WHERE id = 3682;",
            )
            .unwrap();
        let saved_information = || {
            settings
                .db
                .query_row(
                    "SELECT title, date, bpm, rating, comments FROM tracks WHERE id = 3682",
                    [],
                    |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, String>(1)?,
                            row.get::<_, f64>(2)?,
                            row.get::<_, i64>(3)?,
                            row.get::<_, String>(4)?,
                        ))
                    },
                )
                .unwrap()
        };
        let original = saved_information();
        let mut runtime = rune::App::new(ui::spec())
            .init(move || {
                let mut app = App::new(catalog::open(&path));
                super::super::open(&mut app, 3682);
                app
            })
            .headless_runtime((760.0, 740.0), Env::default());
        runtime.frame(0.0);

        runtime.set_viewport((340.0, 360.0), 1.0);
        runtime.frame(0.3);
        click(&mut runtime, "track-tab-database");
        assert!(runtime.find("music-track-database-scroll").is_some());
        runtime.set_viewport((760.0, 740.0), 1.0);
        runtime.frame(0.3);
        assert!(runtime.find("track-database-recording-3682").is_none());
        assert!(runtime.find("track-database-apply").is_none());
        click(&mut runtime, "track-database-recording--2015203");
        let (x, y) = runtime.find("music-track-database-scroll").unwrap();
        runtime.wheel(x, y, -1000.0);
        runtime.frame(0.3);
        click(&mut runtime, "track-database-apply");
        assert!(runtime.find("music-track-form-scroll").is_some());
        assert_eq!(saved_information(), original);

        click(&mut runtime, "music-track-save");
        assert_eq!(
            saved_information(),
            (
                "Paciencia".into(),
                "1951-09-14".into(),
                original.2,
                original.3,
                original.4
            ),
        );
        let singers = settings.db.prepare(
            "SELECT name FROM track_singers JOIN singers ON singers.id = track_singers.singer_id
             WHERE track_singers.track_id = 3682",
        ).unwrap().query_map([], |row| row.get::<_, String>(0)).unwrap()
            .collect::<rusqlite::Result<Vec<_>>>().unwrap();
        assert_eq!(singers, ["Alberto Echagüe"]);
    }
}
