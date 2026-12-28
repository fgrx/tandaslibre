use super::*;
use crate::{
    library::{TrackClassification, TrackWriter},
    ui::{self, App},
};
use std::fs;

#[test]
fn local_recording_without_catalog_entry_requires_full_date_and_close_duration() {
    let (dir, s) = setup();
    let db = &s.db;
    let a = dir.path().join("original.wav");
    let b = dir.path().join("new.flac");
    let id = add(db, &a, "1945-06-12");
    let other = add(db, &b, "1945-06-12");
    fs::write(&b, include_bytes!("../test_audio/tone.flac")).unwrap();
    let tx = db.unchecked_transaction().unwrap();
    tx.execute("UPDATE tracks SET title='Pelele',instrumental=1, date='1945'", []).unwrap();
    let files = HashMap::from([(other, b)]);
    let uncertain = group(&tx, &files, false).unwrap();
    assert_eq!(uncertain.review, 1);
    assert!(uncertain.redirects.is_empty());
    tx.execute("UPDATE tracks SET date='1945-06-12'", [])
        .unwrap();
    let report = group(&tx, &files, false).unwrap();
    assert_eq!(report.redirects.get(&other), Some(&id));
    assert_eq!(backups(&tx, id).unwrap().len(), 1);
}

fn setup() -> (tempfile::TempDir, catalog::Settings) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test.sqlite");
    fs::write(&path, catalog::SHIPPED_DATABASE).unwrap();
    (dir, catalog::open(&path).unwrap().1)
}

#[test]
fn rescan_keeps_the_same_track_and_suppresses_identical_files() {
    let (dir, s) = setup();
    let music = dir.path().join("Music");
    fs::create_dir(&music).unwrap();
    let wave = music.join("Julio De Caro - Quejas de bandoneón.wav");
    fs::write(&wave, include_bytes!("../test_audio/tone.wav")).unwrap();
    fs::write(
        wave.with_extension("flac"),
        include_bytes!("../test_audio/tone.flac"),
    )
    .unwrap();
    fs::copy(&wave, music.join("Z.wav")).unwrap();
    let scan =
        || crate::library::scan(s.database_path(), &music, crate::i18n::Language::French).unwrap();
    let first = scan();
    assert_eq!((first.versions, first.duplicates), (1, 1));
    let before = catalog::read_tracks(&s.db, true).unwrap();
    assert_eq!(before.len(), 1);
    let second = scan();
    assert_eq!((second.added, second.versions, second.existing), (0, 0, 2));
    let (catalog, _) = catalog::open(s.database_path()).unwrap();
    assert_eq!(catalog.music_tracks.len(), 1);
    assert_eq!(catalog.music_tracks[0].id, before[0].id);
    assert_eq!(catalog.music_tracks[0].alternate_files.len(), 1);
}

fn add(db: &Connection, path: &Path, date: &str) -> i64 {
    fs::write(path, include_bytes!("../test_audio/tone.wav")).unwrap();
    let tx = db.unchecked_transaction().unwrap();
    let id = TrackWriter::default()
        .insert(
            &tx,
            path.to_str().unwrap(),
            "Quejas de Bandoneón",
            TrackClassification {
                orchestra: Some(9),
                singers: vec![],
                track_type: Some(1),
                date: Some(date.to_owned()),
                is_cortina: false,
                instrumental_override: Some(true),
            },
            None,
        )
        .unwrap();
    tx.commit().unwrap();
    id
}

