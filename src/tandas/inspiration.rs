use super::{
    add_to_draft, track_preview_button,
    track_matching::{same_era, TrackFit, TrackProfile},
    track_text, track_title, PreviewRow, TandaForm,
};
use crate::{
    appearance::IconButton,
    audio,
    catalog::{self, Catalog, Track},
    library::UNKNOWN_ORCHESTRA,
    music_ui::{self, ADD_ICON},
    ui::{self, App},
};
use rune::{col, row, text, El, Icon, ScrollSpec};
use rune_kit::{ControlSize, Kit, ScrollBar, ScrollBarStyle};
use std::{cmp::Ordering, collections::HashMap};

pub(super) const ICON: Icon = Icon::svg(
    "tanda-inspiration",
    r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">
        <path d="M9 17v-1c0-1.6-2.5-2.5-2.5-5.5a5.5 5.5 0 0 1 11 0c0 3-2.5 3.9-2.5 5.5v1zM9.5 20h5M11 22h2M12 1v1M4.5 4l1 1M2 10.5h1.5M19.5 4l-1 1M22 10.5h-1.5"/>
    </svg>"#,
);

const LOCAL_BATCH: usize = 6;
const DISCOVERY_BATCH: usize = 8;

#[derive(Clone, Copy)]
pub(super) struct Limits {
    local: usize,
    discovery: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self { local: LOCAL_BATCH, discovery: DISCOVERY_BATCH }
    }
}

struct Profile<'a> {
    tracks: Vec<&'a Track>,
    fallback_type: Option<&'a str>,
    fallback_orchestra: Option<i64>,
}

struct Fit {
    musical_type: usize,
    orchestra: usize,
    profile: Option<TrackFit>,
    vocals: usize,
}

impl Fit {
    fn compare(&self, other: &Self) -> Ordering {
        (self.musical_type, self.orchestra)
            .cmp(&(other.musical_type, other.orchestra))
            .then_with(|| match (&self.profile, &other.profile) {
                (Some(left), Some(right)) => left.compare(right),
                _ => Ordering::Equal,
            })
            .then_with(|| self.vocals.cmp(&other.vocals))
    }
}

impl Profile<'_> {
    fn fit(&self, candidate: &Track) -> Option<Fit> {
        if candidate.is_cortina {
            return None;
        }
        let musical_type = if self.tracks.is_empty() {
            match self.fallback_type {
                Some(ty) if ty != candidate.track_type => return None,
                _ => 0,
            }
        } else {
            let count = self
                .tracks
                .iter()
                .filter(|track| track.track_type == candidate.track_type)
                .count();
            if count == 0 {
                return None;
            }
            count
        };
        let orchestra = if let Some(id) = self.fallback_orchestra {
            usize::from(has_orchestra(candidate, id))
        } else {
            self.tracks
                .iter()
                .filter(|track| track.track_type == candidate.track_type)
                .filter(|track| {
                    (track.primary != UNKNOWN_ORCHESTRA
                        && has_orchestra(candidate, track.primary_orchestra_id))
                        || track
                            .orchestras
                            .iter()
                            .any(|&id| has_orchestra(candidate, id))
                })
                .count()
        };
        if self.tracks.is_empty() && self.fallback_type.is_none() && orchestra == 0 {
            return None;
        }
        let references = || {
            self.tracks
                .iter()
                .copied()
                .filter(|track| track.track_type == candidate.track_type)
        };
        let dated = references().any(|track| track.year.is_some());
        let profile = references()
            .filter(|track| {
                orchestra > 0
                    || !dated
                    || (track.year.is_some() && same_era(track.year, candidate.year))
            })
            .map(|track| TrackProfile::from(track).fit(candidate))
            .max_by(TrackFit::compare);
        if !self.tracks.is_empty() && profile.is_none() {
            return None;
        }
        let instrumental = candidate.is_instrumental();
        let vocals = references()
            .filter(|track| {
                if instrumental || candidate.singers.is_empty() {
                    track.is_instrumental() == instrumental && track.singers.is_empty()
                } else {
                    candidate.singers.iter().any(|singer| track.singers.contains(singer))
                }
            })
            .count();
        Some(Fit {
            musical_type,
            orchestra,
            profile,
            vocals,
        })
    }

    fn ranked<'a>(&self, tracks: &'a [Track]) -> Vec<&'a Track> {
        let mut ranked = tracks
            .iter()
            .filter_map(|track| self.fit(track).map(|fit| (fit, track)))
            .collect::<Vec<_>>();
        ranked.sort_by(|(left_fit, left), (right_fit, right)| {
            right_fit
                .compare(left_fit)
                .then_with(|| left.id.cmp(&right.id))
        });
        ranked.into_iter().map(|(_, track)| track).collect()
    }
}

