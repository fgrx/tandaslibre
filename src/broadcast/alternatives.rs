use super::{graph_groups, graph_tandas, read_entries, Entry, Settings};
use crate::playlists;
use rusqlite::{params, Result, Transaction, TransactionBehavior};
use std::collections::HashSet;

#[test]
fn broadcast_folds_all_choices_only_after_the_selected_tanda_finishes() {
    use super::{Broadcast, Edit, Transport};
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("fold.sqlite");
    crate::catalog::seed_user_tracks(&db, &[]).unwrap();
    let (_, mut settings) = crate::catalog::open(&db).unwrap();
    settings
        .db
        .execute(
            "UPDATE builtin_tracks SET is_cortina=0 WHERE id BETWEEN 1 AND 5",
            [],
        )
        .unwrap();
    let path = dir.path().join("track.wav");
    let mut queue = Broadcast::default();
    queue.add_tanda(&settings, &[(1, &path)], None).unwrap();
    queue
        .add_tanda(&settings, &[(2, &path), (3, &path)], None)
        .unwrap();
    queue.add_tanda(&settings, &[(4, &path)], None).unwrap();
    queue.add_tanda(&settings, &[(5, &path)], None).unwrap();
    let [a, b, last, c, next] = std::array::from_fn(|i| queue.entries[i].id);
    for ids in [HashSet::from([b, last]), HashSet::from([c])] {
        assert!(queue.edit(
            &mut settings,
            Edit::Alternative {
                ids: &ids,
                target: a
            }
        ));
    }
    assert!(queue.edit(&mut settings, Edit::Choose(b)));
    queue.transport = Transport::Preparing(b);
    assert!(queue.complete_current(&settings));
    assert!(queue.collapsed_tandas.is_empty());
    queue.transport = Transport::Preparing(last);
    assert!(queue.complete_current(&settings));
    assert_eq!(queue.collapsed_tandas, HashSet::from([a, b, c]));
    let mut reopened = Broadcast::default();
    reopened.load(&settings);
    assert_eq!(reopened.collapsed_tandas, queue.collapsed_tandas);
    assert!(reopened
        .entries
        .iter()
        .filter(|e| !e.active)
        .all(|e| !e.played));
    reopened.collapsed_tandas.remove(&a);
    reopened.transport = Transport::Preparing(next);
    assert!(reopened.complete_current(&settings));
    assert!(!reopened.collapsed_tandas.contains(&a));
}

pub(super) fn choose(settings: &mut Settings, first: i64, current: Option<i64>) -> Result<bool> {
    let tx = settings
        .db
        .transaction_with_behavior(TransactionBehavior::Immediate)?;
    let entries = read_entries(&tx)?;
    let Some(group) = graph_groups(&entries).find(|g| g[0].id == first) else {
        return Ok(false);
    };
    let Some(slot) = group[0].slot else {
        return Ok(false);
    };
    if entries
        .iter()
        .any(|e| e.slot == Some(slot) && (e.played || Some(e.id) == current))
    {
        return Ok(false);
    }
    let mut update = tx.prepare("UPDATE playlist_tracks SET broadcast_active=?2 WHERE rowid=?1")?;
    for e in entries.iter().filter(|e| e.slot == Some(slot)) {
        update.execute(params![e.id, group.iter().any(|item| item.id == e.id)])?;
    }
    drop(update);
    tx.commit()?;
    Ok(true)
}

pub(super) fn add(
    settings: &mut Settings,
    ids: &HashSet<i64>,
    target: i64,
    current: Option<i64>,
) -> Result<bool> {
    let tx = settings
        .db
        .transaction_with_behavior(TransactionBehavior::Immediate)?;
    if !attach(&tx, ids, target, current)? {
        return Ok(false);
    }
    tx.commit()?;
    Ok(true)
}

pub(super) fn attach(
    tx: &Transaction<'_>,
    ids: &HashSet<i64>,
    target: i64,
    current: Option<i64>,
) -> Result<bool> {
    let entries = read_entries(tx)?;
    let Some(group) = graph_groups(&entries).find(|g| g[0].id == target) else {
        return Ok(false);
    };
    let previous = group[0].slot;
    let branches: Vec<_> = graph_groups(&entries)
        .filter(|g| g[0].id == target || (previous.is_some() && g[0].slot == previous))
        .collect();
    let cortina = group[0].cortina;
    let valid = |e: &Entry| !e.played && Some(e.id) != current && e.cortina == cortina;
    if branches.len() >= 3
        || (cortina && ids.len() != 1)
        || ids.is_empty()
        || branches
            .iter()
            .flat_map(|g| g.iter())
            .any(|e| !valid(e) || ids.contains(&e.id))
        || entries
            .iter()
            .filter(|e| ids.contains(&e.id) && valid(e))
            .count()
            != ids.len()
    {
        return Ok(false);
    }
    let slot =
        previous.unwrap_or_else(|| entries.iter().filter_map(|e| e.slot).max().unwrap_or(0) + 1);
    let playlist = tx.query_row(
        "SELECT playlist_id FROM playlist_tracks WHERE rowid=?1",
        [target],
        |r| r.get(0),
    )?;
    let last = branches.last().unwrap().last().unwrap().id;
    playlists::move_tracks(tx, playlist, ids, last, true, None)?;
    let mut update = tx.prepare(
        "UPDATE playlist_tracks SET broadcast_slot=?2, broadcast_active=?3, broadcast_tanda_start=?4 WHERE rowid=?1"
    )?;
    for (i, e) in group.iter().enumerate() {
        update.execute(params![e.id, slot, e.active, !cortina && i == 0])?;
    }
    for (i, e) in entries.iter().filter(|e| ids.contains(&e.id)).enumerate() {
        update.execute(params![e.id, slot, false, !cortina && i == 0])?;
    }
    // Keep the remaining tracks of a partially dragged tanda together.
    for source in graph_tandas(&entries).filter(|g| ids.contains(&g[0].id)) {
        if let Some(head) = source.iter().find(|e| !ids.contains(&e.id)) {
            tx.execute(
                "UPDATE playlist_tracks SET broadcast_tanda_start=1 WHERE rowid=?1",
                [head.id],
            )?;
        }
    }
    repair(tx, &entries)?;
    Ok(true)
}

// Removing or moving a branch may leave a single choice or remove the selected one.
pub(super) fn repair(tx: &Transaction<'_>, before: &[Entry]) -> Result<()> {
    let slots: HashSet<_> = before.iter().filter_map(|e| e.slot).collect();
    if slots.is_empty() {
        return Ok(());
    }
    let entries = read_entries(tx)?;
    for slot in slots {
        let groups: Vec<_> = graph_groups(&entries)
            .filter(|g| g[0].slot == Some(slot))
            .collect();
        let Some(first) = groups.first() else {
            continue;
        };
        if groups.iter().all(|g| !g[0].active) {
            for entry in *first {
                tx.execute(
                    "UPDATE playlist_tracks SET broadcast_active=1 WHERE rowid=?1",
                    [entry.id],
                )?;
            }
        }
        if groups.len() == 1 {
            for entry in *first {
                tx.execute(
                    "UPDATE playlist_tracks SET broadcast_slot=NULL WHERE rowid=?1",
                    [entry.id],
                )?;
            }
        }
    }
    Ok(())
}
