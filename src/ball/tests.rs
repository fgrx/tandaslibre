use super::*;
use crate::{catalog, ui};

fn library(path: &std::path::Path) -> App {
    let db = path.join("ball.sqlite");
    catalog::seed_user_tracks(&db, &(1..=20).collect::<Vec<_>>()).unwrap();
    {
        let (_, s) = catalog::open(&db).unwrap();
        for id in 1..=20 {
            let file = path.join(format!("{id}.wav"));
            std::fs::write(&file, include_bytes!("../test_audio/tone.wav")).unwrap();
            s.db.execute(
                "UPDATE tracks SET is_local=1,file_path=?1,is_cortina=(id>=15),
                musical_type_id=CASE WHEN id IN (5,6) THEN 2 WHEN id IN (11,12) THEN 3 ELSE 1 END,
                title=CASE WHEN id=14 THEN 'La Cumparsita' ELSE title END WHERE id=?2",
                rusqlite::params![file.to_str(), id],
            )
            .unwrap();
        }
    }
    App::new(catalog::open(&db))
}
#[test]
fn picker_previews_before_adding_and_falls_back_after_playlist() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = library(dir.path());
    let (_, settings) = app.catalog.as_ref().unwrap();
    settings
        .db
        .execute_batch(
            "INSERT INTO playlists(id,name,is_cortina) VALUES(99,'Bal',1);
         INSERT INTO playlist_tracks(playlist_id,position,track_id) VALUES(99,1,15);",
        )
        .unwrap();
    let mut plan = Plan::new(Language::French);
    plan.playlist = Some(99);
    plan.sizes = [2; 3];
    save(settings, "ball.plan", &plan).unwrap();
    crate::music_ui::load_playlists(&mut app);
    let mut rt = rune::App::new(ui::spec())
        .init(move || app)
        .headless_runtime((720., 1200.), rune::Env::default());
    rt.frame(0.);
    rt.click("t-broadcast");
    rt.frame(0.5);
    for (i, button) in ["suggest-generate", "suggest-cortina", "suggest-cortina"]
        .iter()
        .enumerate()
    {
        rt.click("broadcast-append");
        rt.frame(0.3);
        rt.click(if i == 0 {
            "broadcast-add-tanda"
        } else {
            "broadcast-add-cortina"
        });
        rt.frame(0.3);
        if i == 0 {
            rt.click("automatic-tanda-trigger");
            rt.frame(0.3);
            let ([_, top, _, height], _) = rt.presented("automatic-tanda-trigger").unwrap();
            let ([_, first, _, _], _) = rt.presented("suggest-saved").unwrap();
            let ([_, second, _, _], _) = rt.presented("suggest-generate").unwrap();
            assert!(first >= top + height && second > first);
        }
        let before = signature(&rt.state.audio.broadcast);
        rt.click(button);
        let limit = std::time::Instant::now() + Duration::from_secs(5);
        loop {
            poll(&mut rt.state);
            rt.frame(0.3);
            if rt.presented("suggest-add").is_some() {
                break;
            }
            assert!(std::time::Instant::now() < limit, "{button}");
        }
        assert_eq!(before, signature(&rt.state.audio.broadcast));
        if i == 1 {
            assert!(rt.presented("suggest-preview-15").is_some());
        }
        rt.click("suggest-add");
        rt.frame(0.5);
        assert_eq!(rt.state.audio.broadcast.entries.len(), 2 + i);
    }
    let entries = &rt.state.audio.broadcast.entries;
    assert_eq!(entries[2].track, 15);
    assert!(entries[3].track > 15);
    assert!(
        crate::tandas::read(&rt.state.catalog.as_ref().unwrap().1.db, None)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn suggestion_uses_prefix_for_cycle_but_reserves_the_whole_queue() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = library(dir.path());
    let (_, s) = app.catalog.as_ref().unwrap();
    let l = Language::French;
    let mut plan = Plan::new(l);
    plan.mode = 2;
    plan.sizes = [2; 3];
    for id in [1, 2, 3] {
        app.audio
            .broadcast
            .enqueue_tracks(
                s,
                &[(id, &dir.path().join(format!("{id}.wav")))],
                true,
                None,
                broadcast::QueueTarget::End,
            )
            .unwrap();
    }
    let anchor = app.audio.broadcast.entries[2].id;
    let pool = snapshot_before(&app, &plan, Some(anchor)).unwrap();
    assert_eq!(pool.next, 2);
    assert_eq!(pool.moods.len(), 2);
    assert!(!pool.songs.contains_key(&3));
    let preview = engine::suggest(pool, &plan, &[], l).unwrap();
    assert!(preview.reason.contains("2 dernières tandas"));
    assert_eq!(preview.ids.len(), 2);
    assert!(preview.ids.iter().all(|id| matches!(id, 5 | 6)));
    assert_eq!(app.audio.broadcast.entries.len(), 3);
}

