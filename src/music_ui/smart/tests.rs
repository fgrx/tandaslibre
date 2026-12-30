use super::*;
use rune::Runtime;

fn library(size: (f32, f32)) -> (tempfile::TempDir, Runtime<App>) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("smart.sqlite");
    catalog::seed_user_tracks(&path, &[1, 2, 3]).unwrap();
    let (_, mut settings) = catalog::open(&path).unwrap();
    settings.set_language(Language::French).unwrap();
    settings.db.execute_batch("UPDATE tracks SET is_local=1,is_cortina=(id=3),rating=CASE WHEN id=2 THEN NULL ELSE 5 END, added_at=CURRENT_TIMESTAMP;
        BEGIN;
        INSERT INTO tandas(id,title,primary_orchestra_id,musical_type_id,rating)
        SELECT 50,'T',primary_orchestra_id,musical_type_id,5 FROM tracks WHERE id=1;
        INSERT INTO tanda_tracks(tanda_id,position,track_id) VALUES(50,1,1),(50,2,2);
        COMMIT;
        INSERT INTO broadcast_plays(track_id,group_position,group_size) VALUES(1,1,2),(2,2,2);").unwrap();
    drop(settings);
    let mut rt = rune::App::new(ui::spec())
        .init(move || App::new(catalog::open(&path)))
        .headless_runtime(size, rune::Env::default());
    rt.frame(0.);
    (dir, rt)
}
fn click(rt: &mut Runtime<App>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.3);
    assert!(rt.state.error.is_none(), "{:?}", rt.state.error);
}
#[test]
fn permanent_playlists_precede_editable_entries() {
    let (_dir, mut rt) = library((1080., 800.));
    click(&mut rt, "smart-0");
    let mut previous = rt.find("smart-0").unwrap().1;
    for key in ["smart-Orphans", "smart-WithoutTanda", "smart-Duplicates",
                "smart-Karaoke", "smart-Restored", "smart-1"] {
        let (_, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
        assert!(y > previous, "{key}");
        previous = y;
    }
    click(&mut rt, "smart-WithoutTanda");
    assert!(rt.state.music.results.is_empty());
    assert!(rt.find("smart-edit").is_none());
    assert!(rt.find("music-all-tracks-check").is_none());
    click(&mut rt, "smart-1");
    assert!(rt.find("smart-edit").is_some());
    assert_eq!(rt.state.music.results.len(), 1);
}
#[test]
fn condition_picker_layout() {
    for (w, h, tab) in [
        (640., 480., Tab::Music),
        (1080., 800., Tab::Music),
        (900., 720., Tab::Cortinas),
        (900., 720., Tab::Tandas),
    ] {
        let (_dir, mut rt) = library((w, h));
        rt.update(move |a, _| a.select_tab(tab));
        rt.frame(0.3);
        for key in ["smart-add-0", "smart-new", "smart-field-[0]"] {
            click(&mut rt, key)
        }
        assert!(rt.find("smart-field-selected").is_some());
        let credit = if tab == Tab::Cortinas {
            Artist
        } else {
            Orchestra
        };
        for f in [credit, Duration, Playlist, Plays] {
            let key = format!("smart-field-{f:?}");
            let rect = rt
                .elements()
                .into_iter()
                .find(|e| e.path.ends_with(&key))
                .unwrap()
                .visible;
            assert!(rect[2] > 210. && rect[3] > 22., "{key} {rect:?}");
        }
        click(&mut rt, "smart-field-Plays");
        assert!(rt.find("smart-save").is_some());
    }
}
#[test]
fn smart_form_layout() {
    for (w, h) in [(640., 480.), (1080., 800.)] {
        let (_dir, mut rt) = library((w, h));
        click(&mut rt, "smart-0");
        click(&mut rt, "smart-actions-1");
        click(&mut rt, "smart-rules");
        rt.frame(0.3);
        let rect = |key: &str| {
            rt.elements()
                .into_iter()
                .find(|e| e.path.ends_with(key))
                .unwrap()
                .visible
        };
        let name = rect("smart-name");
        let field = rect("smart-field-[0]");
        let save = rect("smart-save");
        assert!((name[0] - field[0]).abs() < 2.);
        assert!(field[1] > name[1] && field[3] > 20.);
        assert!(save[1] > field[1] && save[3] > 20. && save[1] + save[3] <= h);
    }
}
#[test]
fn action_dialog_layout() {
    for (w, h) in [(640., 480.), (1080., 800.)] {
        let (_dir, mut rt) = library((w, h));
        click(&mut rt, "smart-0");
        click(&mut rt, "smart-actions-1");
        let rect = |key: &str| {
            rt.elements()
                .into_iter()
                .find(|e| e.path.ends_with(key))
                .unwrap()
                .visible
        };
        let rules = rect("smart-rules");
        let name = rect("smart-rename");
        let restore = rect("smart-restore");
        let copy = rect("smart-snapshot");
        let delete = rect("smart-delete");
        assert!(rules[2] > 500. && name[2] > 220. && name[0] + name[2] < restore[0]);
        assert!(rules[1] < name[1] && name[1] < copy[1] && copy[1] < delete[1]);
        assert!(delete[3] > 20. && delete[1] + delete[3] <= h);
        click(&mut rt, "smart-close");
        assert!(rt.state.music.smart.edit.is_none());
    }
}
#[test]
fn create_filter_snapshot_and_reopen() {
    let (dir, mut rt) = library((1080., 800.));
    click(&mut rt, "smart-add-0");
    click(&mut rt, "smart-new");
    click(&mut rt, "smart-field-[0]");
    click(&mut rt, "smart-field-Voice");
    click(&mut rt, "smart-value-[0]");
    let key = if rt.find("smart-choice-i").is_some() {
        "smart-choice-i"
    } else {
        "smart-choice-v"
    };
    click(&mut rt, key);
    click(&mut rt, "smart-back");
    let n = rt.state.music.smart.edit.as_ref().unwrap().preview.len();
    assert!(n > 0);
    click(&mut rt, "smart-save");
    assert_eq!(rt.state.music.results.len(), n);
    assert_eq!(rt.state.music.smart.saved(Tab::Music), Some(7));
    assert!(rt.state.music.smart.lists[0]
        .last()
        .unwrap()
        .name
        .is_empty());
    click(&mut rt, "smart-actions-7");
    click(&mut rt, "smart-snapshot");
    assert_eq!(rt.state.music.active_playlist().unwrap().tracks.len(), n);
    assert!(!rt.state.music.smart.selected(Tab::Music));
    click(&mut rt, "smart-actions-1");
    click(&mut rt, "smart-delete");
    click(&mut rt, "smart-confirm-delete");
    let app = App::new(catalog::open(&dir.path().join("smart.sqlite")));
    assert!(app.music.smart.lists[0].iter().any(|e| e.id == 7));
    assert!(!app.music.smart.lists[0].iter().any(|e| e.id == 1));
    assert_eq!(app.music.smart.lists[1].len(), 5);
}
#[test]
fn folders_custom_names_and_live_membership() {
    let (_dir, mut rt) = library((640., 480.));
    click(&mut rt, "smart-add-0");
    click(&mut rt, "smart-folder-new");
    click(&mut rt, "smart-name");
    rt.key(rune::KeyEvent {
        key: rune::Key::Text("Bal".into()),
        mods: Default::default(),
    });
    rt.frame(0.3);
    click(&mut rt, "smart-save");
    assert_eq!(rt.state.music.smart.lists[0].last().unwrap().name, "Bal");
    click(&mut rt, "smart-1");
    assert_eq!(rt.state.music.results.len(), 1);
    rt.update(|a, _| {
        let (db, s) = a.catalog.as_mut().unwrap();
        s.db.execute("UPDATE tracks SET rating=4 WHERE id=2", [])
            .unwrap();
        db.music_tracks = catalog::read_tracks(&s.db, true).unwrap();
        a.tracks_updated();
    });
    rt.frame(0.3);
    assert_eq!(rt.state.music.results.len(), 2);
    click(&mut rt, "smart-edit");
    assert_eq!(
        rt.state.music.smart.edit.as_ref().unwrap().name.text,
        "Mes favoris"
    );
    for key in ["smart-sort", "smart-parent", "smart-save"] {
        let item = rt
            .elements()
            .into_iter()
            .find(|e| e.path.ends_with(key))
            .unwrap();
        assert!(
            item.visible[2] > 50. && item.visible[3] > 15.,
            "{key} {:?}",
            item.visible
        );
    }
    click(&mut rt, "smart-sort");
    click(&mut rt, "smart-field-Date");
    click(&mut rt, "smart-save");
    assert_eq!(
        rt.state.music.smart.lists[0][0]
            .query
            .as_ref()
            .unwrap()
            .sort,
        Date
    );
}
#[test]
fn scopes_and_tanda_copy() {
    let (_dir, mut rt) = library((900., 720.));
    for (tab, id) in [(Tab::Music, 1), (Tab::Cortinas, 3), (Tab::Tandas, 50)] {
        rt.update(move |a, _| a.select_tab(tab));
        rt.frame(0.3);
        let heading = if tab == Tab::Tandas { "Dossiers intelligents" } else { "Playlists intelligentes" };
        assert!(rt.elements().iter().any(|e| e.text.as_deref() == Some(heading)));
        click(&mut rt, "smart-0");
        click(&mut rt, "smart-1");
        assert_eq!(rt.state.music.smart.ranks, HashMap::from([(id, 0)]));
        if tab != Tab::Tandas {
            assert_eq!(rt.state.music.results.len(), 1)
        }
    }
    let state = &rt.state.music.smart;
    assert_eq!(state.data.tandas[&50].first(Plays), "1");
    assert!(rt.elements().iter().any(|e| e.path.ends_with("tandas-list-count")
        && e.text.as_deref() == Some("(1)") && e.visible[2] > 0.));
    click(&mut rt, "smart-actions-1");
    click(&mut rt, "smart-snapshot");
    let s = &rt.state.catalog.as_ref().unwrap().1;
    assert_eq!(
        s.db.query_row("SELECT tanda_id FROM tanda_folder_tandas", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        50
    );
}
#[test]
fn nested_conditions_exclusions_and_calendar_boundaries() {
    let today = date("2024-03-31").unwrap();
    assert_eq!(period("1m", today), date("2024-02-29"));
    assert_eq!(period("year", today), date("2024-01-01"));
    assert_eq!(period("1", today), Some(today));
    let mut track = Item::default();
    track.put(Orchestra, "A");
    track.put(Singer, "B");
    track.put(Year, 1940);
    let mut other = Item::default();
    other.put(Orchestra, "C");
    let tracks = HashMap::from([(1, track), (2, other)]);
    let tanda = Item {
        members: Some(vec![1, 2]),
        ..Default::default()
    };
    let mut any = Rule::group(vec![
        Rule::new(Singer, Op::Is, &["B", "D"]),
        Rule::new(Year, Op::Between, &["1941", "1945"]),
    ]);
    any.field = Any;
    let q = Rule::group(vec![Rule::new(Orchestra, Op::Not, &["C"]), any]);
    assert!(q.matches(&tanda, &tracks, today));
    assert!(q.matches(&tracks[&1], &tracks, today));
    assert!(!q.matches(&tracks[&2], &tracks, today));
    assert!(!Rule::new(Year, Op::Between, &["1950", "1940"]).valid());
}
#[test]
fn groups_custom_title_and_duplicate() {
    let (_dir, mut rt) = library((1000., 820.));
    click(&mut rt, "smart-0");
    click(&mut rt, "smart-actions-1");
    click(&mut rt, "smart-duplicate");
    click(&mut rt, "smart-add-true-[]");
    click(&mut rt, "smart-field-Year");
    click(&mut rt, "smart-op-[1, 0]");
    click(&mut rt, "smart-op-Between");
    for (key, value) in [("smart-input", "1930"), ("smart-end", "1970")] {
        if key == "smart-input" {
            click(&mut rt, "smart-value-[1, 0]")
        }
        click(&mut rt, key);
        rt.key(rune::KeyEvent {
            key: rune::Key::Text(value.into()),
            mods: Default::default(),
        });
        rt.frame(0.3);
    }
    click(&mut rt, "smart-apply");
    click(&mut rt, "smart-match-[]");
    click(&mut rt, "smart-save");
    let e = rt.state.music.smart.lists[0].last().unwrap();
    assert_eq!(e.name, "Mes favoris – Copie");
    assert_eq!(e.query.as_ref().unwrap().root.field, Any);
    assert_eq!(rt.state.music.results.len(), 2);
    click(&mut rt, "smart-edit");
    click(&mut rt, "smart-auto");
    click(&mut rt, "smart-save");
    assert_eq!(
        rt.state
            .music
            .smart
            .heading(Tab::Music, Language::French)
            .as_deref(),
        Some("4★+ ou 1930–1970")
    );
}

#[test]
fn metadata_membership_and_stable_order() {
    let (_dir, mut rt) = library((900., 700.));
    rt.update(|app, _| {
        let (_, settings) = app.catalog.as_ref().unwrap();
        settings
            .db
            .execute_batch(
                "UPDATE tracks SET file_path='one.wav',date='1940',genre='Bal' WHERE id=1;
             UPDATE tracks SET date='1942-02-01' WHERE id=2;
             INSERT INTO version_notes(path,quality) VALUES('one.wav',4);
             INSERT INTO playlists(id,name) VALUES(88,'Samedi');
             INSERT INTO playlist_tracks(playlist_id,track_id,position) VALUES(88,1,1);",
            )
            .unwrap();
        let tracks = catalog::read_tracks(&settings.db, true).unwrap();
        app.catalog.as_mut().unwrap().0.music_tracks = tracks;
        super::super::load_playlists(app);
    });
    let data = Data::read(&rt.state).unwrap();
    let mut q = Query {
        root: Rule::group(vec![Rule::new(Added, Op::Since, &["1"])]),
        sort: Date,
        desc: false,
        template: None,
    };
    assert_eq!(data.evaluate(Tab::Music, &q, 1), [1, 2]);
    q.root.children.extend([
        Rule::new(Genre, Op::Is, &["Bal"]),
        Rule::new(Quality, Op::Min, &["4"]),
        Rule::new(Playlist, Op::Is, &["88"]),
        Rule::new(InTanda, Op::Present, &[]),
    ]);
    assert_eq!(data.evaluate(Tab::Music, &q, 1), [1]);
    assert!(q.root.describe(Language::French, &data).contains("Samedi"));
}
