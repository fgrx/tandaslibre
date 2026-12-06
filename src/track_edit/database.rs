use super::{optional, SettingsTab, TrackForm, FIELDS_PADDING};
use crate::{
    appearance::Button,
    catalog::{self, Track},
    i18n::Language,
    library::UNKNOWN_ORCHESTRA,
    ui::{self, App},
};
use rune::{col, row, text, El, Icon, TextEdit};
use rune_kit::{ButtonVariant, Kit};

mod title;

pub(super) const ICON: Icon = Icon::svg(
    "track-database",
    r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><ellipse cx="12" cy="5" rx="8" ry="3"/><path d="M4 5v14a8 3 0 0 0 16 0V5M4 12a8 3 0 0 0 16 0"/></svg>"#,
);

pub(super) fn fields(app: &App, form: &TrackForm) -> El {
    let kit = &app.dialog_kit();
    let lang = app.language();
    let content = col().w_full().padding(FIELDS_PADDING).gap(16.0);
    if form.is_cortina {
        return content.child(
            ui::copy(
                lang.tr(
                    "The built-in catalog does not contain cortinas.",
                    "Le catalogue intégré ne contient pas de cortinas.",
                    "El catálogo integrado no contiene cortinas.",
                ),
                kit,
            )
            .wrap(),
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
        return content.child(ui::copy(lang.tr(
            "Enter a title and an orchestra in Information to search the built-in catalog.",
            "Renseignez le titre et l’orchestre dans Informations pour chercher dans le catalogue intégré.",
            "Indica el título y la orquesta en Información para buscar en el catálogo integrado.",
        ), kit).wrap());
    }

    let Ok((catalog, _)) = &app.catalog else {
        return content.child(
            ui::copy(
                lang.tr(
                    "The built-in catalog is unavailable.",
                    "Le catalogue intégré est indisponible.",
                    "El catálogo integrado no está disponible.",
                ),
                kit,
            )
            .wrap(),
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
        return content.child(ui::copy(lang.tr(
            "No recording found in the built-in catalog. You can adjust the title or orchestra in Information.",
            "Aucun enregistrement trouvé dans le catalogue intégré. Vous pouvez ajuster le titre ou l’orchestre dans Informations.",
            "No se encontró ninguna grabación en el catálogo integrado. Puedes ajustar el título o la orquesta en Información.",
        ), kit).wrap());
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
                            "Choose an recording version.",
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
                    let details = format!("{} · {}", track.track_type, singers(track, lang));
                    row()
                        .w_full()
                        .flex_wrap()
                        .gap(8.0)
                        .center_y()
                        .child(
                            Button::new(format!("{date} · {details}"))
                                .label_with(move |font, color| {
                                    text(date).font(font).color(color).into()
                                })
                                .variant(if is_selected {
                                    ButtonVariant::Neutral
                                } else {
                                    ButtonVariant::Outline
                                })
                                .on_press(move |app: &mut App| {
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
                                .key(format!("track-database-recording-{id}"))
                                .focus_selected(is_selected),
                        )
                        .child(ui::copy(details, kit).wrap())
                })),
        );
    }
    if let Some(track) = selected {
        let id = track.id;
        content = content.child(recording_fields(track, lang, kit)).child(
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
    content
}

fn date(track: &Track, lang: Language) -> &str {
    if track.date.is_empty() {
        lang.tr("Unknown date", "Date inconnue", "Fecha desconocida")
    } else {
        &track.date
    }
}

fn singers(track: &Track, lang: Language) -> String {
    if track.singers.is_empty() {
        lang.tr(
            "No singers listed",
            "Aucun chanteur indiqué",
            "Sin cantantes indicados",
        )
        .into()
    } else {
        track.singers.join(", ")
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
            (
                lang.tr("Singers", "Chanteurs", "Cantantes"),
                singers(track, lang),
            ),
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
    if form.id != track_id || form.tab != SettingsTab::Database {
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
    form.database_selection = None;
    form.tab = SettingsTab::Information;
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Env, Runtime};

    #[test]
    fn selects_a_builtin_recording_and_waits_for_save() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("database-tab.sqlite");
        std::fs::write(&path, catalog::SHIPPED_DATABASE).unwrap();
        let (_, settings) = catalog::open(&path).unwrap();
        settings
            .db
            .execute_batch(
                "UPDATE tracks SET is_user_track = 1, is_local = 1,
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
        let click = |runtime: &mut Runtime<App>, key| {
            let (x, y) = runtime.find(key).unwrap_or_else(|| panic!("missing {key}"));
            runtime.pointer_move(x, y);
            runtime.pointer_down(x, y);
            runtime.pointer_up(x, y);
            runtime.frame(0.3);
        };

        runtime.set_viewport((340.0, 360.0), 1.0);
        runtime.frame(0.3);
        click(&mut runtime, "track-tab-database");
        assert!(runtime.find("music-track-database-scroll").is_some());
        runtime.set_viewport((760.0, 740.0), 1.0);
        runtime.frame(0.3);
        assert!(runtime.find("track-database-recording-3682").is_none());
        assert!(runtime.find("track-database-apply").is_none());
        click(&mut runtime, "track-database-recording-3555");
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