#[test]
fn import_and_switch_preserve_identity_playback_and_review() {
    let (dir, s) = setup();
    let db = &s.db;
    let a = dir.path().join("a.wav");
    let b = dir.path().join("b.wav");
    let id = add(db, &a, "1927-03-09");
    let other = add(db, &b, "1927-03-09");
    let different = add(db, &dir.path().join("c.wav"), "1928-03-09");
    db.execute("UPDATE tracks SET rating=4,playback_gain_db=3,playback_start_ms=100,comments='a' WHERE id=?",[id]).unwrap();
    db.execute(
        "UPDATE tracks SET rating=5,comments='b' WHERE id=?",
        [other],
    )
    .unwrap();
    db.execute_batch(&format!("INSERT INTO playlists(id,name) VALUES(99,'P'),(100,'Q');
        INSERT INTO playlist_tracks(playlist_id,position,track_id) VALUES(99,1,{id}),(99,2,{other}),(100,1,{other});
        BEGIN;
        INSERT INTO tandas(id,title,musical_type_id) VALUES(99,'T',1);
        INSERT INTO tanda_tracks(tanda_id,position,track_id) VALUES(99,1,{other}); COMMIT;")).unwrap();
    let tx = db.unchecked_transaction().unwrap();
    let r = group(
        &tx,
        &HashMap::from([(other, b.clone()), (different, dir.path().join("c.wav"))]),
        false,
    )
    .unwrap();
    assert_eq!(r.redirects, HashMap::from([(other, id)]));
    assert_eq!(r.review, 0);
    assert!(tx.query_row("SELECT rating=5 AND file_path=?2 AND comments='a'||char(10)||'b' AND (SELECT count(*) FROM playlist_tracks WHERE track_id=?1)=2 AND (SELECT track_id FROM tanda_tracks WHERE tanda_id=99)=?1 FROM tracks WHERE id=?1",params![id,a.to_str()],|r|r.get::<_,bool>(0)).unwrap());
    favorite(&tx, id, b.to_str().unwrap()).unwrap();
    let backups = backups(&tx, id).unwrap();
    assert_eq!(backups[0].0, a);
    assert_eq!(backups[0].1.audio.gain_db, 3);
    assert_eq!(backups[0].1.start_ms, 100);
    favorite(&tx, id, a.to_str().unwrap()).unwrap();
    assert_eq!(
        catalog::Settings::read_track_playback(&tx, id)
            .unwrap()
            .audio
            .gain_db,
        3
    );
    assert!(cleanup::plan(&tx, &cleanup::Scope::Bulk)
        .unwrap()
        .is_empty());
    tx.execute("UPDATE version_state SET compared=1 WHERE track_id=?", [id])
        .unwrap();
    assert_eq!(
        cleanup::plan(&tx, &cleanup::Scope::Bulk).unwrap().len(),
        1
    );
    fs::remove_file(&a).unwrap();
    assert!(cleanup::plan(&tx, &cleanup::Scope::Bulk)
        .unwrap()
        .is_empty());
    assert!(!catalog::read_tracks(&tx, true)
        .unwrap()
        .iter()
        .find(|t| t.id == id)
        .unwrap()
        .missing_file());
    split(&tx, id, b.to_str().unwrap()).unwrap();
    assert_eq!(group(&tx, &HashMap::new(), true).unwrap().review, 0);
    tx.commit().unwrap();
}

#[test]
fn switch_groups_existing_tracks_and_persists_without_undoing_groups() {
    let (dir, s) = setup();
    add(&s.db, &dir.path().join("a.wav"), "1945-06-12");
    add(&s.db, &dir.path().join("b.wav"), "1945-06-12");
    s.db.execute("UPDATE tracks SET title='Pelele',instrumental=1",[]).unwrap();
    s.db.execute("DELETE FROM settings WHERE key='group_versions'", [])
        .unwrap();
    let path = s.database_path().to_owned();
    let mut rt = rune::App::new(ui::spec())
        .init(move || App::new(catalog::open(&path)))
        .headless_runtime((1100., 760.), rune::Env::default());
    rt.frame(0.);
    assert!(enabled(&s.db, "group_versions").unwrap());
    assert_eq!(catalog::read_tracks(&s.db, true).unwrap().len(), 2);
    rt.update(|a, _| panel::toggle_grouping(a));
    assert!(!enabled(&s.db, "group_versions").unwrap());
    rt.update(|a, _| panel::toggle_grouping(a));
    rt.frame(0.3);
    assert!(enabled(&s.db, "group_versions").unwrap());
    assert_eq!(rt.state.catalog.as_ref().unwrap().0.music_tracks.len(), 1);
    rt.update(|a, _| panel::toggle_grouping(a));
    assert!(!enabled(&s.db, "group_versions").unwrap());
    assert_eq!(catalog::read_tracks(&s.db, true).unwrap().len(), 1);
    assert_eq!(
        s.db.query_row("SELECT count(*) FROM audio_versions", [], |r| r
            .get::<_, usize>(0))
            .unwrap(),
        1
    );
}

#[test]
fn group_selection_chooses_favorite_and_keeps_three_files() {
    let (dir, s) = setup();
    for name in ["a.wav", "b.wav", "c.wav"] {
        add(&s.db, &dir.path().join(name), "1927-03-09");
    }
    let path = s.database_path().to_owned();
    let mut rt = rune::App::new(ui::spec())
        .init(move || App::new(catalog::open(&path)))
        .headless_runtime((1100., 760.), rune::Env::default());
    rt.frame(0.);
    for key in [
        "music-select-track-0",
        "music-select-track-1",
        "music-select-track-2",
        "music-selection-actions-trigger",
        "music-selection-group",
        "group-favorite-1",
        "confirm-group-versions",
    ] {
        if key == "group-favorite-1" || key == "confirm-group-versions" {
            let ids = rt.state.music.selected_ids();
            let favorite = ids[usize::from(key == "confirm-group-versions")];
            assert!(rt
                .find(&format!("group-file-{favorite}/favorite-heading"))
                .is_some());
            let height = |name: &str| {
                rt.elements()
                    .into_iter()
                    .find(|e| e.path.ends_with(name) && !e.exiting)
                    .unwrap()
                    .visible[3]
            };
            assert!(height("cancel-group-versions") > 0.);
            assert_eq!(
                height("cancel-group-versions"),
                height("confirm-group-versions")
            );
        }
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.3);
    }
    assert!(rt.find("audio-files").is_some());
    let tracks = catalog::read_tracks(&s.db, true).unwrap();
    assert_eq!(tracks.len(), 1);
    assert_eq!(tracks[0].alternate_files.len(), 2);
    assert_eq!(
        tracks[0].file_path.as_ref(),
        Some(&dir.path().join("b.wav"))
    );
}

#[test]
fn shared_path_is_one_file_after_merge_repair_and_reopen() {
    let (dir, s) = setup();
    let file = dir.path().join("recording.wav");
    let id = add(&s.db, &file, "1927-03-09");
    let other = add(&s.db, &dir.path().join("second.wav"), "1927-03-09");
    s.db.execute(
        "UPDATE tracks SET file_path=?1,rating=5 WHERE id=?2",
        params![file.to_str(), other],
    )
    .unwrap();
    s.db.execute_batch(&format!(
        "BEGIN; INSERT INTO playlists(id,name) VALUES(99,'P');
        INSERT INTO playlist_tracks(playlist_id,position,track_id) VALUES(99,1,{other});
        INSERT INTO tandas(id,title,musical_type_id) VALUES(99,'T',1);
        INSERT INTO tanda_tracks(tanda_id,position,track_id) VALUES(99,1,{other}); COMMIT;"
    ))
    .unwrap();
    let (c, _) = catalog::open(s.database_path()).unwrap();
    assert_eq!(c.music_tracks.len(), 1);
    assert_eq!(c.music_tracks[0].rating, Some(5));
    assert!(c.music_tracks[0].alternate_files.is_empty());
    assert!(s.db.query_row("SELECT (SELECT track_id FROM playlist_tracks WHERE playlist_id=99)=?1 AND (SELECT track_id FROM tanda_tracks WHERE tanda_id=99)=?1",[id],|r|r.get::<_,bool>(0)).unwrap());
    snapshot(&s.db, id, id).unwrap();
    let (c, _) = catalog::open(s.database_path()).unwrap();
    assert!(c.music_tracks[0].alternate_files.is_empty());
    let other = add(&s.db, &dir.path().join("third.wav"), "1927-03-09");
    let tx = s.db.unchecked_transaction().unwrap();
    merge(&tx, id, other).unwrap();
    tx.execute(
        "UPDATE audio_versions SET file_path=?1 WHERE track_id=?2",
        params![file.to_str(), id],
    )
    .unwrap();
    assert!(backups(&tx, id).unwrap().is_empty());
    assert!(file.is_file());
}

#[test]
fn versions_tab_requires_an_alternate_or_a_pending_match() {
    let (dir, s) = setup();
    let id = add(&s.db, &dir.path().join("a.wav"), "1927-03-09");
    let other = add(&s.db, &dir.path().join("b.wav"), "1927-03-09");
    let path = s.database_path().to_owned();
    let mut rt = rune::App::new(ui::spec())
        .init(move || App::new(catalog::open(&path)))
        .headless_runtime((1100., 760.), rune::Env::default());
    rt.frame(0.);
    for (track, visible) in [(id, false), (other, true), (id, true), (other, false)] {
        rt.update(move |a, _| crate::track_edit::open_versions(a, track));
        rt.frame(0.3);
        assert_eq!(rt.find("track-tab-versions").is_some(), visible);
        assert_eq!(rt.find("candidate-preview-1").is_some(), visible);
        if visible {
            let height = |key: &str| {
                rt.elements()
                    .into_iter()
                    .find(|e| e.path.ends_with(key) && !e.exiting)
                    .unwrap()
                    .rect[3]
            };
            assert_eq!(height("merge-version-1"), height("ignore-version-1"));
        }
        assert!(rt.find("track-tab-information").is_some());
        if track == id {
            s.db.execute(
                "INSERT OR REPLACE INTO version_matches(a,b,dismissed) VALUES(?1,?2,?3)",
                params![id, other, visible],
            )
            .unwrap();
        }
    }
}

#[test]
fn track_settings_open_versions_and_refresh_after_favorite_change() {
    let (dir, s) = setup();
    let id = add(&s.db, &dir.path().join("a.wav"), "1927-03-09");
    let second = dir.path().join("b.wav");
    let b = add(&s.db, &second, "1927-03-09");
    let tx = s.db.unchecked_transaction().unwrap();
    merge(&tx, id, b).unwrap();
    tx.commit().unwrap();
    let path = s.database_path().to_owned();
    let mut rt = rune::App::new(ui::spec())
        .init(move || App::new(catalog::open(&path)))
        .headless_runtime((900., 700.), rune::Env::default());
    rt.frame(0.);
    rt.update(move |a, _| crate::track_edit::open(a, id));
    rt.frame(0.3);
    for key in ["track-tab-versions", "favorite-version-1"] {
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("{key}"));
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.3);
    }
    assert!(rt.find("audio-files").is_some());
    assert!(rt.find("music-track-save").is_some());
    assert!(rt.find("delete-version-0").is_none());
    assert!(rt.find("delete-other-versions").is_none());
    for i in 0..=1 {
        for field in ["name", "note"] {
            assert!(rt.find(&format!("audio-file-{i}/{field}")).is_none());
        }
    }
    assert!(rt.find("audio-file-0/favorite-heading").is_some());
    assert!(rt.find("audio-file-1/favorite-heading").is_none());
    assert!(rt.find("delete-version-1").is_some());
    assert!(rt.find("identical-copy-1").is_some());
    assert!(rt.find("finish-comparison").is_none());
    assert_eq!(
        catalog::read_tracks(&s.db, true).unwrap()[0]
            .file_path
            .as_ref(),
        Some(&second)
    );
    let (x, y) = rt.find("delete-version-1").unwrap();
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while rt.find("version-impact").is_none() {
        assert!(
            std::time::Instant::now() < deadline,
            "missing deletion preview"
        );
        rt.frame(0.1);
    }
    rt.frame(0.3);
    for key in ["version-impact", "version-kept", "version-removed"] {
        assert!(
            rt.elements()
                .iter()
                .any(|e| e.path.ends_with(key) && e.visible[3] > 0.),
            "{key}"
        );
    }
    assert!(second.is_file() && dir.path().join("a.wav").is_file());
}

