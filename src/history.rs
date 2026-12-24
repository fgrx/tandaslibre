//! Session history. Temporary triggers capture only rows touched by an edit,
//! including cascading deletes. Replay in statement order (reverse for undo):
//! position swaps rely on the same intermediate free slot in both directions.
use crate::{catalog::Settings, i18n::Language};
use rusqlite::{params, Connection, Result, Transaction, TransactionBehavior};
use std::{cell::RefCell, ops::Deref};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Action {
    CreateTanda,
    DeleteTanda,
    EditTanda,
    TandaTracks(i64),
    Transfer,
    TandaFolder,
    CreateList,
    DeleteList,
    EditList,
    ListFolder,
    Add,
    Remove,
    Move,
    QueueAdd,
    QueueRemove,
    QueueMove,
    QueueChoice,
    QueueCortina,
    QueueLoad,
    QueueClear,
}

impl Action {
    pub fn label(self, lang: Language) -> &'static str {
        use Action::*;
        match self {
            CreateTanda => lang.tr("Create tanda", "Création de la tanda", "Crear tanda"),
            DeleteTanda => lang.tr("Delete tanda", "Suppression de la tanda", "Eliminar tanda"),
            EditTanda => lang.tr("Edit tanda", "Modification de la tanda", "Editar tanda"),
            Transfer => lang.tr(
                "Move between tandas",
                "Déplacement entre tandas",
                "Mover entre tandas",
            ),
            TandaTracks(_) => lang.tr(
                "Edit tanda tracks",
                "Modification des morceaux de la tanda",
                "Editar temas de la tanda",
            ),
            TandaFolder => lang.tr(
                "Organize tandas",
                "Classement des tandas",
                "Organizar tandas",
            ),
            CreateList => lang.tr("Create playlist", "Création de la playlist", "Crear lista"),
            DeleteList => lang.tr(
                "Delete playlist",
                "Suppression de la playlist",
                "Eliminar lista",
            ),
            EditList => lang.tr(
                "Edit playlist",
                "Modification de la playlist",
                "Editar lista",
            ),
            ListFolder => lang.tr(
                "Organize playlists",
                "Classement des playlists",
                "Organizar listas",
            ),
            Add => lang.tr("Add tracks", "Ajout de morceaux", "Añadir temas"),
            Remove => lang.tr("Remove tracks", "Retrait de morceaux", "Quitar temas"),
            Move => lang.tr("Move tracks", "Déplacement de morceaux", "Mover temas"),
            QueueAdd => lang.tr(
                "Add to broadcast",
                "Ajout à la diffusion",
                "Añadir a la difusión",
            ),
            QueueRemove => lang.tr(
                "Remove from broadcast",
                "Retrait de la diffusion",
                "Quitar de la difusión",
            ),
            QueueMove => lang.tr(
                "Reorder broadcast",
                "Réorganisation de la diffusion",
                "Reordenar difusión",
            ),
            QueueChoice => lang.tr(
                "Edit broadcast choices",
                "Modification des choix de diffusion",
                "Editar opciones de difusión",
            ),
            QueueCortina => lang.tr("Change cortina", "Changement de cortina", "Cambiar cortina"),
            QueueLoad => lang.tr(
                "Load broadcast",
                "Chargement de la diffusion",
                "Cargar difusión",
            ),
            QueueClear => lang.tr(
                "Clear broadcast",
                "Vidage de la file de diffusion",
                "Vaciar difusión",
            ),
        }
    }
}

const TABLES: &[&str] = &[
    "tandas",
    "tanda_tracks",
    "tanda_tags",
    "tanda_folders",
    "tanda_folder_tandas",
    "playlists",
    "playlist_tracks",
    "playlist_folders",
    "playlist_folder_playlists",
];

struct Change {
    table: usize,
    id: i64,
    before: Option<String>,
    after: Option<String>,
}

struct Entry {
    action: Action,
    changes: Vec<Change>,
}

#[derive(Default)]
pub(crate) struct History {
    undo: Vec<Entry>,
    redo: Vec<Entry>,
}

pub(crate) struct Edit<'a> {
    tx: Transaction<'a>,
    history: &'a RefCell<History>,
    action: Action,
}

impl<'a> Deref for Edit<'a> {
    type Target = Transaction<'a>;
    fn deref(&self) -> &Self::Target {
        &self.tx
    }
}

