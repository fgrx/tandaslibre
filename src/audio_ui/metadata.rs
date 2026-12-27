use super::{action, copy, AudioDialog, ButtonVariant, Dialog, El, Kit};
use crate::{
    catalog::{Catalog, Settings},
    diagnostics,
    i18n::Language,
    library,
    ui::App,
};
use rune::{col, row, text, Tx};
use std::{
    path::Path,
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
};

const STATUS: &str = "guess-track-metadata-status";

#[derive(Default)]
pub(super) enum Scan {
    #[default]
    Idle,
    Running(Receiver<Result<(usize, usize), String>>),
    Finished(Result<(usize, usize), String>),
}

impl Scan {
    pub(super) fn running(&self) -> bool {
        matches!(self, Self::Running(_))
    }

    pub(super) fn poll(&mut self, settings: &Settings, catalog: &mut Catalog) -> Option<bool> {
        let Self::Running(receiver) = self else {
            return None;
        };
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
        let result = result.and_then(|report| {
            if report.0 > 0 {
                settings.refresh_local_tracks(catalog).map_err(|error| {
                    diagnostics::failure("library", "Could not reload track metadata", &error);
                    lang.tr(
                        "Changes saved. Restart the app to reload the tracks.",
                        "Modifications enregistrées. Relancez l’application pour recharger les morceaux.",
                        "Cambios guardados. Reinicia la aplicación para recargar los temas.",
                    ).to_owned()
                })?;
            }
            Ok(report)
        });
        let refreshed = matches!(&result, Ok((updated, _)) if *updated > 0);
        *self = Self::Finished(result);
        Some(refreshed)
    }

    pub(super) fn completion(&self, lang: Language) -> Option<(&'static str, String)> {
        let Self::Finished(result) = self else {
            return None;
        };
        Some(match result {
            Ok((updated, total)) => (
                lang.tr(
                    "Analysis complete",
                    "Analyse terminée",
                    "Análisis terminado",
                ),
                match lang {
                    Language::English => format!("{updated} tracks updated out of {total}."),
                    Language::French => format!("Morceaux modifiés : {updated} sur {total}."),
                    Language::Spanish => format!("Temas actualizados: {updated} de {total}."),
                },
            ),
            Err(error) => (
                lang.tr(
                    "Could not update track information",
                    "Impossible de mettre à jour les informations des morceaux",
                    "No se pudo actualizar la información de los temas",
                ),
                error.clone(),
            ),
        })
    }

    pub(super) fn view(&self, lang: Language, kit: &Kit, available: bool) -> El {
        let mut section = col()
            .gap(8.0)
            .child(text(lang.tr("Track information", "Informations des morceaux", "Información de los temas"))
                .font(kit.ty.body_medium).color(kit.c.text_base))
            .child(copy(lang.tr(
                "Look for titles, orchestras, singers, track types and recording dates, and identify instrumentals using file names, audio tags and the built-in catalog.",
                "Retrouvez les titres, les orchestres, les chanteurs, les types de danse et les dates d’enregistrement, et identifiez les instrumentaux à partir des noms de fichiers, des tags audio et du catalogue intégré.",
                "Busca títulos, orquestas, cantantes, tipos de baile y fechas de grabación, e identifica temas instrumentales a partir de los nombres de archivo, las etiquetas de audio y el catálogo integrado.",
            ), kit).wrap())
            .child(row().child(
                action(lang.tr("Guess track information", "Deviner les informations des morceaux", "Deducir la información de los temas"))
                    .disabled(!available)
                    .on_press(|app| set_confirmation(app, true))
                    .build(kit)
                    .key("guess-track-metadata"),
            ));
        if self.running() {
            section = section.child(
                row()
                    .gap(8.0)
                    .center_y()
                    .child(crate::loading::dancers(kit))
                    .child(
                        copy(
                            lang.tr(
                                "Analyzing tracks",
                                "Analyse des morceaux en cours",
                                "Analizando temas",
                            ),
                            kit,
                        )
                        .wrap(),
                    )
                    .key(STATUS),
            );
        } else if let Some((title, detail)) = self.completion(lang) {
            let mut status = copy(format!("{title} — {detail}"), kit).wrap().key(STATUS);
            if matches!(self, Self::Finished(Err(_))) {
                status = status.color(kit.c.danger.fg);
            }
            section = section.child(status);
        }
        section.into()
    }
}

fn set_confirmation(app: &mut App, open: bool) {
    if let Some(AudioDialog::Settings {
        confirm_metadata, ..
    }) = &mut app.audio.dialog
    {
        *confirm_metadata = open;
    }
}