#[test]
fn dragging_a_version_waveform_only_moves_its_own_clock() {
    let (dir, s) = setup();
    let id = add(&s.db, &dir.path().join("a.wav"), "1927-03-09");
    let second = dir.path().join("b.flac");
    let b = add(&s.db, &second, "1927-03-09");
    fs::write(second, include_bytes!("../test_audio/tone.flac")).unwrap();
    let tx = s.db.unchecked_transaction().unwrap();
    merge(&tx, id, b).unwrap();
    tx.commit().unwrap();
    let path = s.database_path().to_owned();
    let mut rt = rune::App::new(ui::spec())
        .init(move || App::new(catalog::open(&path)))
        .headless_runtime((1100., 760.), rune::Env::default());
    rt.frame(0.);
    rt.update(move |a, _| panel::select(a, panel::MULTIPLE));
    rt.frame(0.3);
    let (x, y) = rt.find("audio-versions").unwrap();
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while rt.find("version-waveform-0").is_none() || rt.find("version-waveform-1").is_none() {
        assert!(
            std::time::Instant::now() < deadline,
            "missing version waveforms"
        );
        rt.frame(0.05);
    }
    rt.frame(0.3);
    let clock = |rt: &rune::Runtime<App>, key: &str| {
        rt.elements()
            .iter()
            .find(|e| e.key.as_deref() == Some(key))
            .unwrap()
            .text
            .clone()
    };
    let before = clock(&rt, "version-clock-0");
    let ([x, y, w, h], _) = rt.presented("version-waveform-0").unwrap();
    assert!(w > 200. && h >= 40.);
    rt.pointer_down(x + w * 0.1, y + h * 0.5);
    rt.pointer_move(x + w * 0.95, y + h * 0.5);
    rt.frame(0.1);
    assert_ne!(before, clock(&rt, "version-clock-0"));
    assert_eq!(rt.presented("version-waveform-0").unwrap().0, [x, y, w, h]);
    assert_eq!(before, clock(&rt, "version-clock-1"));
}