#[test]
fn another_suggestion_rotates_eligible_orchestras_before_repeating() {
    let dir = tempfile::tempdir().unwrap();
    let app = library(dir.path());
    let l = Language::French;
    let mut plan = Plan::new(l);
    plan.sizes = [2; 3];
    let mut pool = snapshot(&app, &plan).unwrap();
    pool.songs.retain(|id, _| matches!(id, 1..=4 | 7..=10));
    for t in pool.songs.values_mut() {
        t.orch = if t.id <= 4 {
            101
        } else if t.id < 9 {
            102
        } else {
            103
        };
        t.rank = (t.orch - 101) as usize;
    }
    pool.saved = [[1, 2], [3, 4], [7, 8], [9, 10]]
        .map(|ids| Source {
            ids: ids.to_vec(),
            eq: None,
        })
        .into();
    for mode in [1, 2] {
        plan.mode = mode;
        if mode == 2 {
            pool.saved.clear();
        }
        let mut seen = vec![vec![1, 2]];
        let mut orchestras = HashSet::from([101]);
        for _ in 0..2 {
            let p = engine::suggest(pool.clone(), &plan, &seen, l).unwrap();
            assert!(orchestras.insert(pool.songs[&p.ids[0]].orch));
            seen.push(p.ids);
        }
        let next = engine::suggest(pool.clone(), &plan, &seen, l).unwrap();
        assert_eq!(pool.songs[&next.ids[0]].orch, 101);
    }
}

#[test]
fn saved_suggestions_keep_order_length_and_eq_and_skip_seen_sets() {
    let dir = tempfile::tempdir().unwrap();
    let app = library(dir.path());
    let l = Language::French;
    let mut plan = Plan::new(l);
    plan.sizes = [2; 3];
    let mut pool = snapshot(&app, &plan).unwrap();
    let eq = Some([1, 0, -1]);
    pool.saved = vec![Source {
        ids: vec![3, 1, 2],
        eq,
    }];
    for t in pool.songs.values_mut() {
        t.orch = 1;
    }
    let preview = engine::suggest(pool.clone(), &plan, &[], l).unwrap();
    assert_eq!(preview.ids, [3, 1, 2]);
    assert_eq!(preview.eq, eq);
    assert!(engine::suggest(pool, &plan, &[vec![1, 2, 3]], l).is_err());
}

#[test]
fn energy_uses_dance_tempo_and_playback_speed() {
    for (g, bpm) in [(0, 125.), (1, 65.), (2, 110.)] {
        assert_eq!(track_energy(g, Some(bpm), 100, 1), 1);
        assert_eq!(track_energy(g, Some(bpm), 110, 1), 2);
        assert_eq!(track_energy(g, Some(bpm), 90, 5), 4);
        assert_eq!(track_energy(g, Some(bpm), 115, 3), 5);
        assert_eq!(track_energy(g, Some(bpm), 85, 2), 1);
        assert_eq!(track_energy(g, None, 100, 4), 4);
    }
    assert_eq!(track_energy(1, Some(195.), 100, 1), 1);
    assert_eq!(track_energy(2, Some(220.), 100, 1), 1);
}

#[test]
fn recording_years_filter_each_phase_for_both_sources() {
    let dir = tempfile::tempdir().unwrap();
    let app = library(dir.path());
    let l = Language::French;
    let mut p = Plan::new(l);
    p.sizes = [2; 3];
    p.hours = 0;
    p.minutes = 1;
    p.phases.truncate(2);
    for (phase, year) in p.phases.iter_mut().zip([1930, 1950]) {
        phase.from = year;
        phase.to = year;
        phase.share = 50;
    }
    let mut pool = snapshot(&app, &p).unwrap();
    pool.songs.retain(|&id, _| id <= 6);
    for song in pool.songs.values_mut() {
        song.orch = 1;
        song.year = if song.id <= 2 { 1930 } else { 1950 };
    }
    for ids in [[1, 2], [3, 4], [5, 6]] {
        pool.saved.push(Source {
            ids: ids.to_vec(),
            eq: None,
        });
    }
    for mode in [1, 2] {
        p.mode = mode;
        let out = engine::generate(pool.clone(), &p, l).unwrap();
        assert!(out.items[..2].iter().all(|i| matches!(i.id, 1 | 2)));
        assert!(out.items[3..5].iter().all(|i| matches!(i.id, 3 | 4)));
        let mut outside = pool.clone();
        outside.songs.get_mut(&1).unwrap().year = 1931;
        assert!(engine::generate(outside, &p, l).is_err());
    }
}

