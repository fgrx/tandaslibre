use super::*;
use crate::broadcast::{graph_groups, Entry, Removal};

fn sidebar(tab: Tab) -> Option<&'static str> {
    match tab {
        Tab::Music | Tab::Cortinas => Some(music_ui::PLAYLIST_SIDEBAR),
        Tab::Tandas => Some(tandas::folders::SIDEBAR),
        Tab::Broadcast => Some("broadcast-sidebar"),
        Tab::Database => None,
    }
}

pub(super) fn toggle_sidebar(tab: Tab, tx: &mut Tx) {
    let Some(scope) = sidebar(tab) else { return };
    if tx.focus_within(scope) {
        tx.blur();
    } else {
        match tab {
            Tab::Music | Tab::Cortinas => tx.focus("music-all-tracks", true),
            Tab::Tandas => tx.focus("tanda-folder-all", true),
            _ => tx.focus_next_in(scope, true),
        }
    }
}

pub(crate) struct TrackRange {
    card: i64,
    anchor: i64,
    end: i64,
    added: Vec<i64>,
}

pub(super) fn focused_tanda_track(tx: &Tx) -> Option<(i64, usize)> {
    let key = tx.focused()?;
    let row = ["tanda-browse-", "tanda-select-", "tanda-track-focus-"]
        .iter().find_map(|prefix| key.strip_prefix(prefix))?;
    let (id, index) = row.rsplit_once('-')?;
    Some((id.parse().ok()?, index.parse().ok()?))
}

pub(super) fn extend_selection(app: &mut App, down: bool, tx: &mut Tx) -> bool {
    if app.active_tab.is_music_library() {
        return app.music.extend_selection(down, tx);
    }
    if sidebar(app.active_tab).is_some_and(|s| tx.focus_within(s))
        || tx.focus_within("preview-waveform") || tx.focus_within("broadcast-waveform")
    {
        return false;
    }
    let (card, tracks, from) = match app.active_tab {
        Tab::Tandas => {
            let Some((id, i)) = focused_tanda_track(tx) else { return false };
            let Some(order) = tandas::track_order(app, Some(id)) else { return false };
            (id, order.to_vec(), i)
        }
        Tab::Broadcast => {
            let queue = &app.audio.broadcast;
            let Some(id) = app.commands.queue_track else { return false };
            let Some(group) = graph_groups(&queue.entries)
                .find(|g| !g[0].cortina && g.iter().any(|e| e.id == id)) else { return false };
            let i = group.iter().position(|e| e.id == id).unwrap();
            (group[0].id, group.iter().map(|e| e.id).collect(), i)
        }
        _ => return false,
    };
    let Some(&current) = tracks.get(from) else { return false };
    let to = step(Some(from), tracks.len(), 1, down);
    let mut range = app.commands.track_range.take()
        .filter(|r| r.card == card && r.end == current && tracks.contains(&r.anchor))
        .unwrap_or(TrackRange { card, anchor: current, end: current, added: Vec::new() });
    let anchor = tracks.iter().position(|&id| id == range.anchor).unwrap();
    range.end = tracks[to];
    let selected = &tracks[anchor.min(to)..=anchor.max(to)];
    // Only undo checks made by this gesture when the user reverses direction.
    if app.active_tab == Tab::Tandas {
        let checked = app.music.tanda_selection.get_mut();
        for id in range.added.drain(..) {
            checked.remove(&(card, id));
        }
        range.added.extend(selected.iter().copied().filter(|&id| checked.insert((card, id))));
        app.commands.tanda = Some(card);
        tx.focus(format!("tanda-browse-{card}-{to}"), true);
    } else {
        let queue = &mut app.audio.broadcast;
        let playing = queue.current();
        for id in range.added.drain(..) {
            queue.selected.remove(&id);
        }
        range.added.extend(selected.iter().copied()
            .filter(|&id| Some(id) != playing && queue.selected.insert(id)));
        app.commands.queue_track = Some(range.end);
        queue.collapsed_tandas.remove(&card);
        tx.blur();
        tx.scroll_into_view(format!("broadcast-track-{}", range.end));
    }
    app.commands.track_range = Some(range);
    true
}

pub(super) fn move_selection(app: &mut App, down: bool, tx: &mut Tx) -> bool {
    app.commands.track_range = None;
    if app.catalog.is_err() || sidebar(app.active_tab).is_some_and(|s| tx.focus_within(s))
        || tx.focus_within("preview-waveform") || tx.focus_within("broadcast-waveform")
    {
        return false;
    }
    match app.active_tab {
        Tab::Music | Tab::Cortinas => music_ui::shift_tracks(app, down, tx),
        Tab::Tandas => tandas::shift_tracks(app, down, tx),
        Tab::Broadcast => broadcast_ui::shift_tracks(app, down, tx),
        Tab::Database => false,
    }
}