#[test]
fn multiple_versions_open_from_library_and_allow_bulk_cleanup_selection() {
    let (dir, s) = setup();
    let id = add(&s.db, &dir.path().join("a.wav"), "1927-03-09");
    let b = add(&s.db, &dir.path().join("b.wav"), "1927-03-09");
    fs::write(
        dir.path().join("b.wav"),
        include_bytes!("../test_audio/tone.flac"),
    )
    .unwrap();
    let tx = s.db.unchecked_transaction().unwrap();
    merge(&tx, id, b).unwrap();
    tx.commit().unwrap();
    let path = s.database_path().to_owned();
    let mut rt = rune::App::new(ui::spec())
        .init(move || App::new(catalog::open(&path)))
        .headless_runtime((1100., 760.), rune::Env::default());
    rt.frame(0.);
    rt.update(move |a, _| panel::select(a, panel::MULTIPLE));
    rt.frame(0.3);
    let (x, y) = rt.find("audio-versions").expect("version count");
    let checkbox = rt.find("music-select-track-0").unwrap();
    let description = rt.find("track-description").unwrap();
    assert!(checkbox.0 < x && x < description.0);
    assert!(rt.find("sound-quality").is_none());
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.1);
    assert!(rt.find("audio-files").is_some());
    assert!(rt.find("candidate-preview-1").is_some());
    assert!(rt.find("track-tab-versions").is_some());
    assert!(rt.find("music-track-save").is_some());
    let mut bottom = 0.;
    assert!(rt.find("finish-comparison").is_none());
    for key in ["audio-file-0", "audio-file-1"] {
        let el = rt
            .elements()
            .into_iter()
            .find(|e| e.path.ends_with(key))
            .unwrap();
        assert!(
            el.rect[1] >= bottom && el.visible[3] > 0.,
            "{key}: {:?}",
            el.rect
        );
        bottom = el.rect[1] + el.rect[3];
    }
    for key in [
        "sound-quality-1/star-4",
        "track-tab-information",
        "sound-quality/star-3",
        "track-tab-versions",
        "include-in-bulk-cleanup",
    ] {
        if key == "sound-quality/star-3" {
            // The ratings may fall below the information viewport.
            rt.update(|_, tx| tx.scroll_into_view("track-ratings"));
            rt.frame(0.3);
            let (left, y) = rt.find("track-ratings/overall/rating-stars/star-5").unwrap();
            let (right, other_y) = rt.find("sound-quality/star-1").unwrap();
            assert!(left < right && (y - other_y).abs() < 1., "{left},{y} / {right},{other_y}");
        }
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("{key}"));
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.3);
    }
    assert!(rt.find("version-actions-trigger").is_none());
    let (x, y) = rt.find("music-track-save").unwrap();
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.3);
    assert_eq!(
        s.db.query_row(
            "SELECT quality FROM version_notes WHERE path=?",
            [dir.path().join("a.wav").to_str().unwrap()],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        3
    );
    assert_eq!(
        s.db.query_row(
            "SELECT quality FROM version_notes WHERE path=?",
            [dir.path().join("b.wav").to_str().unwrap()],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        4
    );
    assert!(s
        .db
        .query_row(
            "SELECT compared FROM version_state WHERE track_id=?",
            [id],
            |r| r.get::<_, bool>(0)
        )
        .unwrap());
    assert!(rt.find("audio-versions").is_some());
    rt.update(move |a, _| crate::track_edit::open_versions(a, id));
    rt.frame(0.3);
    for key in ["include-in-bulk-cleanup", "music-track-save"] {
        let (x, y) = rt.find(key).unwrap();
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.3);
    }
    assert!(cleanup::plan(&s.db, &cleanup::Scope::Bulk)
        .unwrap()
        .is_empty());
}