#[test]
fn late_orchestras_wait_until_half_of_the_complete_set() {
    assert!(second_half_only("Osvaldo PUGLIESE"));
    assert!(second_half_only("Alfredo Gobbi"));
    assert!(!second_half_only("Carlos Di Sarli"));
    let dir = tempfile::tempdir().unwrap();
    let app = library(dir.path());
    let l = Language::French;
    let mut p = Plan::new(l);
    p.sizes = [2; 3];
    p.hours = 0;
    p.minutes = 1;
    let mut pool = snapshot(&app, &p).unwrap();
    pool.songs.retain(|&id, _| id <= 6);
    pool.second_half = HashSet::from([42]);
    for ids in [[1, 2], [3, 4], [5, 6]] {
        pool.saved.push(Source {
            ids: ids.to_vec(),
            eq: None,
        });
    }
    for mode in [1, 2] {
        p.mode = mode;
        for song in pool.songs.values_mut() {
            song.orch = if song.id >= 5 { 42 } else { 1 };
        }
        let out = engine::generate(pool.clone(), &p, l).unwrap();
        assert!(out.items[6..].iter().all(|i| matches!(i.id, 5 | 6)));
        // The second tango starts after 30 s, but before half of the
        // actual duration once the full vals and both cortinas are included.
        for id in [3, 4] {
            pool.songs.get_mut(&id).unwrap().orch = 42;
        }
        assert!(engine::generate(pool.clone(), &p, l).is_err());
        let mut extension = pool.clone();
        extension.existing = Duration::from_secs(120);
        extension.recent.push((1, String::new(), 1940));
        assert!(engine::generate(extension, &p, l).is_ok());
    }
}

#[test]
fn cycle_append_and_finale() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = library(dir.path());
    let l = Language::French;
    let mut p = Plan::new(l);
    p.mode = 0;
    p.sizes = [2; 3];
    p.hours = 0;
    p.minutes = 1;
    let first = engine::generate(snapshot(&app, &p).unwrap(), &p, l).unwrap();
    assert_eq!(first.items.len(), 8);
    let (_, s) = app.catalog.as_ref().unwrap();
    app.audio.broadcast.enqueue_ball(s, &first.items).unwrap();
    let old = signature(&app.audio.broadcast);
    p.minutes = 2;
    p.finale = true;
    p.closing = true;
    let second = engine::generate(snapshot(&app, &p).unwrap(), &p, l).unwrap();
    assert!(second.openings.is_none());
    assert!(second.items.first().unwrap().id >= 15);
    assert_eq!(second.items.last().unwrap().id, 14);
    app.audio.broadcast.enqueue_ball(s, &second.items).unwrap();
    assert!(signature(&app.audio.broadcast).starts_with(&old));
    let entries = &app.audio.broadcast.entries;
    let genres = broadcast::graph_tandas(entries)
        .map(|g| {
            assert_eq!(g.len(), 2);
            g[0].musical_type_id
        })
        .collect::<Vec<_>>();
    assert_eq!(genres, [1, 1, 2, 1, 1, 3, 1]);
    assert_eq!(
        entries
            .iter()
            .filter(|e| !e.cortina)
            .map(|e| e.track)
            .collect::<HashSet<_>>()
            .len(),
        14
    );
    assert_eq!(entries.iter().filter(|e| e.cortina).count(), 6);
    assert_eq!(
        entries
            .iter()
            .map(|e| e.track)
            .collect::<HashSet<_>>()
            .len(),
        20
    );
    assert!(engine::generate(snapshot(&app, &p).unwrap(), &p, l).is_err());
    s.history.borrow_mut().apply(&s.db, false, None).unwrap();
    app.audio.broadcast.refresh(s);
    assert_eq!(signature(&app.audio.broadcast), old);
}