fn has_orchestra(track: &Track, id: i64) -> bool {
    track.primary_orchestra_id == id || track.orchestras.contains(&id)
}

fn available(track: &Track) -> bool {
    track
        .playback_path()
        .is_some_and(audio::local_file_available)
}

// Library copies and TangoDB recordings have different IDs. Match their musical
// metadata too, keeping distinct recording dates for the same title.
type Recordings<'a> = HashMap<(i64, &'a str, String), Vec<&'a str>>;

fn recording_key(track: &Track) -> (i64, &str, String) {
    (
        track.primary_orchestra_id,
        &track.track_type,
        catalog::key(&track.title),
    )
}

fn recordings<'a>(tracks: impl IntoIterator<Item = &'a Track>) -> Recordings<'a> {
    let mut index = Recordings::new();
    for track in tracks {
        if !track.is_cortina && !track.title.is_empty() {
            index
                .entry(recording_key(track))
                .or_default()
                .push(&track.date);
        }
    }
    index
}

fn dates_match(left: &str, right: &str) -> bool {
    left == right
        || (!left.is_empty()
            && !right.is_empty()
            && (left.starts_with(right) || right.starts_with(left)))
}

fn contains_recording(
    index: &Recordings<'_>,
    track: &Track,
    matches_date: impl Fn(&str, &str) -> bool,
) -> bool {
    index
        .get(&recording_key(track))
        .is_some_and(|dates| dates.iter().any(|&date| matches_date(date, &track.date)))
}

fn suggestions<'a>(catalog: &'a Catalog, form: &TandaForm, limits: Limits) -> (Vec<&'a Track>, Vec<&'a Track>) {
    let tracks = form
        .tracks
        .iter()
        .filter_map(|&id| catalog.find_track(id))
        .filter(|track| !track.is_cortina)
        .collect::<Vec<_>>();
    let known_orchestra = tracks
        .iter()
        .any(|track| track.primary != UNKNOWN_ORCHESTRA || !track.orchestras.is_empty());
    let profile = Profile {
        tracks,
        fallback_type: form.musical_type.map(|index| form.types[index].1.as_str()),
        fallback_orchestra: form
            .orchestra
            .filter(|_| !known_orchestra)
            .map(|index| form.orchestras[index].0),
    };
    let selected = recordings(profile.tracks.iter().copied());
    let already_in_tanda = |track: &Track| {
        form.tracks.contains(&track.id)
            || contains_recording(&selected, track, |left, right| {
                // A missing date cannot distinguish a suggestion from a selected track.
                left.is_empty() || right.is_empty() || dates_match(left, right)
            })
    };
    let library = recordings(&catalog.music_tracks);
    let local = profile
        .ranked(&catalog.music_tracks)
        .into_iter()
        .filter(|track| !already_in_tanda(track) && available(track))
        .take(limits.local + 1)
        .collect();
    let discovery = profile
        .ranked(&catalog.tracks)
        .into_iter()
        .filter(|track| {
            !track.is_local
                && !already_in_tanda(track)
                && !contains_recording(&library, track, dates_match)
        })
        .take(limits.discovery + 1)
        .collect();
    (local, discovery)
}