pub(super) fn handle(app: &mut App, key: &Key, tx: &mut Tx) -> bool {
    if app.catalog.is_err() || (app.active_tab == Tab::Database && app.review.open) {
        return false;
    }
    if matches!(key, Key::Up | Key::Down | Key::Left | Key::Right | Key::Escape | Key::Enter) {
        app.commands.track_range = None;
    }
    if *key == Key::Escape && app.active_tab == Tab::Broadcast && !app.audio.broadcast.selected.is_empty() {
        app.audio.broadcast.selected.clear();
        return true;
    }
    if *key == Key::Escape && !tx.key_repeat() && music_ui::deselect_checked_tracks(app) {
        return true;
    }
    let side = sidebar(app.active_tab).filter(|scope| tx.focus_within(scope));
    if *key == Key::Escape && side.is_some() {
        tx.blur();
        return true;
    }
    if tx.focus_within("preview-waveform")
        || tx.focus_within("broadcast-waveform")
        || (tx.focus_within(TAB_STRIP) && matches!(key, Key::Left | Key::Right))
    {
        return false;
    }
    if app.active_tab == Tab::Broadcast && tx.focused().is_none() {
        if *key == Key::Escape && app.commands.queue_track.is_some() {
            return navigate_queue(app, key, false, tx);
        }
        if *key == Key::Enter && app.commands.queue_track.is_none()
            && graph_groups(&app.audio.broadcast.entries)
                .any(|g| Some(g[0].id) == app.commands.queue_card && !g[0].cortina)
        {
            return navigate_queue(app, &Key::Right, true, tx);
        }
    }
    if app.active_tab == Tab::Tandas
        && side.is_none()
        && !tx.text_focused()
        && (*key == Key::Enter || tx.focused().is_some_and(|k| k.starts_with("tanda-browse-")))
    {
        if let Some(Item::Tanda(id)) = selection(app) {
            let prefix = format!("tanda-browse-{id}-");
            let track = tx
                .focused()
                .and_then(|k| k.strip_prefix(&prefix))
                .and_then(|s| s.parse::<usize>().ok());
            if track.is_some() && matches!(key, Key::Left | Key::Escape) {
                tx.blur();
                return true;
            }
            if (*key == Key::Enter && tx.focused().is_none())
                || (track.is_some() && matches!(key, Key::Up | Key::Down | Key::Right))
            {
                let count = tandas::track_order(app, Some(id)).unwrap_or_default().len();
                if count > 0 {
                    let index = step(track, count, 1, *key != Key::Up);
                    tx.focus(format!("{prefix}{index}"), true);
                }
                return true;
            }
        }
    }
    let forward = match key {
        Key::Down | Key::Right => true,
        Key::Up | Key::Left => false,
        _ => return false,
    };
    if tx.text_focused() {
        let search = [
            "music-search",
            "tandas-search",
            "search",
            "music-playlist-search",
        ]
        .iter()
        .any(|field| tx.focus_within(field));
        if !search || matches!(key, Key::Left | Key::Right) {
            return false;
        }
    }
    if let Some(scope) = side {
        if matches!(key, Key::Left | Key::Right) && tx.focus_within(crate::ui::SIDEBAR_ROWS) {
            return false;
        }
        if forward {
            tx.focus_next_in(scope, true);
        } else {
            tx.focus_previous_in(scope, true);
        }
        return true;
    }
    if tx
        .focused()
        .is_some_and(|k| k.starts_with("tanda-track-focus-"))
    {
        // The focused track number has its own reorder keys.
        return false;
    }
    if tx.focus_within("rating-stars") && matches!(key, Key::Left | Key::Right) {
        if forward {
            tx.focus_next_in("rating-stars", true);
        } else {
            tx.focus_previous_in("rating-stars", true);
        }
        return true;
    }
    let moved = match app.active_tab {
        Tab::Music | Tab::Cortinas => app.music.navigate_tracks(forward, tx),
        Tab::Tandas => {
            let grid = app.commands.tanda_grid.borrow();
            let (ids, _) = &*grid;
            if ids.is_empty() {
                return false;
            }
            let current = ids.iter().position(|&id| Some(id) == app.commands.tanda);
            let lanes = app.commands.tanda_column_by_index.borrow();
            let i = match (current, key) {
                (Some(i), Key::Up) => (0..i).rev().find(|&j| lanes[j] == lanes[i]).unwrap_or(i),
                (Some(i), Key::Down) => (i + 1..ids.len()).find(|&j| lanes[j] == lanes[i]).unwrap_or(i),
                _ => step(current, ids.len(), 1, forward),
            };
            app.commands.tanda = Some(ids[i]);
            tx.scroll_center_unless_visible_in_instant(
                tandas::TANDAS_SCROLL,
                format!("tanda-row-{}", ids[i]),
            );
            true
        }
        Tab::Database if !app.gallery_active() && !app.results.is_empty() => {
            let db = &app.catalog.as_ref().unwrap().0;
            let current = app
                .results
                .iter()
                .position(|&i| Some(db.tracks[i].id) == app.commands.discovery_track);
            let index = app.results[step(current, app.results.len(), 1, forward)];
            app.commands.discovery_track = Some(db.tracks[index].id);
            app.results_revision += 1;
            tx.scroll_center_unless_visible_in_instant(RESULTS, format!("track-{index}"));
            true
        }
        Tab::Database => false,
        Tab::Broadcast => navigate_queue(app, key, forward, tx),
    };
    if moved {
        tx.blur();
    }
    moved
}