#[test]
fn repeated_titles_cannot_fill_missing_tracks_or_cortinas() {
    let dir = tempfile::tempdir().unwrap();
    let app = library(dir.path());
    let l = Language::French;
    let mut p = Plan::new(l);
    p.sizes = [2; 3];
    p.hours = 0;
    p.minutes = 1;
    let mut pool = snapshot(&app, &p).unwrap();
    pool.songs.retain(|&id, _| id <= 6);
    pool.saved = [[1, 2], [3, 4], [5, 6]]
        .map(|ids| Source {
            ids: ids.to_vec(),
            eq: None,
        })
        .into();
    for mode in [1, 2] {
        p.mode = mode;
        for id in [2, 3] {
            let mut duplicate = pool.clone();
            duplicate.songs.get_mut(&id).unwrap().title = pool.songs[&1].title.clone();
            assert!(engine::generate(duplicate, &p, l).is_err());
        }
    }
    for (_, _, title) in &mut pool.cortinas {
        *title = key("Même cortina");
    }
    let error = engine::generate(pool, &p, l).err().unwrap();
    assert!(error.contains("cortinas distinctes"));
}

#[test]
fn filters_profiles_and_settings_survive_reopening() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = library(dir.path());
    let mut p = Plan::new(Language::French);
    p.mode = 2;
    p.phases[0].voice = 1;
    p.phases[0].style = 4;
    p.days = 7;
    p.ranks = [100, 0, 0, 0];
    launch(&mut app, p.clone()).unwrap();
    let (_, s) = app.catalog.as_ref().unwrap();
    s.write("ball.pop.3", "5").unwrap();
    s.db.execute(
        "UPDATE tracks SET last_played_at=CURRENT_TIMESTAMP WHERE id=2",
        [],
    )
    .unwrap();
    save(
        s,
        "ball.profile.2",
        &vec![Period {
            from: 1940,
            to: 1941,
            traits: [5, 4, 3, 2, 1, 2, 3],
        }],
    )
    .unwrap();
    drop(app);
    let app = App::new(catalog::open(&dir.path().join("ball.sqlite")));
    let (_, s) = app.catalog.as_ref().unwrap();
    let plan = read::<Plan>(s, "ball.plan").unwrap();
    assert_eq!(plan.mode, 2);
    assert_eq!(plan.phases[0].voice, 1);
    assert_eq!(plan.phases[0].style, 4);
    assert_eq!(plan.ranks, [100, 0, 0, 0]);
    let pool = snapshot(&app, &plan).unwrap();
    assert!(!pool.songs.contains_key(&2));
    assert_eq!(pool.songs[&3].traits, [5, 4, 3, 2, 1, 2, 3]);
    assert_eq!(pool.songs[&3].pop, 5);
    assert_eq!(pool.songs[&1].traits, [3; 7]);
    p.unrated = false;
    assert!(snapshot(&app, &p).unwrap().songs.is_empty());
}

#[test]
fn saved_tanda_trims_middle_then_lowest_rating() {
    let dir = tempfile::tempdir().unwrap();
    let app = library(dir.path());
    let l = Language::French;
    let mut p = Plan::new(l);
    assert_eq!(p.mode, 1);
    p.sizes = [2; 3];
    p.hours = 0;
    p.minutes = 1;
    let mut pool = snapshot(&app, &p).unwrap();
    pool.saved = vec![
        Source {
            ids: vec![1, 7, 2],
            eq: Some([1, 0, 0]),
        },
        Source {
            ids: vec![3, 8, 4],
            eq: None,
        },
        Source {
            ids: vec![5, 6],
            eq: None,
        },
    ];
    for (id, rating) in [(3, 1), (8, 4), (4, 5)] {
        pool.songs.get_mut(&id).unwrap().rating = rating;
    }
    let result = engine::generate(pool, &p, l).unwrap();
    let ids: Vec<_> = result.items.iter().map(|t| t.id).collect();
    assert!(ids.windows(2).any(|w| w == [1, 2]));
    assert!(ids.windows(2).any(|w| w == [8, 4]));
    assert_eq!(
        result.items.iter().find(|t| t.id == 1).unwrap().eq,
        Some([1, 0, 0])
    );
}