fn columns(db: &Connection, table: &str) -> Result<Vec<String>> {
    // table_info omits generated columns. Playlist timestamps have their
    // own triggers and must not make unrelated playback invalidate an edit.
    db.prepare(
        "SELECT name FROM pragma_table_info(?1)
                WHERE ?1 != 'playlists' OR name != 'updated_at' ORDER BY cid",
    )?
    .query_map([table], |r| Ok(r.get::<_, String>(0)?.replace('"', "\"\"")))?
    .collect()
}

fn start(db: &Connection) -> Result<()> {
    if !db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_temp_master WHERE name='edit_log')",
        [],
        |r| r.get::<_, bool>(0),
    )? {
        db.execute_batch(
            "CREATE TEMP TABLE edit_log(kind INTEGER, id INTEGER, original TEXT, replacement TEXT);
                          CREATE TEMP TABLE recording(enabled INTEGER);",
        )?;
        for (i, table) in TABLES.iter().enumerate() {
            let names = columns(db, table)?;
            let values = |side: &str| {
                format!(
                    "json_array({})",
                    names
                        .iter()
                        .map(|n| {
                            if *table == "playlists" && n == "created_at" {
                                // The persistent AFTER INSERT trigger fills this in
                                // during the same statement, with the same timestamp.
                                format!("coalesce({side}.created_at, CURRENT_TIMESTAMP)")
                            } else {
                                format!("{side}.\"{n}\"")
                            }
                        })
                        .collect::<Vec<_>>()
                        .join(",")
                )
            };
            let old = values("old");
            let new = values("new");
            for (op, side, from, to) in [
                ("insert", "new", "NULL", new.as_str()),
                ("delete", "old", old.as_str(), "NULL"),
                ("update", "new", &old, &new),
            ] {
                db.execute_batch(&format!(
                    "CREATE TEMP TRIGGER log_{table}_{op} AFTER {op} ON main.{table}
                    WHEN EXISTS(SELECT 1 FROM recording) AND {from} IS NOT {to}
                    BEGIN INSERT INTO edit_log VALUES({i},{side}.rowid,{from},{to}); END;"
                ))?;
            }
        }
    }
    db.execute("INSERT INTO recording VALUES(1)", [])?;
    Ok(())
}

impl Settings {
    pub(crate) fn record(&self, action: Action) -> Result<Edit<'_>> {
        let tx = Transaction::new_unchecked(&self.db, TransactionBehavior::Immediate)?;
        start(&tx)?;
        Ok(Edit {
            tx,
            history: &self.history,
            action,
        })
    }

    pub(crate) fn recorded<T>(
        &self,
        action: Action,
        f: impl FnOnce(&Connection) -> Result<T>,
    ) -> Result<T> {
        let tx = self.record(action)?;
        let value = f(&tx)?;
        tx.commit()?;
        Ok(value)
    }
}

impl Edit<'_> {
    pub fn commit(self) -> Result<()> {
        let changes = self
            .tx
            .prepare("SELECT kind,id,original,replacement FROM edit_log ORDER BY rowid")?
            .query_map([], |r| {
                Ok(Change {
                    table: r.get(0)?,
                    id: r.get(1)?,
                    before: r.get(2)?,
                    after: r.get(3)?,
                })
            })?
            .collect::<Result<Vec<_>>>()?;
        self.tx
            .execute_batch("DELETE FROM recording; DELETE FROM edit_log;")?;
        self.tx.commit()?;
        if !changes.is_empty() {
            let mut history = self.history.borrow_mut();
            history.redo.clear();
            if history.undo.len() == 50 {
                history.undo.remove(0);
            }
            history.undo.push(Entry {
                action: self.action,
                changes,
            });
        }
        Ok(())
    }
}

impl History {
    fn stack(&mut self, redo: bool) -> &mut Vec<Entry> {
        if redo {
            &mut self.redo
        } else {
            &mut self.undo
        }
    }

    pub fn next(&self, redo: bool) -> Option<Action> {
        if redo { &self.redo } else { &self.undo }
            .last()
            .map(|e| e.action)
    }

