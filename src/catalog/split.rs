use rusqlite::{Connection, TransactionBehavior};

pub(super) fn migrate(db: &mut Connection) -> rusqlite::Result<()> {
    // SQLite requires foreign keys to be disabled outside the transaction when
    // rebuilding a referenced table. Validate all links before committing.
    let enabled: bool = db.pragma_query_value(None, "foreign_keys", |r| r.get(0))?;
    // Some SQLite distributions still default to the pre-3.26 rename rules.
    db.pragma_update(None, "legacy_alter_table", false)?;
    db.pragma_update(None, "foreign_keys", false)?;
    let result = rebuild(db);
    db.pragma_update(None, "foreign_keys", enabled)?;
    result
}

fn rebuild(db: &mut Connection) -> rusqlite::Result<()> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if tx.table_exists(None, "builtin_tracks")? {
        return Ok(());
    }

    // RENAME redirects the existing credits, tags, tandas and playlists to
    // the common identity table without rewriting any of their rows.
    tx.execute_batch(
        "DROP TRIGGER IF EXISTS cortina_playlist_track_insert;
         DROP TRIGGER IF EXISTS cortina_playlist_track_update;
         DROP TRIGGER IF EXISTS cortina_playlist_type_update;
         ALTER TABLE tracks RENAME TO track_ids;
         CREATE TEMP TABLE old_tracks AS SELECT * FROM track_ids;
         DROP TABLE track_ids;
         CREATE TABLE track_ids (id INTEGER PRIMARY KEY) STRICT;",
    )?;
    for (table, allocation, personal) in [("tracks", "AUTOINCREMENT", 1), ("builtin_tracks", "", 0)]
    {
        tx.execute_batch(&format!(
            include_str!("track_table.sql"),
            table = table,
            allocation = allocation
        ))?;
        // Historical migrations added columns in different orders.
        let columns: String = tx.query_row(
            "SELECT group_concat(name) FROM pragma_table_info(?1)",
            [table],
            |row| row.get(0),
        )?;
        tx.execute(
            &format!("INSERT INTO {table} ({columns}) SELECT {columns} FROM old_tracks WHERE is_user_track = ?1"),
            [personal],
        )?;
        tx.execute_batch(&format!(
            "CREATE TRIGGER {table}_set_added_at AFTER INSERT ON {table}
             WHEN NEW.added_at IS NULL BEGIN
                 UPDATE {table} SET added_at = CURRENT_TIMESTAMP WHERE id = NEW.id;
             END;"
        ))?;
    }
    if tx
        .prepare("SELECT id FROM old_tracks EXCEPT SELECT id FROM track_ids")?
        .exists([])?
    {
        return Err(rusqlite::Error::InvalidQuery);
    }
    tx.execute_batch(
        "DROP TABLE temp.old_tracks;
         UPDATE sqlite_sequence SET seq = max(seq, (SELECT coalesce(max(id), 0) FROM track_ids))
         WHERE name = 'tracks';
         CREATE INDEX tracks_restored_path ON tracks(restored_file_path) WHERE restored_file_path IS NOT NULL;
         CREATE VIEW all_tracks AS
            SELECT *, 1 AS is_user_track FROM tracks
            UNION ALL SELECT *, 0 AS is_user_track FROM builtin_tracks;",
    )?;
    tx.execute_batch(&format!(
        include_str!("../playlist_cortina_checks.sql"),
        table = "all_tracks"
    ))?;
    if tx.prepare("PRAGMA foreign_key_check")?.exists([])? {
        return Err(rusqlite::Error::InvalidQuery);
    }
    tx.commit()
}