pub(super) fn view(app: &App, form: &TandaForm) -> El {
    let kit = &app.dialog_kit();
    let lang = app.language();
    let Ok((catalog, settings)) = &app.catalog else {
        return ui::copy(
            lang.tr(
                "Library unavailable",
                "Bibliothèque indisponible",
                "Biblioteca no disponible",
            ),
            kit,
        );
    };
    let limits = form.editor.as_ref().map(|edit| edit.inspiration_limits).unwrap_or_default();
    // Keep one extra match per list to decide whether to offer another batch.
    let (mut local, mut discovery) = suggestions(catalog, form, limits);
    let more_local = local.get(limits.local).map(|t| PreviewRow::Local(t.id));
    let more_discovery = discovery.get(limits.discovery).map(|t| PreviewRow::Discovery(t.id));
    local.truncate(limits.local);
    discovery.truncate(limits.discovery);
    let more = lang.tr("Show more results", "Afficher plus de résultats", "Mostrar más resultados");
    let more_button = |button: PreviewRow, first: PreviewRow| {
        let expand = move |app: &mut App, tx: &mut rune::Tx| {
            let Some(edit) = app.music.tanda_form.as_mut().and_then(|form| form.editor.as_mut()) else {
                return;
            };
            match button {
                PreviewRow::MoreLocal => edit.inspiration_limits.local += LOCAL_BATCH,
                PreviewRow::MoreDiscovery => edit.inspiration_limits.discovery += DISCOVERY_BATCH,
                _ => return,
            }
            if tx.focus_within(&button.key()) {
                first.focus(edit, tx);
            }
        };
        ui::action(more)
            .on_press_tx(expand)
            .build(kit)
            .key(button.key())
            .on_key(move |app: &mut App, event, tx| {
                if event.mods != rune::Mods::default() || event.key != rune::Key::Enter {
                    return false;
                }
                if !tx.key_repeat() {
                    expand(app, tx);
                }
                true
            })
    };
    if let Some(edit) = &form.editor {
        *edit.preview_rows.borrow_mut() = local.iter().map(|t| PreviewRow::Local(t.id))
            .chain(more_local.map(|_| PreviewRow::MoreLocal))
            .chain(discovery.iter().map(|t| PreviewRow::Discovery(t.id)))
            .chain(more_discovery.map(|_| PreviewRow::MoreDiscovery))
            .collect();
    }
    let local_section = section(
        kit,
        lang.tr(
            "Tracks on your computer that could fit your tanda",
            "Morceaux sur votre ordinateur qui pourraient convenir à votre tanda",
            "Temas en tu equipo que podrían encajar en tu tanda",
        ),
        lang.tr(
            "No matching tracks with an available audio file.",
            "Aucun morceau correspondant avec un fichier audio disponible.",
            "No hay temas compatibles con un archivo de audio disponible.",
        ),
        local.into_iter().map(|track| {
            let background = app.track_scheduled(track).then(|| ui::scheduled_background(kit.c.layer_01));
            let scheduled_kit = background.map(|color| app.surface_kit(color));
            let kit = scheduled_kit.as_ref().unwrap_or(kit);
            let id = track.id;
            let add = lang.tr("Add to tanda", "Ajouter à la tanda", "Añadir a la tanda");
            super::PreviewRow::actions()
                .key(super::PreviewRow::Local(id).key())
                .w_full()
                .min_h(48.0)
                .center_y()
                .gap(6.0)
                .radius(4.0)
                .fill(background.unwrap_or(rune::Color::TRANSPARENT))
                .child(super::PreviewRow::Local(id).selectable(track_text(app, kit, Some(track), false)))
                .child(track_preview_button(
                    app,
                    kit,
                    id,
                    Some(track),
                    None,
                    ControlSize::Regular,
                ).focus_on_press())
                .child(
                    IconButton::new(&ADD_ICON)
                        .label(format!("{add} : {}", track_title(Some(track), lang)))
                        .help(add)
                        .on_press(move |app: &mut App| {
                            if app
                                .catalog
                                .as_ref()
                                .ok()
                                .and_then(|(catalog, _)| catalog.find_track(id))
                                .is_some_and(available)
                            {
                                add_to_draft(app, id);
                            }
                        })
                        .build(kit)
                        .key("add"),
                )
        }),
    ).children(more_local.map(|first| more_button(PreviewRow::MoreLocal, first)));
    let discovery_section = section(
        kit,
        lang.tr(
            "Tracks that could complete your tanda",
            "Morceaux qui pourraient compléter votre tanda",
            "Temas que podrían completar tu tanda",
        ),
        lang.tr(
            "No matching recordings outside your library.",
            "Aucun enregistrement correspondant hors de votre bibliothèque.",
            "No hay grabaciones compatibles fuera de tu biblioteca.",
        ),
        discovery.into_iter().map(|track| {
            let background = app.track_scheduled(track).then(|| ui::scheduled_background(kit.c.layer_01));
            let scheduled_kit = background.map(|color| app.surface_kit(color));
            let kit = scheduled_kit.as_ref().unwrap_or(kit);
            let title = track_title(Some(track), lang);
            let year = track
                .year
                .map_or_else(|| "—".into(), |year| year.to_string());
            let singers = track.singer_credit(lang);
            let details = format!("{} · {} · {singers} · {year}", track.track_type, track.primary);
            row()
                .key(PreviewRow::Discovery(track.id).key())
                .focus_group()
                .focus_group_axis(rune::FocusGroupAxis::Horizontal)
                .focus_group_wrap(false)
                .focus_group_active(format!("like-{}", track.id))
                .role("group")
                .label(title)
                .w_full()
                .min_h(48.0)
                .center_y()
                .gap(6.0)
                .radius(4.0)
                .fill(background.unwrap_or(rune::Color::TRANSPARENT))
                .child(ui::like_button(
                    app,
                    kit,
                    track.id,
                    catalog.liked_tracks.contains(&track.id),
                ))
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .shrink()
                        .child(
                            text(title)
                                .font(kit.ty.body_medium)
                                .color(kit.c.text_base)
                                .max_lines(1)
                                .help(title),
                        )
                        .child(
                            text(&details)
                                .font(kit.ty.body)
                                .color(kit.c.text_muted)
                                .max_lines(1)
                                .help(details),
                        ),
                )
                .children(
                    settings
                        .listening_links(track)
                        .map(|(service, url)| music_ui::listening_button(kit, lang, service, url)),
                )
        }),
    ).children(more_discovery.map(|first| more_button(PreviewRow::MoreDiscovery, first)));
    col()
        .key("tanda-inspiration-scroll")
        .w_full()
        .scroll(ScrollSpec::default())
        .child(
            col()
                .w_full()
                .pr(16.0)
                .gap(20.0)
                .child(local_section)
                .child(discovery_section),
        )
        .scroll_bar_styled(ScrollBarStyle::from_kit(kit).always_visible())
}