    pub fn apply(
        &mut self,
        db: &Connection,
        redo: bool,
        current: Option<i64>,
    ) -> Result<Option<Action>> {
        let Some(entry) = self.stack(redo).last() else {
            return Ok(None);
        };
        let tx = Transaction::new_unchecked(db, TransactionBehavior::Immediate)?;
        start(&tx)?;
        let mut queries = std::collections::HashMap::new();
        let count = entry.changes.len();
        for index in 0..count {
            let change = &entry.changes[if redo { index } else { count - 1 - index }];
            let table = TABLES[change.table];
            if table == "playlist_tracks" && current == Some(change.id) {
                return Err(rusqlite::Error::InvalidQuery);
            }
            let (from, to) = if redo {
                (&change.before, &change.after)
            } else {
                (&change.after, &change.before)
            };
            let sql = match queries.entry((table, from.is_some(), to.is_some())) {
                std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
                std::collections::hash_map::Entry::Vacant(e) => {
                    let names = columns(&tx, table)?;
                    let fields = names
                        .iter()
                        .map(|n| format!("\"{n}\""))
                        .collect::<Vec<_>>()
                        .join(",");
                    let values = (0..names.len())
                        .map(|i| format!("json_extract(?3,'$[{i}]')"))
                        .collect::<Vec<_>>()
                        .join(",");
                    let check = format!("WHERE rowid=?1 AND json_array({fields})=?2");
                    e.insert(if from.is_none() {
                        format!("INSERT INTO {table}(rowid,{fields}) VALUES(?1,{values})")
                    } else if to.is_none() {
                        format!("DELETE FROM {table} {check}")
                    } else {
                        format!("UPDATE {table} SET ({fields})=({values}) {check}")
                    })
                }
            };
            let mut stmt = tx.prepare_cached(sql)?;
            let changed = if to.is_none() {
                stmt.execute(params![change.id, from])?
            } else {
                stmt.execute(params![change.id, from, to])?
            };
            if changed != 1 {
                return Err(rusqlite::Error::QueryReturnedNoRows);
            }
        }
        // An unexpected cascade means something else now depends on a row.
        if tx.execute("DELETE FROM edit_log", [])? != count {
            return Err(rusqlite::Error::InvalidQuery);
        }
        tx.execute("DELETE FROM recording", [])?;
        tx.commit()?;
        let entry = self.stack(redo).pop().unwrap();
        let action = entry.action;
        self.stack(!redo).push(entry);
        Ok(Some(action))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{broadcast, catalog, playlists::Edit};
    use std::path::Path;

    fn setup() -> (tempfile::TempDir, Settings) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history.sqlite");
        catalog::seed_user_tracks(&path, &[1, 2, 3]).unwrap();
        (dir, catalog::open(&path).unwrap().1)
    }

    fn apply(s: &Settings, redo: bool) -> Option<Action> {
        s.history.borrow_mut().apply(&s.db, redo, None).unwrap()
    }

    #[test]
    fn playlist_order_deletion_and_branching() {
        let (_dir, mut s) = setup();
        s.db.execute(
            "UPDATE tracks SET is_local=1, is_cortina=1 WHERE id IN (1,2,3)",
            [],
        )
        .unwrap();
        let (_, id, _) = s
            .edit_playlists(Edit::CreatePlaylist {
                name: "Cortinas",
                description: None,
                icon: None,
                tracks: &[],
                is_cortina: true,
                folder: None,
            })
            .unwrap();
        let playlist = id.unwrap();
        let (lists, _, _) = s
            .edit_playlists(Edit::AddTracks {
                playlist,
                tracks: &[1, 2, 3],
            })
            .unwrap();
        let original = &lists
            .items
            .iter()
            .find(|p| p.id == playlist)
            .unwrap()
            .tracks;
        s.edit_playlists(Edit::MoveTracks {
            playlist,
            ids: &[original[0].id].into(),
            anchor: original[2].id,
            after: true,
        })
        .unwrap();
        s.edit_playlists(Edit::DeletePlaylist(playlist)).unwrap();
        assert_eq!(apply(&s, false), Some(Action::DeleteList));
        assert_eq!(apply(&s, false), Some(Action::Move));
        assert_eq!(
            s.playlists()
                .unwrap()
                .items
                .iter()
                .find(|p| p.id == playlist)
                .unwrap()
                .tracks,
            *original
        );
        assert_eq!(apply(&s, true), Some(Action::Move));
        assert_eq!(apply(&s, true), Some(Action::DeleteList));
        for _ in 0..4 {
            apply(&s, false).unwrap();
        }
        assert_eq!(apply(&s, false), None);
        assert_eq!(apply(&s, true), Some(Action::CreateList));
        s.edit_playlists(Edit::AddTracks {
            playlist,
            tracks: &[3],
        })
        .unwrap();
        assert_eq!(apply(&s, true), None);
    }