#[test]
fn delete_others_only_targets_the_open_track_and_preserves_its_favorite() {
    let (dir, mut s) = setup();
    let db = &mut s.db;
    let paths =
        ["a.wav", "b.wav", "c.wav", "d.wav", "e.wav", "f.wav"].map(|name| dir.path().join(name));
    let ids = paths.each_ref().map(|path| add(db, path, "1927-03-09"));
    let tx = db.transaction().unwrap();
    for &other in &ids[1..4] {
        merge(&tx, ids[0], other).unwrap();
    }
    merge(&tx, ids[4], ids[5]).unwrap();
    tx.execute(
        "UPDATE version_state SET compared=1 WHERE track_id=?",
        [ids[4]],
    )
    .unwrap();
    tx.execute(
        "UPDATE audio_versions SET restored_file_path='protected.wav' WHERE file_path=?",
        [paths[3].to_str()],
    )
    .unwrap();
    tx.commit().unwrap();
    let scope = cleanup::Scope::Others(ids[0], paths[0].display().to_string());
    let items = cleanup::plan(db, &scope).unwrap();
    assert_eq!(items.len(), 2);
    favorite(db, ids[0], paths[1].to_str().unwrap()).unwrap();
    assert!(cleanup::run_with(db, &items, &scope, |_| panic!("favorite changed")).is_err());
    favorite(db, ids[0], paths[0].to_str().unwrap()).unwrap();
    cleanup::run_with(db, &items, &scope, |path| {
        assert!(paths[1..3].contains(&path.to_owned()));
        fs::rename(path, path.with_extension("mock-trash"))?;
        Ok(())
    })
    .unwrap();
    assert_eq!(
        paths.each_ref().map(|p| p.exists()),
        [true, false, false, true, true, true]
    );
    assert!(cleanup::plan(db, &scope).unwrap().is_empty());
}