#[test]
fn saved_tandas_can_change_order_despite_a_rating_gap() {
    let dir = tempfile::tempdir().unwrap();
    let app = library(dir.path());
    let l = Language::French;
    let mut p = Plan::new(l);
    p.sizes = [2; 3];
    p.hours = 0;
    p.minutes = 1;
    let mut openings = HashSet::new();
    for seed in 0..32 {
        let mut pool = snapshot(&app, &p).unwrap();
        pool.saved = [[1, 2], [3, 4], [5, 6]]
            .map(|ids| Source {
                ids: ids.to_vec(),
                eq: None,
            })
            .into();
        for song in pool.songs.values_mut() {
            song.rating = if song.id <= 2 { 5 } else { 1 };
            song.pop = 3;
            song.year = 1940;
            song.voice = String::new();
            song.instrumental = true;
            song.bpm = 0;
        }
        fastrand::seed(seed);
        let result = engine::generate(pool, &p, l).unwrap();
        let ids: Vec<_> = result.items.iter().map(|t| t.id).collect();
        assert!(matches!(
            ids.as_slice(),
            [1, 2, 15..=20, 3, 4, 15..=20, 5, 6] | [3, 4, 15..=20, 1, 2, 15..=20, 5, 6]
        ));
        openings.insert(ids[0]);
    }
    assert_eq!(openings.len(), 2);
}

#[test]
fn rotate_opening_orchestras_even_when_their_scores_differ() {
    let dir = tempfile::tempdir().unwrap();
    let app = library(dir.path());
    let l = Language::French;
    let mut p = Plan::new(l);
    p.sizes = [2; 3];
    p.hours = 0;
    p.minutes = 1;
    let mut pool = snapshot(&app, &p).unwrap();
    pool.openings = vec![vec![1, 2, 3], vec![4, 5, 3], vec![6, 7, 3]];
    for (orch, ids) in [
        (1, [1, 2]),
        (2, [3, 4]),
        (3, [5, 6]),
        (4, [7, 8]),
        (8, [9, 10]),
    ] {
        for id in ids {
            let song = pool.songs.get_mut(&id).unwrap();
            song.orch = orch;
            song.rank = if orch <= 3 { 0 } else { 3 };
            song.year = 1940;
            song.voice.clear();
            song.instrumental = true;
            song.bpm = 0;
        }
        pool.saved.push(Source {
            ids: ids.to_vec(),
            eq: None,
        });
    }
    let result = engine::generate(pool, &p, l).unwrap();
    assert_eq!(
        result.openings.unwrap(),
        [vec![8, 4, 3], vec![1, 2, 3], vec![4, 5, 3]]
    );
}

#[test]
fn remember_opening_after_queue_undo_and_restart() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = library(dir.path());
    let mut p = Plan::new(Language::French);
    p.mode = 2;
    p.sizes = [2; 3];
    p.hours = 0;
    p.minutes = 1;
    let (wake, done) = mpsc::channel();
    app.audio.waker = Some(Arc::new(move || {
        let _ = wake.send(());
    }));
    launch(&mut app, p.clone()).unwrap();
    done.recv_timeout(Duration::from_secs(10)).unwrap();
    assert!(poll(&mut app));
    let orch = app.audio.broadcast.entries[0].orchestra_id;
    let (_, s) = app.catalog.as_ref().unwrap();
    s.history.borrow_mut().apply(&s.db, false, None).unwrap();
    drop(app);
    let app = App::new(catalog::open(&dir.path().join("ball.sqlite")));
    assert_eq!(snapshot(&app, &p).unwrap().openings, [vec![orch; 3]]);
}