    #[test]
    fn queue_batch_is_atomic_and_protects_the_current_track() {
        let (_dir, s) = setup();
        let mut queue = broadcast::Broadcast::default();
        queue
            .add_tanda(
                &s,
                &[(1, Path::new("/a.wav")), (2, Path::new("/b.wav"))],
                Some([1, 2, 3]),
            )
            .unwrap();
        let first = queue.entries[0].id;
        assert!(s
            .history
            .borrow_mut()
            .apply(&s.db, false, Some(first))
            .is_err());
        assert_eq!(broadcast::read_entries(&s.db).unwrap().len(), 2);
        assert_eq!(apply(&s, false), Some(Action::QueueAdd));
        assert!(broadcast::read_entries(&s.db).unwrap().is_empty());
        assert_eq!(apply(&s, true), Some(Action::QueueAdd));
        let entries = broadcast::read_entries(&s.db).unwrap();
        assert_eq!(entries[0].id, first);
        assert_eq!(entries[1].equalizer, Some([1, 2, 3]));
        assert!(s
            .db
            .query_row(
                "SELECT broadcast_tanda_start FROM playlist_tracks WHERE rowid=?1",
                [first],
                |r| r.get::<_, bool>(0)
            )
            .unwrap());
    }

    #[test]
    fn reorganize_and_clear_queue_without_rewinding_playback() {
        use broadcast::{Broadcast, Edit, Removal};
        let (_dir, mut s) = setup();
        let mut queue = Broadcast::default();
        queue
            .add_tracks(
                &s,
                &[
                    (1, Path::new("/a.wav")),
                    (2, Path::new("/b.wav")),
                    (3, Path::new("/c.wav")),
                ],
            )
            .unwrap();
        let ids = queue.entries.iter().map(|e| e.id).collect::<Vec<_>>();
        let order = || {
            broadcast::read_entries(&s.db)
                .unwrap()
                .iter()
                .map(|e| e.track)
                .collect::<Vec<_>>()
        };
        assert_eq!(order(), [1, 2, 3]);
        assert!(queue.edit(
            &mut s,
            Edit::Move {
                ids: &[ids[2]].into(),
                anchor: ids[1],
                after: false,
                whole_tanda: false
            }
        ));
        s.db.execute(
            "UPDATE playlist_tracks SET broadcast_played=1 WHERE rowid=?1",
            [ids[0]],
        )
        .unwrap();
        assert_eq!(apply(&s, false), Some(Action::QueueMove));
        queue.refresh(&s);
        assert!(queue.entries[0].played);
        assert_eq!(queue.entries[1].track, 2);
        assert_eq!(apply(&s, true), Some(Action::QueueMove));
        queue.refresh(&s);
        assert_eq!(queue.entries[1].track, 3);
        assert!(queue.edit(&mut s, Edit::Remove(Removal::All)));
        assert_eq!(apply(&s, false), Some(Action::QueueClear));
        queue.refresh(&s);
        assert!(queue.entries[0].played);
        assert_eq!(queue.entries[1].track, 3);
        assert_eq!(apply(&s, true), Some(Action::QueueClear));
        assert!(broadcast::read_entries(&s.db).unwrap().is_empty());
    }

    #[test]
    fn history_limits_and_failed_transactions() {
        let (_dir, s) = setup();
        for i in 0..51 {
            s.recorded(Action::TandaFolder, |db| {
                db.execute(
                    "INSERT INTO tanda_folders(name) VALUES (?1)",
                    [i.to_string()],
                )
            })
            .unwrap();
        }
        assert!(s
            .recorded(Action::TandaFolder, |db| db
                .execute("INSERT INTO tanda_folders(name) VALUES (NULL)", []))
            .is_err());
        for _ in 0..50 {
            apply(&s, false).unwrap();
        }
        assert_eq!(apply(&s, false), None);
        assert_eq!(
            s.db.query_row("SELECT count(*) FROM tanda_folders", [], |r| r
                .get::<_, usize>(0))
                .unwrap(),
            1
        );
    }
}