#[test]
fn cleanup_rechecks_selection_and_restores_links_if_trash_fails() {
    let (dir, mut s) = setup();
    let a = dir.path().join("a.wav");
    let b = dir.path().join("b.wav");
    let (backing, voice) = crate::karaoke::seed_version(&s, &a, true);
    let (kept, kept_voice) = crate::karaoke::seed_version(&s, &b, false);
    let db = &mut s.db;
    let id = add(db, &a, "1927-03-09");
    let other = add(db, &b, "1927-03-09");
    let tx = db.transaction().unwrap();
    merge(&tx, id, other).unwrap();
    tx.execute("UPDATE version_state SET compared=1 WHERE track_id=?", [id])
        .unwrap();
    tx.commit().unwrap();
    let bulk = cleanup::Scope::Bulk;
    let items = cleanup::plan(db, &bulk).unwrap();
    assert_eq!(items.len(), 1);
    db.execute("UPDATE version_state SET compared=0 WHERE track_id=?", [id])
        .unwrap();
    assert!(cleanup::run_with(db, &items, &bulk, |_| panic!("stale selection")).is_err());
    db.execute("UPDATE version_state SET compared=1 WHERE track_id=?", [id])
        .unwrap();
    assert!(cleanup::run_with(db, &items, &bulk, |_| Err("no permission".into())).is_err());
    assert_eq!(backups(db, id).unwrap()[0].0, b);
    let one = cleanup::Scope::One(id, a.to_str().unwrap().to_owned());
    let replacement = cleanup::plan(db, &one).unwrap();
    assert!(cleanup::run_with(db, &replacement, &one, |_| Err("no permission".into())).is_err());
    assert_eq!(backups(db, id).unwrap()[0].0, b);
    assert!(backing.exists() && voice.exists());
    cleanup::run_with(db, &replacement, &one, |path| {
        assert!(path == a || path == backing || path == voice);
        fs::rename(path, dir.path().join("mock-trash").with_extension(path.extension().unwrap()))?;
        Ok(())
    })
    .unwrap();
    assert!(b.exists());
    assert!(kept.exists() && kept_voice.exists());
    assert!(!backing.exists() && !voice.exists());
    assert!(backups(db, id).unwrap().is_empty());
    assert!(crate::karaoke::cues(&s, &backing).is_err());
}