#[test]
fn generator_fits_broadcast_window() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = library(dir.path());
    app.catalog
        .as_mut()
        .unwrap()
        .1
        .set_language(Language::French)
        .unwrap();
    app.audio.broadcast.ball.report.push("Tango".into());
    let mut rt = rune::App::new(ui::spec())
        .init(move || app)
        .headless_runtime((640., 600.), rune::Env::default());
    rt.frame(0.);
    rt.click("t-broadcast");
    rt.frame(0.5);
    assert!(rt.presented("ball-report").is_some());
    rt.click("ball-open");
    rt.frame(0.5);
    assert!(rt.state.audio.broadcast.ball.form.is_some());
    for label in [
        "Durée",
        "Principaux",
        "Secondaires",
        "Complémentaires",
        "Autres",
    ] {
        let key = format!("ball-{label}");
        let ([_, y, _, h], _) = rt.presented(&key).unwrap();
        let ([_, sy, _, sh], _) = rt.presented(&format!("{key}-slider")).unwrap();
        assert!((y + h / 2. - sy - sh / 2.).abs() < 2., "{label}");
    }
    for i in 0..4 {
        let ([x, y, w, h], _) = rt.presented(&format!("ball-help-{i}")).unwrap();
        rt.pointer_move(x + w / 2., y + h / 2.);
        rt.frame(1.);
        let (names, _) = rt.help_tooltip().expect("orchestras on hover");
        assert!(names.contains(','), "{names}");
        rt.pointer_move(0., 0.);
        rt.frame(1.);
        assert!(rt.help_tooltip().is_none());
    }
    let ([x, y, w, h], _) = rt.presented("ball-submit").unwrap();
    assert!(
        x >= 0. && y >= 0. && x + w <= 640. && y + h <= 600.,
        "{x} {y} {w} {h}"
    );
    for tab in ["ball-filters", "ball-phases", "ball-setup"] {
        rt.click(tab);
        rt.frame(0.5);
        assert!(rt.find("ball-submit").is_some());
        if tab == "ball-filters" {
            assert!(rt.find("ball-À partir de").is_none());
            assert!(rt.find("ball-Jusqu’à").is_none());
        }
        if tab == "ball-phases" {
            assert!(rt.find("phase-name").is_none());
            let mut bottom = 0.;
            for i in 0..5 {
                let ([x, y, w, h], _) = rt.presented(&format!("ball-phase-{i}")).unwrap();
                assert!(x >= 0. && x + w <= 640. && y >= bottom && h > 0.);
                let mut right = x + w;
                for action in ["up", "down", "remove"] {
                    let ([left, top, width, height], _) =
                        rt.presented(&format!("ball-phase-{action}-{i}")).unwrap();
                    assert!(left >= right - 1. && left + width <= 640.);
                    assert!((top + height / 2. - y - h / 2.).abs() < 2.);
                    right = left + width;
                }
                bottom = y + h;
            }
            rt.click("ball-phase-2");
            rt.frame(0.5);
            assert!(rt.find("ball-phase-editor-2").is_some());
            assert!(rt.find("phase-name").is_some());
            assert!(rt.find("ball-À partir de").is_some());
            assert!(rt.find("ball-Jusqu’à").is_some());
            assert!(rt.find("ball-phase-remove-2").is_none());
            assert!(rt.find("ball-phase-2").is_none());
            rt.click("ball-submit");
            rt.frame(0.5);
            rt.click("ball-add-phase");
            rt.frame(0.5);
            assert!(rt.find("ball-phase-editor-5").is_some());
            rt.click("ball-submit");
            rt.frame(0.5);
            assert!(rt.find("ball-phase-5").is_some());
            rt.click("ball-phase-down-0");
            rt.frame(0.5);
            rt.click("ball-phase-up-1");
            rt.frame(0.5);
            rt.click("ball-phase-remove-0");
            rt.frame(0.5);
            assert!(rt.find("ball-phase-4").is_some());
            assert!(rt.find("ball-phase-5").is_none());
        }
    }
}

#[test]
fn background_result_does_not_overwrite_a_changed_queue() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = library(dir.path());
    let mut plan = Plan::new(Language::French);
    plan.mode = 0;
    plan.phases[1].to = current_year(&app.catalog.as_ref().unwrap().1);
    plan.phases[0].to = 1955;
    plan.hours = 0;
    plan.minutes = 1;
    plan.sizes = [2; 3];
    let (wake, done) = mpsc::channel();
    app.audio.waker = Some(Arc::new(move || {
        let _ = wake.send(());
    }));
    launch(&mut app, plan).unwrap();
    let saved = read::<Plan>(&app.catalog.as_ref().unwrap().1, "ball.plan").unwrap();
    assert_eq!(saved.phases[1].to, 0);
    assert_eq!(saved.phases[0].to, 1955);
    let (_, s) = app.catalog.as_ref().unwrap();
    app.audio
        .broadcast
        .add_tracks(s, &[(1, &dir.path().join("1.wav"))])
        .unwrap();
    done.recv_timeout(Duration::from_secs(10)).unwrap();
    assert!(poll(&mut app));
    let q = &app.audio.broadcast;
    assert_eq!(q.entries.len(), 1);
    assert_eq!(q.entries[0].track, 1);
    assert!(q.error.is_some());
}