pub(super) fn confirmation(app: &App, kit: &Kit, lang: Language, layers: &mut Vec<El>) {
    let cancel = |app: &mut App| set_confirmation(app, false);
    Dialog::new("guess-track-metadata-confirmation", lang.tr(
        "Guess track information?",
        "Deviner les informations des morceaux ?",
        "¿Deducir la información de los temas?",
    ))
    .width(540.0)
    .fit()
    .open(true)
    .close_label(lang.close())
    .on_close(cancel)
    .child(col().padding(16.0).gap(12.0)
        .child(copy(lang.tr(
            "This will modify the database. Detected titles, credits, track types and dates may replace existing values, including manual edits. Saved voice choices are kept. Tracks identified as instrumental lose their singer credits.",
            "Cette opération modifiera la base de données. Les titres, crédits, types de danse et dates détectés pourront écraser les valeurs existantes, y compris les corrections manuelles. Les choix de voix enregistrés sont conservés. Les crédits de chant des morceaux identifiés comme instrumentaux seront retirés.",
            "Esta operación modificará la base de datos. Los títulos, créditos, tipos de baile y fechas detectados pueden sustituir los valores existentes, incluidas las correcciones manuales. Se conservan las opciones de voz guardadas. Se quitarán los créditos de cantantes de los temas identificados como instrumentales.",
        ), kit).wrap())
        .child(copy(lang.tr(
            "Before continuing, we recommend using “Back up database only” in Management. Only imported tracks with linked audio are affected, excluding cortinas. Audio files will stay unchanged.",
            "Avant de continuer, il est recommandé d’utiliser « Sauvegarder la base seule » dans Gestion. Seuls les morceaux importés avec un fichier audio associé sont concernés, hors cortinas. Les fichiers audio ne seront pas modifiés.",
            "Antes de continuar, se recomienda usar «Copiar solo la base de datos» en Gestión. Solo se aplica a los temas importados con audio vinculado, excepto las cortinas. Los archivos de audio no se modificarán.",
        ), kit).wrap())
        .child(row().gap(8.0).flex_wrap().justify_end()
            .child(action(lang.cancel()).variant(ButtonVariant::Outline).on_press(cancel)
                .build(kit).key("cancel-guess-track-metadata"))
            .child(action(lang.tr("Start analysis", "Lancer l’analyse", "Iniciar análisis"))
                .disabled(!app.audio.can_organize(app))
                .on_press_tx(start)
                .build(kit).key("confirm-guess-track-metadata"))))
    .build(kit, layers);
}