#[test]
fn identical_copies_skip_bulk_cleanup_and_individual_deletion_preserves_links() {
    let (dir, mut s) = setup();
    let db = &mut s.db;
    let a = dir.path().join("musical.wav");
    let b = dir.path().join("músical.wav");
    let id = add(db, &a, "1927-03-09");
    let other = add(db, &b, "1927-03-09");
    for path in [&a, &b] {
        crate::library_repair::save_fingerprint(
            db,
            path.to_str().unwrap(),
            crate::library_repair::fingerprint(path),
        )
        .unwrap();
    }
    let tx = db.transaction().unwrap();
    merge(&tx, id, other).unwrap();
    tx.execute_batch(&format!(
        "INSERT INTO playlists(id,name) VALUES(99,'P');
        INSERT INTO playlist_tracks(playlist_id,position,track_id) VALUES(99,1,{id});
        INSERT INTO tandas(id,title,musical_type_id) VALUES(99,'T',1);
        INSERT INTO tanda_tracks(tanda_id,position,track_id) VALUES(99,1,{id});"
    ))
    .unwrap();
    tx.commit().unwrap();
    let mut state = panel::State::default();
    state
        .refresh(db, &catalog::read_tracks(db, true).unwrap())
        .unwrap();
    assert!(!state.pending(id));
    assert!(cleanup::plan(db, &cleanup::Scope::Bulk)
        .unwrap()
        .is_empty());
    for (remove, keep) in [(&a, &b), (&b, &a)] {
        let tx = db.transaction().unwrap();
        if remove == &b {
            favorite(&tx, id, a.to_str().unwrap()).unwrap();
        }
        tx.execute(
            "UPDATE playlist_tracks SET broadcast_path=? WHERE playlist_id=99",
            [remove.to_str()],
        )
        .unwrap();
        tx.commit().unwrap();
        let one = cleanup::Scope::One(id, remove.to_str().unwrap().to_owned());
        let items = cleanup::plan(db, &one).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].keep, keep.to_str().unwrap());
        cleanup::run_with(db, &items, &one, |path| {
            assert_eq!(path, remove);
            fs::rename(path, path.with_extension("mock-trash"))?;
            Ok(())
        })
        .unwrap();
        assert!(db.query_row("SELECT t.file_path=?2 AND p.broadcast_path=?2 FROM tracks t JOIN playlist_tracks p ON p.track_id=t.id JOIN tanda_tracks d ON d.track_id=t.id WHERE t.id=?1",params![id,keep.to_str()],|r|r.get::<_,bool>(0)).unwrap());
        assert!(cleanup::plan(
            db,
            &cleanup::Scope::One(id, keep.to_str().unwrap().to_owned())
        )
        .unwrap()
        .is_empty());
        if remove == &a {
            let other = add(db, &a, "1927-03-09");
            let tx = db.transaction().unwrap();
            merge(&tx, id, other).unwrap();
            tx.commit().unwrap();
        }
    }
}

#[test]
fn import_is_optional_and_a_new_file_resets_bulk_cleanup_selection() {
    let (dir, s) = setup();
    let db = &s.db;
    let a = dir.path().join("a.wav");
    let b = dir.path().join("b.wav");
    let id = add(db, &a, "1927-03-09");
    let other = add(db, &b, "1927-03-09");
    let tx = db.unchecked_transaction().unwrap();
    tx.execute(
        "INSERT OR REPLACE INTO settings(key,value) VALUES('group_versions','false')",
        [],
    )
    .unwrap();
    let files = HashMap::from([(id, a), (other, b.clone())]);
    assert!(group(&tx, &files, false).unwrap().redirects.is_empty());
    tx.execute(
        "UPDATE settings SET value='true' WHERE key='group_versions'",
        [],
    )
    .unwrap();
    assert_eq!(group(&tx, &files, false).unwrap().redirects.len(), 1);
    tx.execute("UPDATE version_state SET compared=1 WHERE track_id=?", [id])
        .unwrap();
    tx.commit().unwrap();
    let c = dir.path().join("c.wav");
    let third = add(db, &c, "1927-03-09");
    let tx = db.unchecked_transaction().unwrap();
    group(&tx, &HashMap::from([(third, c)]), false).unwrap();
    assert!(tx.query_row("SELECT NOT compared AND file_path=?2 FROM tracks JOIN version_state ON id=track_id WHERE id=?1",params![id,b.to_str()],|r|r.get::<_,bool>(0)).unwrap());
    assert_eq!(backups(&tx, id).unwrap().len(), 2);
}
