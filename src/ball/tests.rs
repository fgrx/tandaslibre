use super::*;
use crate::{catalog, ui};

fn library(path: &std::path::Path) -> App {
    let db = path.join("ball.sqlite");
    catalog::seed_user_tracks(&db, &(1..=15).collect::<Vec<_>>()).unwrap();
    {
        let (_, s) = catalog::open(&db).unwrap();
        for id in 1..=15 {
            let file = path.join(format!("{id}.wav"));
            std::fs::write(&file, include_bytes!("../test_audio/tone.wav")).unwrap();
            s.db.execute(
                "UPDATE tracks SET is_local=1,file_path=?1,is_cortina=(id=15),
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
    assert_eq!(second.items.first().unwrap().id, 15);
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
    assert!(engine::generate(snapshot(&app, &p).unwrap(), &p, l).is_err());
    s.history.borrow_mut().apply(&s.db, false, None).unwrap();
    app.audio.broadcast.refresh(s);
    assert_eq!(signature(&app.audio.broadcast), old);
}

#[test]
fn filters_profiles_and_settings_survive_reopening() {
    let dir = tempfile::tempdir().unwrap();
    let app = library(dir.path());
    let (_, s) = app.catalog.as_ref().unwrap();
    let mut p = Plan::new(Language::French);
    p.days = 7;
    p.ranks = [100, 0, 0, 0];
    save(s, "ball.plan", &p).unwrap();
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
    p.mode = 1;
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
fn generator_fits_broadcast_window() {
    let dir = tempfile::tempdir().unwrap();
    let app = library(dir.path());
    let mut rt = rune::App::new(ui::spec())
        .init(move || app)
        .headless_runtime((640., 600.), rune::Env::default());
    rt.frame(0.);
    rt.click("t-broadcast");
    rt.frame(0.5);
    rt.click("ball-open");
    rt.frame(0.5);
    assert!(rt.state.audio.broadcast.ball.form.is_some());
    let ([x, y, w, h], _) = rt.presented("ball-submit").unwrap();
    assert!(
        x >= 0. && y >= 0. && x + w <= 640. && y + h <= 600.,
        "{x} {y} {w} {h}"
    );
    for tab in ["ball-filters", "ball-phases", "ball-setup"] {
        rt.click(tab);
        rt.frame(0.5);
        assert!(rt.find("ball-submit").is_some());
        if tab == "ball-phases" {
            assert!(rt.presented("phase-name").is_some());
        }
    }
}

#[test]
fn background_result_does_not_overwrite_a_changed_queue() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = library(dir.path());
    let mut plan = Plan::new(Language::French);
    plan.hours = 0;
    plan.minutes = 1;
    plan.sizes = [2; 3];
    let (wake, done) = mpsc::channel();
    app.audio.waker = Some(Arc::new(move || {
        let _ = wake.send(());
    }));
    launch(&mut app, plan).unwrap();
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