fn step(current: Option<usize>, len: usize, stride: usize, forward: bool) -> usize {
    match (current, forward) {
        (None, true) => 0,
        (None, false) => len - 1,
        (Some(i), true) if stride > 1 && i / stride == (len - 1) / stride => i,
        (Some(i), true) => (i + stride).min(len - 1),
        (Some(i), false) if i < stride => i,
        (Some(i), false) => i - stride,
    }
}

fn row_head(entries: &[Entry], first: &Entry) -> i64 {
    first
        .slot
        .and_then(|slot| entries.iter().find(|e| e.slot == Some(slot)))
        .unwrap_or(first)
        .id
}

fn navigate_queue(app: &mut App, key: &Key, forward: bool, tx: &mut Tx) -> bool {
    let q = &mut app.audio.broadcast;
    let groups: Vec<_> = graph_groups(&q.entries).collect();
    if groups.is_empty() {
        return false;
    }
    let state = &mut app.commands;
    let current = groups
        .iter()
        .position(|g| Some(g[0].id) == state.queue_card);
    if let Some(i) = current {
        let group = groups[i];
        let track = group.iter().position(|e| Some(e.id) == state.queue_track);
        if matches!(key, Key::Left | Key::Escape) && track.is_some() {
            state.queue_track = None;
            tx.scroll_into_view(format!("broadcast-tanda-{}", group[0].id));
            return true;
        }
        if !group[0].cortina && (*key == Key::Right || track.is_some()) {
            let entry = &group[step(track, group.len(), 1, forward)];
            state.queue_track = Some(entry.id);
            q.collapsed_tandas.remove(&group[0].id);
            tx.scroll_into_view(format!("broadcast-track-{}", entry.id));
            return true;
        }
    }
    let first = &groups[step(current, groups.len(), 1, forward)][0];
    state.queue_card = Some(first.id);
    state.queue_track = None;
    let head = row_head(&q.entries, first);
    tx.scroll_center_unless_visible_in_instant(broadcast_ui::LIST, format!("broadcast-row-{head}"));
    true
}

pub(super) fn queue_actions(app: &App) -> Vec<Action> {
    let q = &app.audio.broadcast;
    let Some(group) = graph_groups(&q.entries).find(|g| Some(g[0].id) == app.commands.queue_card)
    else {
        return vec![];
    };
    let first = &group[0];
    if first.cortina || app.commands.queue_track.is_some() {
        let id = app.commands.queue_track.unwrap_or(first.id);
        return if group
            .iter()
            .any(|e| e.id == id && !(e.slot.is_some() && e.played))
            && q.current() != Some(id)
        {
            vec![RemoveTrack]
        } else {
            vec![]
        };
    }
    let mut actions = Vec::new();
    let locked = first.active
        && first.slot.is_some()
        && q.entries
            .iter()
            .any(|e| e.slot == first.slot && (e.played || Some(e.id) == q.current()));
    if !locked && !group.iter().any(|e| Some(e.id) == q.current()) {
        actions.push(RemoveTanda);
    }
    actions.push(SaveTanda);
    actions
}

pub(super) fn queue_command(app: &mut App, action: Action) {
    let Some(id) = app.commands.queue_card else {
        return;
    };
    if !queue_actions(app).contains(&action) {
        return;
    }
    match action {
        RemoveTrack => {
            app.audio.broadcast.pending_removal =
                Some(Removal::Track(app.commands.queue_track.unwrap_or(id)))
        }
        RemoveTanda => app.audio.broadcast.pending_removal = Some(Removal::Tanda(id)),
        SaveTanda => broadcast_ui::graph::save_tanda(app, id),
        _ => {}
    }
}