fn start(app: &mut App, tx: &mut Tx) {
    set_confirmation(app, false);
    if !app.audio.can_organize(app) {
        return;
    }
    let Ok((_, settings)) = &app.catalog else {
        return;
    };
    let database = settings.database_path().to_owned();
    let directory = settings.music_directory().map(Path::to_owned);
    let wake = app.audio.waker.clone();
    let (sender, receiver) = mpsc::channel();
    let worker = thread::Builder::new()
        .name("library-metadata".into())
        .spawn(move || {
            let result =
                library::guess_track_metadata(&database, directory.as_deref()).map_err(|error| {
                    diagnostics::failure("library", "Could not guess track metadata", &error);
                    error.to_string()
                });
            let _ = sender.send(result);
            if let Some(wake) = wake {
                wake();
            }
        });
    app.audio.metadata_scan = match worker {
        Ok(_) => Scan::Running(receiver),
        Err(error) => Scan::Finished(Err(error.to_string())),
    };
    tx.scroll_into_view(STATUS);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{catalog, ui};
    use std::{
        fs,
        time::{Duration, Instant},
    };

    fn click(rt: &mut rune::Runtime<App>, key: &str) {
        let (x, y) = rt
            .find(key)
            .unwrap_or_else(|| panic!("Missing control: {key}"));
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.3);
    }

    #[test]
    fn guesses_track_information_only_after_confirmation() {
        let temp = tempfile::tempdir().unwrap();
        let database = temp.path().join("catalog.sqlite");
        fs::write(&database, catalog::SHIPPED_DATABASE).unwrap();
        catalog::open(&database).unwrap();
        let mut db = catalog::connect(&database).unwrap();
        let audio = temp.path().join("Biagi - Tu melodia - Vals.wav");
        let instrumental = temp.path().join("Instrumental.wav");
        let unknown = temp.path().join("Sans correspondance.wav");
        let vocal_folder = temp.path().join("Osvaldo Pugliese/instrumental");
        fs::create_dir_all(&vocal_folder).unwrap();
        let filename_credit = vocal_folder.join("Osvaldo Pugliese, Roberto Chanel - Tiempo.wav");
        let title_credit = temp.path().join("Piste 04.wav");
        let catalog_title = temp.path().join("Piste 05.wav");
        let short_title = temp.path().join("04 - Remembranza.wav");
        let ambiguous = temp.path().join("D’Arienzo - La Cumparsita.wav");
        let missing = temp.path().join("Instrumental - manquant.wav");
        let cortina = temp.path().join("Instrumental - cortina.wav");
        for path in [
            &audio,
            &instrumental,
            &unknown,
            &filename_credit,
            &title_credit,
            &catalog_title,
            &short_title,
            &ambiguous,
            &cortina,
        ] {
            library::tests::write_click_track(fs::File::create(path).unwrap());
        }
        let singer = db
            .query_row("SELECT min(id) FROM singers", [], |row| {
                row.get::<_, i64>(0)
            })
            .unwrap();
        let mut writer = library::TrackWriter::default();
        let tx = db.transaction().unwrap();
        let mut insert = |path: &Path, is_cortina, orchestra| {
            writer
                .insert(
                    &tx,
                    path.to_str().unwrap(),
                    "Titre manuel",
                    library::TrackClassification {
                        orchestra,
                        singers: vec![singer],
                        track_type: None,
                        date: None,
                        is_cortina,
                        instrumental_override: None,
                    },
                    Some(123.0),
                )
                .unwrap()
        };
        let known_id = insert(&audio, false, None);
        let instrumental_id = insert(&instrumental, false, None);
        let unknown_id = insert(&unknown, false, None);
        let filename_id = insert(&filename_credit, false, None);
        let title_id = insert(&title_credit, false, None);
        let catalog_id = insert(&catalog_title, false, Some(2));
        let short_title_id = insert(&short_title, false, Some(28));
        let ambiguous_id = insert(&ambiguous, false, None);
        let missing_id = insert(&missing, false, None);
        let cortina_id = insert(&cortina, true, None);
        tx.execute(
            "UPDATE tracks SET title = 'Autre titre (avec Echague) (29/10/1937)' WHERE id = ?1",
            [title_id],
        )
        .unwrap();
        tx.execute(
            "UPDATE tracks SET title = 'Tu melodía' WHERE id = ?1",
            [catalog_id],
        )
        .unwrap();
        tx.execute(
            "UPDATE tracks SET title = 'Remembranza' WHERE id = ?1",
            [short_title_id],
        )
        .unwrap();
        tx.execute(
            "UPDATE track_singers SET singer_id = (SELECT id FROM singers WHERE name = 'Jorge Maciel')
             WHERE track_id = ?1",
            [short_title_id],
        )
        .unwrap();
        tx.execute(
            "UPDATE tracks SET date = '1950' WHERE id = ?1",
            [ambiguous_id],
        )
        .unwrap();
        tx.execute(
            "DELETE FROM track_singers WHERE track_id IN (?1, ?2, ?3, ?4)",
            [filename_id, title_id, catalog_id, ambiguous_id],
        )
        .unwrap();
        tx.commit().unwrap();
        let music_directory = temp.path().to_owned();
        let mut rt = rune::App::new(ui::spec())
            .init(move || {
                let (catalog, mut settings) = catalog::open(&database).unwrap();
                settings.set_language(Language::French).unwrap();
                settings
                    .set_music_directory(music_directory.clone())
                    .unwrap();
                App::new(Ok((catalog, settings)))
            })
            .headless_runtime((640.0, 480.0), rune::Env::default());
        rt.frame(0.0);
        click(&mut rt, "settings");
        click(&mut rt, "t-management");
        rt.update(|_, tx| tx.scroll_into_view("guess-track-metadata"));
        rt.frame(0.3);
        click(&mut rt, "guess-track-metadata");
        assert!(rt.elements().iter().any(|item| {
            !item.exiting
                && item.visible[3] > 0.0
                && item
                    .text
                    .as_deref()
                    .is_some_and(|text| text.contains("modifiera la base de données"))
        }));
        click(&mut rt, "cancel-guess-track-metadata");
        assert!(matches!(rt.state.audio.metadata_scan, Scan::Idle));

        click(&mut rt, "guess-track-metadata");
        click(&mut rt, "confirm-guess-track-metadata");
        let deadline = Instant::now() + Duration::from_secs(5);
        while rt.state.audio.metadata_scan.running() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(5));
            rt.frame(0.01);
        }
        assert!(matches!(
            rt.state.audio.metadata_scan,
            Scan::Finished(Ok((6, 9)))
        ));
        let (catalog, _) = rt.state.catalog.as_ref().unwrap();
        let known = catalog.find_track(known_id).unwrap();
        assert_eq!(known.title, "Tu Melodía");
        assert_eq!(known.primary_orchestra_id, 2);
        assert_eq!(known.orchestras, [2]);
        assert_eq!(known.singers, ["Jorge Ortiz"]);
        assert_eq!(known.bpm, Some(123.0));
        assert_eq!(known.date, "1945-05-25");
        assert_eq!(catalog.find_track(catalog_id).unwrap().date, "1945-05-25");
        assert_eq!(
            catalog.find_track(short_title_id).unwrap().date,
            "1956-07-04"
        );
        assert_eq!(catalog.find_track(ambiguous_id).unwrap().date, "1950");
        assert_eq!(
            catalog.find_track(filename_id).unwrap().singers,
            ["Roberto Chanel"]
        );
        assert_eq!(catalog.find_track(filename_id).unwrap().date, "1946-07-31");
        assert_eq!(
            catalog.find_track(title_id).unwrap().singers,
            ["Alberto Echagüe"]
        );
        assert_eq!(catalog.find_track(title_id).unwrap().date, "1937-10-29");
        // Even a filename containing "Instrumental" must respect a saved vocal track.
        for id in [instrumental_id, unknown_id, missing_id, cortina_id] {
            let track = catalog.find_track(id).unwrap();
            assert!(!track.is_instrumental());
            assert_eq!(track.title, "Titre manuel");
            assert_eq!(track.singers.len(), 1);
        }
    }
}