fn section(kit: &Kit, title: &str, empty: &str, rows: impl Iterator<Item = El>) -> El {
    let mut rows = rows.peekable();
    let heading = rune::TextStyle {
        size: kit.ty.body_medium.size * 1.3,
        line_height: 0.0,
        ..kit.ty.body_medium
    };
    let section = col().w_full().gap(4.0).child(
        text(title)
            .font(heading)
            .color(kit.c.text_base)
            .wrap()
            .w_full()
            .role("heading"),
    );
    if rows.peek().is_none() {
        section.child(ui::copy(empty, kit))
    } else {
        section.children(rows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{catalog::ListeningService, i18n::Language, tandas};
    use rune::Env;
    use rusqlite::params;

    #[test]
    fn inspiration_ranks_available_tracks_and_adds_them_to_the_draft() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("tandas.sqlite");
        let audio_path = directory.path().join("preview.mp3");
        crate::catalog::seed_user_tracks(&path, &[1, 2, 3, 4, 9]).unwrap();
        std::fs::write(&audio_path, []).unwrap();
        let (_, mut settings) = catalog::open(&path).unwrap();
        settings.set_language(Language::French).unwrap();
        settings
            .set_listening_service(ListeningService::Spotify, true)
            .unwrap();
        let db = &settings.db;
        db.execute_batch(
            "BEGIN;
             INSERT INTO musical_types (id, name) VALUES (999, 'Tango inspiration');
             UPDATE tracks SET musical_type_id = 999, is_cortina = 0,
                 primary_orchestra_id = (SELECT primary_orchestra_id FROM tracks WHERE id = 1),
                  is_local = 1
              WHERE id BETWEEN 1 AND 9;
             UPDATE builtin_tracks SET musical_type_id = 999, is_cortina = 0,
                 primary_orchestra_id = (SELECT primary_orchestra_id FROM tracks WHERE id = 1), is_local = (id = 7)
              WHERE id BETWEEN 1 AND 9;
             UPDATE tracks SET instrumental=1 WHERE id BETWEEN 1 AND 9;
             UPDATE builtin_tracks SET instrumental=1 WHERE id BETWEEN 1 AND 9;
             UPDATE tracks SET title = 'Départ', date = '1940-01-01' WHERE id = 1;
             UPDATE tracks SET title = 'Lointain', date = '1950-01-01' WHERE id = 2;
             UPDATE tracks SET title = 'Indisponible', date = '1940-01-02' WHERE id = 3;
             UPDATE tracks SET title = 'Clarté', date = '1941-01-01' WHERE id = 4;
             UPDATE builtin_tracks SET title = 'Clarté', date = '1941-01-01' WHERE id = 5;
             UPDATE builtin_tracks SET title = 'Clarté', date = '1945-01-01' WHERE id = 6;
             UPDATE builtin_tracks SET title = 'Départ', date = NULL WHERE id = 8;
             UPDATE tracks SET title = 'Clarté', date = NULL WHERE id = 9;
             INSERT INTO tandas (id, title, musical_type_id) VALUES (10, 'Soirée', 999);
             INSERT INTO tanda_tracks (tanda_id, position, track_id) VALUES (10, 1, 1);
             COMMIT;",
        )
        .unwrap();
        db.execute(
            "UPDATE tracks SET file_path = ?1 WHERE id IN (1, 2, 4, 9)",
            params![audio_path.to_str().unwrap()],
        )
        .unwrap();
        let mut runtime = rune::App::new(ui::spec())
            .init(move || App::new(catalog::open(&path)))
            .headless_runtime((640.0, 520.0), Env::default());
        runtime.frame(0.0);
        let click = |runtime: &mut rune::Runtime<App>, key| {
            let (x, y) = runtime.find(key).unwrap_or_else(|| panic!("missing {key}"));
            runtime.pointer_move(x, y);
            runtime.pointer_down(x, y);
            runtime.pointer_up(x, y);
            runtime.frame(0.3);
        };
        click(&mut runtime, "t-tandas");
        click(&mut runtime, "tanda-10/edit");
        for row in ["tanda-draft-0", "tanda-result-4"] {
            runtime.update(|_, tx| tx.focus_in(row, "preview", true));
            runtime.frame(0.3);
            runtime.key(rune::KeyEvent { key: rune::Key::Text(" ".into()), mods: Default::default() });
            runtime.frame(0.3);
            click(&mut runtime, "audio-notice-dialog/header/close");
        }
        let information = runtime.find("tanda-tab-information").unwrap();
        let inspiration = runtime.find("tanda-tab-inspiration").unwrap();
        assert_eq!(information.0, inspiration.0);
        assert!(information.1 < inspiration.1);
        click(&mut runtime, "tanda-tab-inspiration");

        assert!(runtime.find("tanda-inspiration-local-1").is_none());
        assert!(runtime.find("tanda-inspiration-local-3").is_none());
        let near = runtime.find("tanda-inspiration-local-4/preview").unwrap();
        let far = runtime.find("tanda-inspiration-local-2/preview").unwrap();
        assert!(near.1 < far.1);
        assert!(runtime.find("tanda-inspiration-discovery-5").is_none());
        assert!(runtime
            .find("tanda-inspiration-discovery-6/listen-spotify")
            .is_some());
        assert!(runtime.find("tanda-inspiration-discovery-7").is_none());
        assert!(runtime.find("tanda-inspiration-discovery-8").is_none());
        assert!(runtime.find("tanda-inspiration-local-9").is_some());

        for liked in [true, false] {
            click(&mut runtime, "tanda-inspiration-discovery-6/like-6");
            runtime.update(|app, _| {
                assert_eq!(app.catalog.as_ref().unwrap().0.liked_tracks.contains(&6), liked);
            });
        }

        runtime.update(|_, tx| tx.focus_in("tanda-inspiration-local-4", "preview", true));
        runtime.frame(0.3);
        for (key, id) in [(rune::Key::Down, 2), (rune::Key::Up, 4)] {
            runtime.key(rune::KeyEvent { key, mods: Default::default() });
            runtime.frame(0.3);
            runtime.update(|_, tx| assert!(
                tx.focus_within(&format!("tanda-inspiration-local-{id}")) && tx.focus_within("preview"),
                "{:?}", tx.focused_path()
            ));
        }
        runtime.key(rune::KeyEvent { key: rune::Key::Text(" ".into()), mods: Default::default() });
        runtime.frame(0.3);
        // The empty fixture reaches audio decoding without using an output device.
        click(&mut runtime, "audio-notice-dialog/header/close");
        click(&mut runtime, "tanda-inspiration-local-4/add");
        assert!(runtime.find("tanda-inspiration-local-4").is_none());
        assert!(runtime.find("tanda-inspiration-local-9").is_none());
        assert!(runtime.find("tanda-inspiration-discovery-6").is_some());
        assert_eq!(tandas::read(db, Some(10)).unwrap()[0].tracks, [1, 4]);
        click(&mut runtime, "tanda-cancel");
        assert_eq!(tandas::read(db, Some(10)).unwrap()[0].tracks, [1, 4]);
    }

    #[test]
    fn inspiration_expands_each_list_independently() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("tandas.sqlite");
        let audio_path = directory.path().join("preview.mp3");
        std::fs::write(&audio_path, []).unwrap();
        catalog::seed_user_tracks(&path, &(1..=14).collect::<Vec<_>>()).unwrap();
        let (_, settings) = catalog::open(&path).unwrap();
        settings.db.execute_batch(
            "BEGIN;
             INSERT INTO musical_types (id, name) VALUES (999, 'Tango inspiration');
             UPDATE tracks SET musical_type_id = 999, is_cortina = 0, is_local = 1,
                 title = 'Local ' || id, date = '1940' WHERE id BETWEEN 1 AND 14;
             INSERT INTO builtin_tracks (id, title, date, primary_orchestra_id, musical_type_id, genre)
                 SELECT id + 21, 'Discovery ' || id, '1940', primary_orchestra_id, 999, 'Tango'
                 FROM all_tracks WHERE id BETWEEN 1 AND 16;
             INSERT INTO track_orchestras SELECT id, primary_orchestra_id FROM builtin_tracks
                 WHERE id BETWEEN 22 AND 37;
             INSERT INTO tandas (id, title, musical_type_id) VALUES (10, 'Soirée', 999);
             INSERT INTO tanda_tracks (tanda_id, position, track_id) VALUES (10, 1, 1);
             COMMIT;",
        ).unwrap();
        settings.db.execute("UPDATE tracks SET file_path = ?1 WHERE id BETWEEN 1 AND 14",
            params![audio_path.to_str().unwrap()]).unwrap();
        let mut runtime = rune::App::new(ui::spec())
            .init(move || App::new(catalog::open(&path)))
            .headless_runtime((1200.0, 3200.0), Env::default());
        runtime.frame(0.0);
        let click = |runtime: &mut rune::Runtime<App>, key| {
            let (x, y) = runtime.find(key).unwrap_or_else(|| panic!("missing {key}"));
            runtime.pointer_move(x, y);
            runtime.pointer_down(x, y);
            runtime.pointer_up(x, y);
            runtime.frame(0.3);
        };
        click(&mut runtime, "t-tandas");
        click(&mut runtime, "tanda-10/edit");
        click(&mut runtime, "tanda-tab-inspiration");
        let counts = |runtime: &rune::Runtime<App>| {
            let local = (2..=14).filter(|id| runtime.find(&format!("tanda-inspiration-local-{id}")).is_some()).count();
            let discovery = (22..=37).filter(|id| runtime.find(&format!("tanda-inspiration-discovery-{id}")).is_some()).count();
            (local, discovery)
        };
        assert_eq!(counts(&runtime), (6, 8));
        runtime.set_full_keyboard_access(false);
        runtime.update(|app, tx| assert!(tandas::focus_first_preview(app, tx)));
        runtime.frame(0.3);
        let press = |runtime: &mut rune::Runtime<App>, key| {
            runtime.key(rune::KeyEvent { key, mods: Default::default() });
            runtime.frame(0.3);
        };
        let focused = |runtime: &mut rune::Runtime<App>, part: &str| {
            runtime.update(|_, tx| assert!(
                tx.focused_path().is_some_and(|path| path.contains(part)),
                "expected {part}, got {:?}", tx.focused_path()
            ));
        };
        use rune::Key::{Down, Enter, Up};
        for _ in 0..6 {
            press(&mut runtime, Down);
        }
        focused(&mut runtime, "tanda-inspiration-more-local");
        press(&mut runtime, Down);
        focused(&mut runtime, "tanda-inspiration-discovery-");
        press(&mut runtime, Up);
        focused(&mut runtime, "tanda-inspiration-more-local");
        press(&mut runtime, Enter);
        assert_eq!(counts(&runtime), (12, 8));
        focused(&mut runtime, "tanda-inspiration-local-");
        for _ in 0..6 {
            press(&mut runtime, Down);
        }
        focused(&mut runtime, "tanda-inspiration-more-local");
        for _ in 0..8 {
            press(&mut runtime, Down);
            focused(&mut runtime, "tanda-inspiration-discovery-");
        }
        press(&mut runtime, Down);
        focused(&mut runtime, "tanda-inspiration-more-discovery");
        press(&mut runtime, rune::Key::Text(" ".into()));
        focused(&mut runtime, "tanda-inspiration-discovery-");
        assert_eq!(counts(&runtime), (12, 16));
        assert!(runtime.find("tanda-inspiration-more-discovery").is_none());
        runtime.update(|_, tx| tx.scroll_to_instant("tanda-inspiration-scroll", 0.0, 400.0));
        runtime.frame(0.3);
        click(&mut runtime, "tanda-inspiration-more-local");
        assert_eq!(counts(&runtime), (13, 16));
        assert!(runtime.find("tanda-inspiration-more-local").is_none());
        runtime.update(|app, tx| assert!(tandas::focus_first_preview(app, tx)));
        runtime.frame(0.3);
        for _ in 0..13 {
            press(&mut runtime, Down);
        }
        focused(&mut runtime, "tanda-inspiration-discovery-");
        press(&mut runtime, Up);
        focused(&mut runtime, "tanda-inspiration-local-");
    }

    #[test]
    fn modern_inspiration_ranks_both_lists_by_voice_tempo_and_period() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("tandas.sqlite");
        let audio_path = directory.path().join("preview.mp3");
        crate::catalog::seed_user_tracks(&path, &[1, 2, 3, 4]).unwrap();
        std::fs::write(&audio_path, []).unwrap();
        let (_, settings) = catalog::open(&path).unwrap();
        settings
            .db
            .execute_batch(
                "INSERT INTO musical_types (id, name) VALUES (999, 'Tango inspiration moderne');
             INSERT OR IGNORE INTO track_orchestras (track_id, orchestra_id)
                 SELECT id, (SELECT primary_orchestra_id FROM builtin_tracks WHERE id = 176)
                 FROM all_tracks WHERE id BETWEEN 2 AND 7;
             UPDATE builtin_tracks SET musical_type_id = 999, is_cortina = 0,
                 primary_orchestra_id = (SELECT primary_orchestra_id FROM builtin_tracks WHERE id = 176)
             WHERE id BETWEEN 5 AND 7;
             UPDATE tracks SET musical_type_id = 999, is_cortina = 0,
                 is_local = (id <= 4),
                 primary_orchestra_id = (
                     SELECT primary_orchestra_id FROM builtin_tracks WHERE id = 176
                 )
             WHERE id BETWEEN 2 AND 7;
             UPDATE tracks SET musical_type_id = 999, is_cortina = 0,
                 is_local = 1, date = '2008', bpm = 120 WHERE id = 1;
              DELETE FROM track_orchestras
              WHERE track_id BETWEEN 2 AND 7
                  AND orchestra_id != (SELECT primary_orchestra_id FROM builtin_tracks WHERE id = 176);
             INSERT OR IGNORE INTO track_singers (track_id, singer_id)
                 SELECT 3, singer_id FROM track_singers WHERE track_id = 1;
             UPDATE tracks SET instrumental=1 WHERE id IN (1, 2, 4);
             UPDATE builtin_tracks SET instrumental=1 WHERE id IN (5, 6, 7);
             UPDATE tracks SET date = '2018', bpm = 130 WHERE id = 2;
             UPDATE tracks SET date = '2008', bpm = 121 WHERE id = 3;
             UPDATE tracks SET date = '2020', bpm = 120 WHERE id = 4;
             UPDATE builtin_tracks SET date = '1998', bpm = 130 WHERE id = 5;
             UPDATE builtin_tracks SET date = '2008', bpm = 125 WHERE id = 6;
             UPDATE builtin_tracks SET date = '1959', bpm = 120 WHERE id = 7;",
            )
            .unwrap();
        settings
            .db
            .execute(
                "UPDATE tracks SET file_path = ?1 WHERE id BETWEEN 1 AND 4",
                params![audio_path.to_str().unwrap()],
            )
            .unwrap();
        let (catalog, settings) = catalog::open(&path).unwrap();
        let form = TandaForm::new(&settings.db, vec![1], None).unwrap();
        let (local, discovery) = suggestions(&catalog, &form, Limits::default());
        assert_eq!(
            local.iter().map(|track| track.id).collect::<Vec<_>>(),
            [2, 3, 4]
        );
        assert_eq!(
            discovery.iter().map(|track| track.id).collect::<Vec<_>>(),
            [6, 5]
        );
    }
}
