use super::{graph_tandas, read_entries, Entry, Settings};
use crate::playlists;
use rusqlite::{params, Result, Transaction, TransactionBehavior};
use std::collections::HashSet;

pub(super) fn choose(settings: &mut Settings, first: i64, current: Option<i64>) -> Result<bool> {
    let tx = settings
        .db
        .transaction_with_behavior(TransactionBehavior::Immediate)?;
    let entries = read_entries(&tx)?;
    let Some(group) = graph_tandas(&entries).find(|g| g[0].id == first) else {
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
    let Some(group) = graph_tandas(&entries).find(|g| g[0].id == target) else {
        return Ok(false);
    };
    let previous = group[0].slot;
    let branches: Vec<_> = graph_tandas(&entries)
        .filter(|g| g[0].id == target || (previous.is_some() && g[0].slot == previous))
        .collect();
    let valid = |e: &Entry| !e.played && Some(e.id) != current && !e.cortina;
    if branches.len() >= 3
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
        update.execute(params![e.id, slot, e.active, i == 0])?;
    }
    for (i, e) in entries.iter().filter(|e| ids.contains(&e.id)).enumerate() {
        update.execute(params![e.id, slot, false, i == 0])?;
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

// Removing or moving a branch may leave a single tanda or remove the selected one.
pub(super) fn repair(tx: &Transaction<'_>, before: &[Entry]) -> Result<()> {
    let slots: HashSet<_> = before.iter().filter_map(|e| e.slot).collect();
    if slots.is_empty() {
        return Ok(());
    }
    let entries = read_entries(tx)?;
    for slot in slots {
        let groups: Vec<_> = graph_tandas(&entries)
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
