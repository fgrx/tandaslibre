use crate::{
    audio, broadcast,
    catalog::{self, Settings, Track},
    i18n::Language,
    library::{self, FileBpm, FileCredits, TrackWriter},
    playlist_import::{Import, TrackReference},
};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use std::{
    collections::{HashMap, HashSet},
    error::Error,
    fs, io,
    path::{Path, PathBuf},
};

pub(crate) struct Playlist {
    pub id: i64,
    pub name: String,
    pub description: Option<String>,
    pub icon: Option<String>,
    pub is_cortina: bool,
    pub folders: Vec<i64>,
    pub tracks: Vec<PlaylistTrack>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct PlaylistTrack {
    pub id: i64,
    pub track: i64,
    pub position: i64,
}

pub(crate) struct Folder {
    pub id: i64,
    pub name: String,
    pub is_cortina: bool,
    pub parent: Option<i64>,
}

#[derive(Default)]
pub(crate) struct Playlists {
    pub items: Vec<Playlist>,
    pub folders: Vec<Folder>,
}

pub(crate) struct ImportedPlaylists {
    pub playlists: Playlists,
    pub tracks: Vec<Track>,
    pub imported: Vec<(i64, usize)>, // playlist ID and number of skipped entries
    pub missing_files: Vec<String>,
}

#[derive(Clone, Copy)]
pub(crate) enum Edit<'a> {
    CreatePlaylist {
        name: &'a str,
        description: Option<&'a str>,
        icon: Option<&'a str>,
        tracks: &'a [i64],
        is_cortina: bool,
        folder: Option<i64>,
    },
    UpdatePlaylist {
        playlist: i64,
        name: &'a str,
        description: Option<&'a str>,
        icon: Option<&'a str>,
        folder: Option<FolderEdit<'a>>,
    },
    CreateFolder {
        name: &'a str,
        is_cortina: bool,
        parent: Option<i64>,
    },
    RenameFolder {
        folder: i64,
        name: &'a str,
    },
    DeleteFolder(i64),
    Move {
        playlist: i64,
        from: Option<i64>,
        to: Destination,
    },
    AddTracks {
        playlist: i64,
        tracks: &'a [i64],
    },
    MoveTracks {
        playlist: i64,
        ids: &'a HashSet<i64>,
        anchor: i64,
        after: bool,
    },
    DeletePlaylist(i64),
    RemoveTracks {
        playlist: i64,
        entries: &'a [PlaylistTrack],
    },
}

#[derive(Clone, Copy)]
pub(crate) enum FolderEdit<'a> {
    Root,
    Existing(i64),
    Create(&'a str),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Destination {
    pub folder: Option<i64>,
    pub beside: Option<(i64, bool)>, // (playlist, insert after)
}

fn broadcast_playlist_entries(entries: &[broadcast::Entry]) -> impl Iterator<Item = &broadcast::Entry> {
    entries.iter().filter(|entry| entry.played || entry.active)
}

pub(crate) fn export_broadcast(
    entries: &[broadcast::Entry],
    lang: Language,
) -> Result<(String, String), Box<dyn Error>> {
    let name = lang.tr("Broadcast", "Diffusion", "Difusión");
    let mut contents = format!("#EXTM3U\n#PLAYLIST:{name}\n");
    for entry in broadcast_playlist_entries(entries) {
        let file = entry.path.as_deref().and_then(Path::to_str);
        append_m3u_track(&mut contents, file, entry.title(lang), lang)?;
    }
    Ok((name.to_owned(), contents))
}

fn append_m3u_track(
    contents: &mut String,
    file: Option<&str>,
    title: &str,
    lang: Language,
) -> Result<(), Box<dyn Error>> {
    let Some(file) = file.filter(|file| !file.trim().is_empty()) else {
        let message = lang.tr(
            "No file is associated with this track",
            "Aucun fichier associé à ce morceau",
            "No hay un archivo asociado a este tema",
        );
        return Err(format!("{message} : {title}").into());
    };
    if file.contains(['\r', '\n']) || file.trim() != file || file.starts_with('#') {
        let url = url::Url::from_file_path(file)
            .map_err(|_| rusqlite::Error::InvalidPath(file.into()))?;
        contents.push_str(url.as_str());
    } else {
        contents.push_str(file);
    }
    contents.push('\n');
    Ok(())
}

fn links(db: &Connection, sql: &str) -> rusqlite::Result<HashMap<i64, Vec<i64>>> {
    let mut groups = HashMap::<_, Vec<_>>::new();
    let mut statement = db.prepare(sql)?;
    for row in statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))? {
        let (playlist, id) = row?;
        groups.entry(playlist).or_default().push(id);
    }
    Ok(groups)
}

impl Playlists {
    fn read(db: &Connection) -> rusqlite::Result<Self> {
        let mut memberships = links(
            db,
            "SELECT pf.playlist_id, pf.folder_id FROM playlist_folder_playlists pf
             JOIN playlists p ON p.id = pf.playlist_id WHERE p.is_system = 0 ORDER BY pf.folder_id",
        )?;
        let mut tracks = HashMap::<_, Vec<_>>::new();
        let mut query = db.prepare(
            "SELECT pt.playlist_id, pt.track_id, pt.position, pt.rowid FROM playlist_tracks pt
             JOIN playlists p ON p.id = pt.playlist_id WHERE p.is_system = 0
             ORDER BY pt.playlist_id, pt.position",
        )?;
        for row in query.query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                PlaylistTrack {
                    track: row.get(1)?,
                    position: row.get(2)?,
                    id: row.get(3)?,
                },
            ))
        })? {
            let (playlist, entry) = row?;
            tracks.entry(playlist).or_default().push(entry);
        }
        let items = db
            .prepare(
                "SELECT id, name, description, is_cortina, icon FROM playlists WHERE is_system = 0
                 ORDER BY coalesce(sort_position, id), id",
            )?
            .query_map([], |row| {
                let id = row.get(0)?;
                Ok(Playlist {
                    id,
                    name: row.get(1)?,
                    description: row.get(2)?,
                    is_cortina: row.get(3)?,
                    icon: row.get(4)?,
                    folders: memberships.remove(&id).unwrap_or_default(),
                    tracks: tracks.remove(&id).unwrap_or_default(),
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        let folders = db
            .prepare(
                "SELECT id, name, is_cortina, parent_id FROM playlist_folders
                 ORDER BY name COLLATE NOCASE, id",
            )?
            .query_map([], |row| {
                Ok(Folder {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    is_cortina: row.get(2)?,
                    parent: row.get(3)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(Self { items, folders })
    }
}

pub(crate) fn migrate_folder_types(tx: &rusqlite::Transaction<'_>) -> rusqlite::Result<()> {
    tx.execute(
        "ALTER TABLE playlist_folders ADD COLUMN is_cortina INTEGER NOT NULL DEFAULT 0
         CHECK (is_cortina IN (0, 1))",
        [],
    )?;
    let folders = tx
        .prepare(
            "SELECT f.id, f.name, min(p.is_cortina)
             FROM playlist_folders f
             JOIN playlist_folder_playlists pf ON pf.folder_id = f.id
             JOIN playlists p ON p.id = pf.playlist_id
             GROUP BY f.id HAVING max(p.is_cortina) = 1",
        )?
        .query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, bool>(2)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (id, name, cortinas_only) in folders {
        if cortinas_only {
            tx.execute("UPDATE playlist_folders SET is_cortina = 1 WHERE id = ?1", [id])?;
        } else {
            let copy: i64 = tx.query_row(
                "INSERT INTO playlist_folders (name, is_cortina) VALUES (?1, 1) RETURNING id",
                [&name],
                |row| row.get(0),
            )?;
            tx.execute(
                "UPDATE playlist_folder_playlists SET folder_id = ?2 WHERE folder_id = ?1
                 AND playlist_id IN (SELECT id FROM playlists WHERE is_cortina = 1)",
                params![id, copy],
            )?;
        }
    }
    tx.execute_batch(include_str!("playlist_folder_types.sql"))
}

fn move_playlist(
    db: &Connection,
    playlist: i64,
    from: Option<i64>,
    to: Destination,
) -> rusqlite::Result<bool> {
    let memberships = links(
        db,
        "SELECT pf.playlist_id, pf.folder_id FROM playlist_folder_playlists pf
         JOIN playlists p ON p.id = pf.playlist_id WHERE p.is_system = 0",
    )?;
    let mut order = db
        .prepare(
            "SELECT id FROM playlists WHERE is_system = 0 ORDER BY coalesce(sort_position, id), id",
        )?
        .query_map([], |row| row.get::<_, i64>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let in_folder = |id, folder: Option<i64>| {
        let folders = memberships.get(&id).map_or(&[][..], Vec::as_slice);
        folder.map_or(folders.is_empty(), |folder| folders.contains(&folder))
    };
    let Some(current) = order.iter().position(|&id| id == playlist) else {
        return Ok(false);
    };
    if !in_folder(playlist, from) {
        return Ok(false);
    }
    order.remove(current);
    let index = if let Some((anchor, after)) = to.beside {
        let Some(index) = order
            .iter()
            .position(|&id| id == anchor && in_folder(id, to.folder))
        else {
            return Ok(false);
        };
        index + usize::from(after)
    } else {
        order
            .iter()
            .rposition(|&id| in_folder(id, to.folder))
            .map_or(order.len(), |i| i + 1)
    };
    if to.folder != from {
        set_playlist_folder(db, playlist, to.folder)?;
    }
    if current != index {
        order.insert(index, playlist);
        let mut write = db.prepare("UPDATE playlists SET sort_position = ?1 WHERE id = ?2")?;
        for (position, id) in order.into_iter().enumerate() {
            write.execute(params![position as i64 + 1, id])?;
        }
    }
    Ok(to.folder != from || current != index)
}

fn set_playlist_folder(
    db: &Connection,
    playlist: i64,
    folder: Option<i64>,
) -> rusqlite::Result<()> {
    db.execute(
        "DELETE FROM playlist_folder_playlists WHERE playlist_id = ?1",
        [playlist],
    )?;
    if let Some(folder) = folder {
        db.execute(
            "INSERT INTO playlist_folder_playlists (folder_id, playlist_id) VALUES (?1, ?2)",
            [folder, playlist],
        )?;
    }
    Ok(())
}

fn create_folder(
    db: &Connection,
    name: &str,
    is_cortina: bool,
    parent: Option<i64>,
) -> rusqlite::Result<i64> {
    db.query_row(
        "INSERT INTO playlist_folders (name, is_cortina, parent_id)
         SELECT ?1, ?2, ?3 WHERE ?3 IS NULL OR EXISTS (
             SELECT 1 FROM playlist_folders WHERE id = ?3 AND is_cortina = ?2
         ) RETURNING id",
        params![name, is_cortina, parent],
        |row| row.get(0),
    )
}

fn import_folder_path(
    db: &Connection,
    folders: &[String],
    is_cortina: bool,
) -> rusqlite::Result<Option<i64>> {
    let mut parent = None;
    for name in folders {
        let existing = db
            .prepare_cached(
                "SELECT id FROM playlist_folders
                 WHERE parent_id IS ?1 AND name = ?2 AND is_cortina = ?3
                 ORDER BY id LIMIT 1",
            )?
            .query_row(params![parent, name, is_cortina], |row| row.get::<_, i64>(0))
            .optional()?;
        let id = match existing {
            Some(id) => id,
            None => create_folder(db, name, is_cortina, parent)?,
        };
        parent = Some(id);
    }
    Ok(parent)
}

fn add_track(db: &Connection, playlist: i64, track: i64) -> rusqlite::Result<usize> {
    db.execute(
        "INSERT INTO playlist_tracks (playlist_id, track_id, position)
         SELECT p.id, t.id, coalesce((
             SELECT max(position) FROM playlist_tracks WHERE playlist_id = p.id
         ), 0) + 1
         FROM playlists p CROSS JOIN tracks t
         WHERE p.id = ?1 AND p.is_system = 0 AND t.id = ?2
             AND t.is_local = 1
             AND NOT EXISTS (
                 SELECT 1 FROM playlist_tracks WHERE playlist_id = p.id AND track_id = t.id
             )",
        params![playlist, track],
    )
}

pub(crate) fn move_tracks(
    tx: &rusqlite::Transaction<'_>,
    playlist: i64,
    ids: &HashSet<i64>,
    anchor: i64,
    after: bool,
    excluded: Option<i64>,
) -> rusqlite::Result<bool> {
    let mut slots = tx
        .prepare(
            "SELECT rowid, position FROM playlist_tracks
             WHERE playlist_id = ?1 ORDER BY position",
        )?
        .query_map([playlist], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    // Find a free position before excluding a slot that must stay untouched.
    let spare = slots
        .iter()
        .zip(1..)
        .find_map(|(&(_, position), expected)| (position != expected).then_some(expected))
        .unwrap_or(slots.len() as i64 + 1);
    slots.retain(|(id, _)| Some(*id) != excluded);
    let (group, mut order): (Vec<_>, Vec<_>) =
        (0..slots.len()).partition(|&index| ids.contains(&slots[index].0));
    if group.is_empty() || group.len() != ids.len() {
        return Ok(false);
    }
    let Some(index) = order.iter().position(|&index| slots[index].0 == anchor) else {
        return Ok(false);
    };
    let insert = index + usize::from(after);
    order.splice(insert..insert, group);
    let changed = order.iter().copied().ne(0..order.len());

    // Walk each cycle of the permutation, using one free position to avoid duplicate slots.
    let mut write = tx.prepare("UPDATE playlist_tracks SET position = ?2 WHERE rowid = ?1")?;
    for start in 0..order.len() {
        if order[start] == start {
            continue;
        }
        write.execute(params![slots[start].0, spare])?;
        let mut hole = start;
        loop {
            let source = std::mem::replace(&mut order[hole], hole);
            write.execute(params![slots[source].0, slots[hole].1])?;
            if source == start {
                break;
            }
            hole = source;
        }
    }
    Ok(changed)
}

fn create_playlist(
    db: &Connection,
    name: &str,
    description: Option<&str>,
    icon: Option<&str>,
    is_cortina: bool,
) -> rusqlite::Result<i64> {
    db.execute(
        "INSERT INTO playlists (name, description, icon, is_cortina, sort_position)
         SELECT ?1, ?2, ?3, ?4, coalesce(max(coalesce(sort_position, id)), 0) + 1
         FROM playlists WHERE is_system = 0",
        params![name, description, icon, is_cortina],
    )?;
    Ok(db.last_insert_rowid())
}

pub(crate) enum ImportTarget<'a> {
    Existing(i64),
    New(&'a str),
}

pub(crate) fn import_choices(
    db: &Connection,
    is_cortina: bool,
) -> rusqlite::Result<Vec<(i64, String)>> {
    library::named_ids(
        db,
        "SELECT id, name FROM playlists WHERE is_system = 0 AND is_cortina = ?1
         ORDER BY name COLLATE NOCASE, id",
        [is_cortina],
    )
}

pub(crate) fn add_imported_tracks(
    db: &rusqlite::Transaction<'_>,
    target: ImportTarget<'_>,
    is_cortina: bool,
    tracks: &[i64],
    insertion: Option<(i64, bool)>,
) -> rusqlite::Result<i64> {
    let playlist = match target {
        ImportTarget::Existing(id) => db.query_row(
            "SELECT id FROM playlists WHERE id = ?1 AND is_system = 0 AND is_cortina = ?2",
            params![id, is_cortina],
            |row| row.get(0),
        )?,
        ImportTarget::New(name) => create_playlist(db, name, None, None, is_cortina)?,
    };
    let mut inserted = HashSet::new();
    for &track in tracks {
        if add_track(db, playlist, track)? > 0 && insertion.is_some() {
            inserted.insert(db.last_insert_rowid());
        }
    }
    if let Some((anchor, after)) = insertion.filter(|_| !inserted.is_empty()) {
        let valid = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM playlist_tracks WHERE playlist_id = ?1 AND rowid = ?2)",
            params![playlist, anchor], |row| row.get::<_, bool>(0),
        )?;
        if !valid || inserted.contains(&anchor) {
            return Err(rusqlite::Error::QueryReturnedNoRows);
        }
        move_tracks(db, playlist, &inserted, anchor, after, None)?;
    }
    Ok(playlist)
}

fn classify_cortina_playlist(db: &Connection, playlist: i64) -> rusqlite::Result<bool> {
    let updated = db.execute(
        "UPDATE playlists SET is_cortina = 1 WHERE id = ?1
         AND EXISTS (SELECT 1 FROM playlist_tracks WHERE playlist_id = ?1)
         AND NOT EXISTS (
             SELECT 1 FROM playlist_tracks pt JOIN all_tracks t ON t.id = pt.track_id
             WHERE pt.playlist_id = ?1 AND t.is_cortina = 0
         )",
        [playlist],
    )?;
    Ok(updated > 0)
}

pub(crate) struct MusicFile {
    id: i64,
    is_local: bool,
}

pub(crate) fn music_files(db: &Connection) -> rusqlite::Result<HashMap<String, MusicFile>> {
    let mut tracks = HashMap::new();
    let mut select = db.prepare(
        "SELECT id, file_path, is_local FROM tracks WHERE file_path IS NOT NULL
         UNION ALL SELECT id, restored_file_path, is_local FROM tracks WHERE restored_file_path IS NOT NULL
         UNION ALL SELECT track_id,file_path,1 FROM audio_versions
         UNION ALL SELECT track_id,restored_file_path,1 FROM audio_versions WHERE restored_file_path IS NOT NULL
         ORDER BY is_local DESC, id",
    )?;
    for row in select.query_map([], |row| {
        Ok((
            row.get::<_, String>(1)?,
            MusicFile {
                id: row.get(0)?,
                is_local: row.get(2)?,
            },
        ))
    })? {
        let (path, track) = row?;
        tracks.entry(file_key(&path)).or_insert(track);
    }
    Ok(tracks)
}

pub(crate) fn save_broadcast_track(
    db: &Connection,
    tracks_by_file: &mut HashMap<String, MusicFile>,
    entry: &broadcast::Entry,
    lang: Language,
) -> Result<i64, Box<dyn Error>> {
    let file = entry.path.as_deref().and_then(Path::to_str).ok_or_else(|| {
        let message = lang.tr(
            "No file is associated with this track",
            "Aucun fichier associé à ce morceau",
            "No hay un archivo asociado a este tema",
        );
        format!("{message} : {}", entry.title(lang))
    })?;
    let key = file_key(file);
    if let Some(track) = tracks_by_file.get_mut(&key) {
        if !track.is_local {
            db.execute("UPDATE tracks SET is_local = 1 WHERE id = ?1", [track.id])?;
            track.is_local = true;
        }
        return Ok(track.id);
    }
    let id = db.query_row(
        "INSERT INTO tracks (title, date, musical_type_id, rating, primary_orchestra_id,
                             bpm, file_path, is_local, artist, is_cortina,
                                genre, comments, display_color, playback_start_ms, playback_end_ms,
                                instrumental)
         SELECT title, date, musical_type_id, rating, primary_orchestra_id,
                   bpm, ?2, 1, artist, is_cortina, genre, comments, display_color,
                    playback_start_ms, playback_end_ms, instrumental
          FROM all_tracks WHERE id = ?1
         RETURNING id",
        params![entry.track, file],
        |row| row.get::<_, i64>(0),
    )?;
    db.execute(
        "INSERT INTO track_orchestras (track_id, orchestra_id)
         SELECT ?2, orchestra_id FROM track_orchestras WHERE track_id = ?1",
        params![entry.track, id],
    )?;
    db.execute(
        "INSERT INTO track_singers (track_id, singer_id)
         SELECT ?2, singer_id FROM track_singers WHERE track_id = ?1",
        params![entry.track, id],
    )?;
    db.execute(
        "INSERT INTO track_tags (track_id, tag_id)
         SELECT ?2, tag_id FROM track_tags WHERE track_id = ?1",
        params![entry.track, id],
    )?;
    tracks_by_file.insert(key, MusicFile { id, is_local: true });
    Ok(id)
}

fn file_key(path: &str) -> String {
    if !Path::new(path).is_absolute() {
        return path.to_owned();
    }
    Path::new(path)
        .canonicalize()
        .ok()
        .and_then(|path| path.into_os_string().into_string().ok())
        .unwrap_or_else(|| path.to_owned())
}

#[derive(Default)]
pub(crate) struct ImportAudio {
    tags: audio::TrackTags,
    bpm: FileBpm,
    cortina_digest: Option<[u8;32]>,
    duplicate: Option<i64>,
}

pub(crate) fn analyze_import_audio(
    db: &Connection,
    imports: &[Import],
    cortinas_only: bool,
) -> rusqlite::Result<HashMap<String, ImportAudio>> {
    let existing = music_files(db)?;
    let root = library::roots::cortinas(db)?;
    let mut index = None;
    let mut files = HashMap::new();
    for entry in imports.iter().flat_map(|import| &import.tracks) {
        let key = file_key(&entry.file);
        if existing.contains_key(&key) {
            continue;
        }
        let cortina = root.as_ref().is_some_and(|p| cortinas_only || Path::new(&key).starts_with(p)
            || entry.mixxx.as_ref().is_some_and(|meta|meta.is_cortina));
        if cortina && index.is_none() {
            index = Some(library::roots::AudioIndex::load(db,root.as_ref().unwrap())?);
        }
        files.entry(key).or_insert_with(|| {
            let path = Path::new(&entry.file);
            if !audio::local_file_available(path) {
                return ImportAudio::default();
            }
            let cortina_digest = index.as_mut().filter(|_|cortina).and_then(|i|i.digest(path));
            let duplicate = cortina_digest.and_then(|key|index.as_ref()?.ids.get(&key).copied());
            if duplicate.is_some() {
                return ImportAudio { cortina_digest,duplicate,..Default::default() };
            }
            let tags = audio::track_tags(path);
            let bpm = FileBpm::detect(
                path,
                entry.mixxx.as_ref().and_then(|meta| meta.bpm).or(tags.bpm),
                true,
            );
            ImportAudio { tags, bpm, cortina_digest, duplicate }
        });
    }
    Ok(files)
}

fn insert_imported_track(
    db: &Connection,
    writer: &mut TrackWriter,
    credits: &FileCredits,
    directory: Option<&Path>,
    entry: &TrackReference,
    cortinas_only: bool,
    audio: &ImportAudio,
) -> rusqlite::Result<i64> {
    let file = &entry.file;
    let path = Path::new(file);
    let identified =
        credits.identify(path, directory, &[&entry.tags, &audio.tags], cortinas_only);
    let mut classification = identified.classification;
    classification.is_cortina =
        cortinas_only || entry.mixxx.as_ref().is_some_and(|meta| meta.is_cortina);
    if classification.is_cortina {
        classification.orchestra = None;
    }
    let bpm = entry.mixxx.as_ref().and_then(|meta| meta.bpm).or_else(|| {
        let style = credits.tempo_style(&classification);
        audio.bpm.value(style)
    });
    let id = writer.insert(db, file, &identified.title, classification, bpm)?;
    let Some(meta) = &entry.mixxx else {
        return Ok(id);
    };
    db.prepare_cached(
        "UPDATE tracks SET artist = ?2, rating = ?3, genre = ?4,
            play_count = ?5, last_played_at = ?6
         WHERE id = ?1",
    )?
    .execute(params![
        id,
        entry.tags.artist,
        meta.rating,
        entry.tags.genre,
        meta.play_count,
        meta.last_played_at,
    ])?;
    Ok(id)
}

impl Settings {
    pub(crate) fn playlists(&mut self) -> rusqlite::Result<Playlists> {
        let transaction = self.db.transaction()?;
        let playlists = Playlists::read(&transaction)?;
        transaction.commit()?;
        Ok(playlists)
    }

    pub(crate) fn edit_playlists(
        &mut self,
        edit: Edit<'_>,
    ) -> rusqlite::Result<(Playlists, Option<i64>, usize)> {
        use crate::history::Action;
        let tx = self.record(match edit {
            Edit::CreatePlaylist { .. } => Action::CreateList,
            Edit::UpdatePlaylist { .. } => Action::EditList,
            Edit::DeletePlaylist(_) => Action::DeleteList,
            Edit::AddTracks { .. } => Action::Add,
            Edit::RemoveTracks { .. } => Action::Remove,
            Edit::MoveTracks { .. } => Action::Move,
            Edit::CreateFolder { .. } | Edit::RenameFolder { .. } | Edit::DeleteFolder(_) | Edit::Move { .. } => Action::ListFolder,
        })?;
        let mut changed = 0;
        let new_playlist = match edit {
            Edit::CreatePlaylist {
                name,
                description,
                icon,
                tracks,
                is_cortina,
                folder,
            } => {
                let playlist = create_playlist(&tx, name, description, icon, is_cortina)?;
                if let Some(folder) = folder {
                    tx.execute(
                        "INSERT INTO playlist_folder_playlists (folder_id, playlist_id) VALUES (?1, ?2)",
                        params![folder, playlist],
                    )?;
                }
                let mut seen = HashSet::new();
                for &track in tracks {
                    if !seen.insert(track) {
                        continue;
                    }
                    if add_track(&tx, playlist, track)? == 0 {
                        return Err(rusqlite::Error::QueryReturnedNoRows);
                    }
                }
                Some(playlist)
            }
            Edit::UpdatePlaylist {
                playlist,
                name,
                description,
                icon,
                folder,
            } => {
                changed = tx.execute(
                    "UPDATE playlists SET name = ?2, description = ?3, icon = ?4,
                                          updated_at = CURRENT_TIMESTAMP
                     WHERE id = ?1 AND is_system = 0
                       AND (name IS NOT ?2 OR description IS NOT ?3 OR icon IS NOT ?4 OR ?5)",
                    params![playlist, name, description, icon, folder.is_some()],
                )?;
                if let Some(folder) = folder {
                    if changed == 0 {
                        return Err(rusqlite::Error::QueryReturnedNoRows);
                    }
                    let destination = match folder {
                        FolderEdit::Root => None,
                        FolderEdit::Existing(id) => Some(id),
                        FolderEdit::Create(name) => {
                            let is_cortina = tx.query_row(
                                "SELECT is_cortina FROM playlists WHERE id = ?1",
                                [playlist],
                                |row| row.get(0),
                            )?;
                            Some(create_folder(&tx, name, is_cortina, None)?)
                        }
                    };
                    set_playlist_folder(&tx, playlist, destination)?;
                }
                None
            }
            Edit::CreateFolder {
                name,
                is_cortina,
                parent,
            } => {
                create_folder(&tx, name, is_cortina, parent)?;
                None
            }
            Edit::RenameFolder { folder, name } => {
                tx.execute(
                    "UPDATE playlist_folders SET name = ?2 WHERE id = ?1",
                    params![folder, name],
                )?;
                None
            }
            Edit::DeleteFolder(folder) => {
                tx.execute(
                    "UPDATE playlist_folders
                     SET parent_id = (SELECT parent_id FROM playlist_folders WHERE id = ?1)
                     WHERE parent_id = ?1",
                    [folder],
                )?;
                // Playlists already filed elsewhere keep those memberships.
                tx.execute(
                    "INSERT INTO playlist_folder_playlists (folder_id, playlist_id)
                     SELECT f.parent_id, member.playlist_id
                     FROM playlist_folders f JOIN playlist_folder_playlists member ON member.folder_id = f.id
                     WHERE f.id = ?1 AND f.parent_id IS NOT NULL AND NOT EXISTS (
                         SELECT 1 FROM playlist_folder_playlists other
                         WHERE other.playlist_id = member.playlist_id AND other.folder_id != f.id
                     )",
                    [folder],
                )?;
                tx.execute("DELETE FROM playlist_folders WHERE id = ?1", [folder])?;
                None
            }
            Edit::Move { playlist, from, to } => {
                changed = usize::from(move_playlist(&tx, playlist, from, to)?);
                None
            }
            Edit::AddTracks { playlist, tracks } => {
                for &track in tracks {
                    changed += add_track(&tx, playlist, track)?;
                }
                None
            }
            Edit::MoveTracks {
                playlist,
                ids,
                anchor,
                after,
            } => {
                let editable: bool = tx.query_row(
                    "SELECT EXISTS (SELECT 1 FROM playlists WHERE id = ?1 AND is_system = 0)",
                    [playlist],
                    |row| row.get(0),
                )?;
                if editable {
                    changed = usize::from(move_tracks(&tx, playlist, ids, anchor, after, None)?);
                }
                None
            }
            Edit::DeletePlaylist(playlist) => {
                changed = tx.execute(
                    "DELETE FROM playlists WHERE id = ?1 AND is_system = 0",
                    [playlist],
                )?;
                None
            }
            Edit::RemoveTracks { playlist, entries } => {
                let mut delete = tx.prepare(
                    "DELETE FROM playlist_tracks WHERE playlist_id = ?1 AND rowid = ?2 AND track_id = ?3
                     AND EXISTS (SELECT 1 FROM playlists WHERE id = ?1 AND is_system = 0)"
                )?;
                for entry in entries {
                    changed += delete.execute(params![playlist, entry.id, entry.track])?;
                }
                None
            }
        };
        let playlists = Playlists::read(&tx)?;
        tx.commit()?;
        Ok((playlists, new_playlist, changed))
    }

    pub(crate) fn delete_music_tracks(
        &mut self,
        selected: &[(i64, PathBuf)],
    ) -> Result<(Playlists, Vec<Track>, Option<String>), Box<dyn Error>> {
        let context = trash::TrashContext::new();
        #[cfg(target_os = "macos")]
        let context = {
            // Use the native API without requesting permission to control Finder.
            use trash::macos::{DeleteMethod, TrashContextExtMacos};
            let mut context = context;
            context.set_delete_method(DeleteMethod::NsFileManager);
            context
        };
        self.delete_music_tracks_with(selected, |path| Ok(context.delete(path)?))
    }

    fn delete_music_tracks_with(
        &mut self,
        selected: &[(i64, PathBuf)],
        mut move_to_trash: impl FnMut(&Path) -> Result<(), Box<dyn Error>>,
    ) -> Result<(Playlists, Vec<Track>, Option<String>), Box<dyn Error>> {
        let lang = self.language();
        let mut karaoke = crate::karaoke::Removal::open(&self.db)?;
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let ids: HashSet<_> = selected.iter().map(|(id, _)| *id).collect();
        let mut files = HashMap::<PathBuf, Vec<&Path>>::new();
        {
            let mut find = tx.prepare(
                "SELECT file_path FROM tracks WHERE id = ?1 AND is_local = 1",
            )?;
            for (id, expected_path) in selected {
                let path: String = find.query_row([id], |row| row.get(0))?;
                let path = Path::new(&path);
                if !path.is_absolute() || path != expected_path {
                    return Err(lang
                        .tr(
                            "The recorded file path has changed or is not absolute.",
                            "Le chemin enregistré a changé ou n’est pas absolu.",
                            "La ruta guardada ha cambiado o no es absoluta.",
                        )
                        .into());
                }
                match fs::symlink_metadata(path) {
                    Ok(metadata) if metadata.is_file() => {
                        files.entry(path.canonicalize()?).or_default().push(expected_path);
                    }
                    Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                    Err(error) => return Err(error.into()),
                    _ => {
                        return Err(lang
                            .tr(
                                "The path does not point directly to a regular file.",
                                "Le chemin ne désigne pas directement un fichier ordinaire.",
                                "La ruta no apunta directamente a un archivo normal.",
                            )
                            .into())
                    }
                }
            }
        }
        if !files.is_empty() {
            let mut query = tx.prepare(
                "SELECT track_id, file_path FROM version_files UNION ALL SELECT track_id, restored_file_path FROM version_files WHERE restored_file_path IS NOT NULL",
            )?;
            for other in query.query_map([], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
            })? {
                let (id, path) = other?;
                if !ids.contains(&id)
                    && Path::new(&path)
                        .canonicalize()
                        .is_ok_and(|path| files.contains_key(&path))
                {
                    return Err(lang
                        .tr(
                            "Another track uses the same file.",
                            "Un autre morceau utilise le même fichier.",
                            "Otro tema utiliza el mismo archivo.",
                        )
                        .into());
                }
            }
        }
        {
            let mut unlink =
                tx.prepare("DELETE FROM tanda_tracks WHERE track_id = ?1 RETURNING tanda_id")?;
            let mut delete = tx.prepare("DELETE FROM tracks WHERE id = ?1")?;
            let mut affected_tandas = HashSet::new();
            for id in ids {
                for tanda in unlink.query_map([id], |row| row.get::<_, i64>(0))? {
                    affected_tandas.insert(tanda?);
                }
                delete.execute([id])?;
            }
            // Each tanda must have a first track (a deferred foreign key).
            let mut remove_empty = tx.prepare(
                "DELETE FROM tandas WHERE id = ?1
                 AND NOT EXISTS (SELECT 1 FROM tanda_tracks WHERE tanda_id = ?1)",
            )?;
            let mut move_first = tx.prepare(
                "UPDATE tanda_tracks SET position = 1 WHERE tanda_id = ?1 AND position > 1
                 AND position = (SELECT min(position) FROM tanda_tracks WHERE tanda_id = ?1)",
            )?;
            for id in affected_tandas {
                remove_empty.execute([id])?;
                move_first.execute([id])?;
            }
        }
        let playlists = Playlists::read(&tx)?;
        let tracks = catalog::read_tracks(&tx, true)?;

        // Keep the original paths for the system's restore action. A failed
        // commit must leave every file untouched.
        tx.commit()?;
        *self.history.get_mut() = Default::default();
        let mut warnings = Vec::new();
        for (path, originals) in files {
            if !fs::symlink_metadata(&path).is_ok_and(|m| m.is_file()) {
                warnings.push(path.display().to_string());
            } else if let Err(error) = move_to_trash(&path) {
                warnings.push(format!("{error}\n{}", path.display()));
            } else {
                for original in originals {
                    if let Err(e) = karaoke.after_delete(&self.db, original, &mut move_to_trash) {
                        warnings.push(e.to_string());
                    }
                }
            }
        }
        let warning = (!warnings.is_empty()).then(|| warnings.join("\n"));
        Ok((playlists, tracks, warning))
    }

    pub(crate) fn import_playlists(
        &mut self,
        imports: &[Import],
        cortinas_only: bool,
        audio: &HashMap<String, ImportAudio>,
    ) -> rusqlite::Result<ImportedPlaylists> {
        let directory = self
            .music_directory()
            .and_then(|path| path.canonicalize().ok());
        let mut fingerprints = HashMap::new();
        let mut missing_files = Vec::new();
        for entry in imports.iter().flat_map(|import| &import.tracks) {
            if let std::collections::hash_map::Entry::Vacant(slot) =
                fingerprints.entry(entry.file.as_str())
            {
                let path = Path::new(&entry.file);
                let fingerprint = if audio::local_file_available(path) {
                    crate::library_repair::new_fingerprint(&self.db, path)?
                } else {
                    missing_files.push(entry.file.clone());
                    None
                };
                slot.insert(fingerprint);
            }
        }
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut tracks_by_file = music_files(&tx)?;
        let mut cortina_ids = HashMap::new();
        let mut imported = Vec::with_capacity(imports.len());
        let mut writer = TrackWriter::default();
        let mut new_files=HashMap::new();
        let mut known=crate::versions::fingerprints(&tx)?;
        let credits = FileCredits::load(&tx)?;
        let unavailable = ImportAudio::default();
        {
            let mut link = tx.prepare(
                "INSERT INTO playlist_tracks (playlist_id, track_id, position) VALUES (?1, ?2, ?3)",
            )?;
            for import in imports {
                let playlist = create_playlist(&tx, &import.name, None, None, cortinas_only)?;
                for (position, entry) in import.tracks.iter().enumerate() {
                    let key = file_key(&entry.file);
                    let in_cortinas = self.cortina_directory.as_ref().is_some_and(|p| Path::new(&key).starts_with(p));
                    let info=audio.get(&key).unwrap_or(&unavailable);
                    let fingerprint=fingerprints.get(entry.file.as_str()).copied().flatten()
                        .filter(|f|f.size>0 && !cortinas_only && !in_cortinas && !entry.mixxx.as_ref().is_some_and(|m|m.is_cortina));
                    if !tracks_by_file.contains_key(&key){
                        if let Some(id)=fingerprint.and_then(|k|known.get(&k)){
                            link.execute(params![playlist,id,position as i64+1])?;
                            continue
                        }
                    }
                    if let Some(id) = info.duplicate.or_else(||cortina_ids.get(&info.cortina_digest?).copied()) {
                        if tx.query_row("SELECT EXISTS(SELECT 1 FROM tracks WHERE id=?1 AND is_local AND is_cortina)",
                            [id],|row|row.get::<_,bool>(0))? {
                            link.execute(params![playlist,id,position as i64+1])?;
                            continue;
                        }
                    }
                    let track = match tracks_by_file.get_mut(&key) {
                        Some(track) => {
                            if cortinas_only {
                                library::mark_imported_cortina(&tx, track.id)?;
                            } else if in_cortinas {
                                library::roots::classify(&tx, track.id)?;
                            }
                            if !track.is_local && !cortinas_only {
                                tx.execute("UPDATE tracks SET is_local = 1 WHERE id = ?1", [track.id])?;
                            }
                            track.is_local = true;
                            track.id
                        }
                        None => {
                            crate::library_repair::save_fingerprint(
                                &tx,
                                &entry.file,
                                fingerprints.get(entry.file.as_str()).copied().flatten(),
                            )?;
                            let id = insert_imported_track(
                                &tx,
                                &mut writer,
                                &credits,
                                directory.as_deref(),
                                entry,
                                cortinas_only || in_cortinas,
                                info,
                            )?;
                            if !cortinas_only && !in_cortinas {new_files.insert(id,Path::new(&entry.file).to_owned());}
                            if let Some(k)=fingerprint{known.insert(k,id);}
                            tracks_by_file.insert(key, MusicFile { id, is_local: true });
                            id
                        }
                    };
                    if let Some(digest)=info.cortina_digest { cortina_ids.insert(digest,track); }
                    if let Some(added_at) = entry.mixxx.as_ref().and_then(|meta| meta.added_at.as_deref())
                    {
                        tx.prepare_cached(
                            "UPDATE tracks SET added_at = ?2 WHERE id = ?1 AND added_at IS NOT ?2",
                        )?
                        .execute(params![track, added_at])?;
                    }
                    link.execute(params![playlist, track, position as i64 + 1])?;
                }
                let is_cortina = cortinas_only || classify_cortina_playlist(&tx, playlist)?;
                if let Some(folder) = import_folder_path(&tx, &import.folders, is_cortina)? {
                    set_playlist_folder(&tx, playlist, Some(folder))?;
                }
                imported.push((playlist, import.skipped));
            }
        }
        crate::versions::group(&tx,&new_files,false)?;
        let playlists = Playlists::read(&tx)?;
        let tracks = catalog::read_tracks(&tx, true)?;
        tx.commit()?;
        Ok(ImportedPlaylists {
            playlists,
            tracks,
            imported,
            missing_files,
        })
    }

    pub(crate) fn export_playlist(
        &mut self,
        playlist: i64,
    ) -> Result<(String, String), Box<dyn Error>> {
        let lang = self.language();
        let tx = self.db.transaction()?;
        let name: String = tx.query_row(
            "SELECT name FROM playlists WHERE id = ?1 AND is_system = 0",
            [playlist],
            |row| row.get(0),
        )?;
        let mut contents = format!("#EXTM3U\n#PLAYLIST:{}\n", name.replace(['\r', '\n'], " "));
        {
            let mut query = tx.prepare(
                "SELECT t.file_path, t.title FROM playlist_tracks pt
                 JOIN all_tracks t ON t.id = pt.track_id
                 WHERE pt.playlist_id = ?1 ORDER BY pt.position",
            )?;
            let mut rows = query.query([playlist])?;
            while let Some(row) = rows.next()? {
                let file: Option<String> = row.get(0)?;
                let title: Option<String> = row.get(1)?;
                append_m3u_track(
                    &mut contents,
                    file.as_deref(),
                    title.as_deref().unwrap_or(""),
                    lang,
                )?;
            }
        }
        tx.commit()?;
        Ok((name, contents))
    }

    pub(crate) fn save_broadcast_playlist(
        &mut self,
        name: &str,
        description: Option<&str>,
        icon: Option<&str>,
    ) -> Result<(Playlists, i64, Vec<Track>), Box<dyn Error>> {
        let lang = self.language();
        let tx = self.record(crate::history::Action::CreateList)?;
        let entries = broadcast::read_entries(&tx)?;
        let mut entries = broadcast_playlist_entries(&entries).peekable();
        if entries.peek().is_none() {
            return Err(lang
                .tr(
                    "Broadcast is empty.",
                    "La file de diffusion est vide.",
                    "La cola de difusión está vacía.",
                )
                .into());
        }
        let mut tracks_by_file = music_files(&tx)?;
        let playlist = create_playlist(&tx, name, description, icon, false)?;
        {
            let mut link = tx.prepare(
                "INSERT INTO playlist_tracks
                     (playlist_id, track_id, position, is_cortina, broadcast_tanda_start,
                      broadcast_speed, has_broadcast_speed_override,
                      broadcast_eq_bass, broadcast_eq_mid, broadcast_eq_treble)
                 SELECT ?1, ?2, ?3, is_cortina, broadcast_tanda_start,
                         broadcast_speed, has_broadcast_speed_override,
                         broadcast_eq_bass, broadcast_eq_mid, broadcast_eq_treble
                 FROM playlist_tracks WHERE rowid = ?4",
            )?;
            for (position, entry) in entries.enumerate() {
                let track = save_broadcast_track(&tx, &mut tracks_by_file, entry, lang)?;
                link.execute(params![playlist, track, position as i64 + 1, entry.id])?;
            }
        }
        classify_cortina_playlist(&tx, playlist)?;
        let playlists = Playlists::read(&tx)?;
        let tracks = catalog::read_tracks(&tx, true)?;
        tx.commit()?;
        Ok((playlists, playlist, tracks))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn broadcast_exports_only_played_and_scheduled_tracks_in_order() {
        let directory = tempfile::tempdir().unwrap();
        let database = directory.path().join("export.sqlite");
        catalog::seed_user_tracks(&database, &[1, 2, 3, 4, 5]).unwrap();
        let (_, mut settings) = catalog::open(&database).unwrap();
        let db = &settings.db;
        db.execute_batch(
            "UPDATE tracks SET file_path='/music/' || id || '.flac', is_local=1,
                 is_cortina=id IN (3,4) WHERE id BETWEEN 1 AND 5;
             INSERT INTO playlist_tracks
                 (playlist_id, track_id, position, is_system, is_cortina, broadcast_tanda_start,
                  broadcast_slot, broadcast_active, broadcast_played)
             SELECT p.id, t.id, t.id, 1, t.is_cortina, NOT t.is_cortina,
                    CASE WHEN t.id <= 2 THEN 1 WHEN t.id <= 4 THEN 2 END,
                    t.id IN (2,4,5), t.id=2
             FROM playlists p CROSS JOIN tracks t
             WHERE p.name='broadcast' AND p.is_system=1 AND t.id BETWEEN 1 AND 5;",
        ).unwrap();
        let queue = broadcast::read_entries(db).unwrap();
        let (_, m3u) = export_broadcast(&queue, Language::French).unwrap();
        assert!(m3u.lines().filter(|line| !line.starts_with('#'))
            .eq(["/music/2.flac", "/music/4.flac", "/music/5.flac"]));

        let (_, playlist, _) = settings.save_broadcast_playlist("Bal", None, None).unwrap();
        let saved = settings.db.prepare(
            "SELECT position, track_id, is_cortina, broadcast_slot, broadcast_active
             FROM playlist_tracks WHERE playlist_id=?1 ORDER BY position",
        ).unwrap().query_map([playlist], |r| Ok((
            r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, bool>(2)?,
            r.get::<_, Option<i64>>(3)?, r.get::<_, bool>(4)?,
        ))).unwrap().collect::<rusqlite::Result<Vec<_>>>().unwrap();
        assert_eq!(saved, [
            (1, 2, false, None, true),
            (2, 4, true, None, true),
            (3, 5, false, None, true),
        ]);
        assert_eq!(broadcast::read_entries(&settings.db).unwrap().len(), 5);
    }

    #[test]
    fn cortina_playlist_reuses_the_scanned_recording_under_a_different_name() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let database = base.join("test.sqlite");
        catalog::seed_user_tracks(&database, &[]).unwrap();
        let (_, settings) = catalog::open(&database).unwrap();
        let root = base.join("Breaks");
        fs::create_dir(&root).unwrap();
        settings.write("cortina_directory", root.to_str().unwrap()).unwrap();
        let original = root.join("Original.mp3");
        fs::write(&original, include_bytes!("test_audio/tone.mp3")).unwrap();
        library::scan(&database, &root, Language::French).unwrap();
        let (catalog, mut settings) = catalog::open(&database).unwrap();
        let id = catalog.music_tracks[0].id;
        fs::copy(&original, base.join("Copy.mp3")).unwrap();
        let playlist = base.join("Set.m3u8");
        fs::write(&playlist, "#EXTM3U\nCopy.mp3\n").unwrap();
        let imports = [crate::playlist_import::read(&playlist, Language::French).unwrap()];
        let audio = analyze_import_audio(&settings.db, &imports, true).unwrap();
        let result = settings.import_playlists(&imports, true, &audio).unwrap();
        assert_eq!(result.tracks.len(), 1);
        assert_eq!(result.playlists.items[0].tracks[0].track, id);
    }

    #[test]
    fn imports_credits_from_playlist_filenames_catalog_and_extended_labels() {
        let directory = tempfile::tempdir().unwrap();
        let database = directory.path().join("music.sqlite");
        fs::write(&database, include_bytes!("../tandalibredb.sqlite")).unwrap();
        let (_, mut settings) = catalog::open(&database).unwrap();
        let playlist = directory.path().join("Set.m3u8");
        fs::write(
            &playlist,
            "#EXTM3U\nPugliese - Dos que se aman - Vals.mp3\n\
             #EXTINF:120,Fiorentino - Instrumental\n\
             C:\\Music\\Biagi - Fiorentino.flac\n\
             Piste sans indications.mp3\n",
        )
        .unwrap();
        let imports = [crate::playlist_import::read(&playlist, Language::French).unwrap()];
        let audio = analyze_import_audio(&settings.db, &imports, false).unwrap();
        let result = settings.import_playlists(&imports, false, &audio).unwrap();
        let mut tracks = result.playlists.items[0].tracks.iter().map(|entry| {
            result
                .tracks
                .iter()
                .find(|track| track.id == entry.track)
                .unwrap()
        });
        let vals = tracks.next().unwrap();
        assert_eq!(vals.primary, "Osvaldo PUGLIESE");
        assert_eq!(vals.singers, ["Alberto Moran"]);
        assert_eq!(vals.track_type, "Vals");
        assert_eq!(vals.date, "1948-09-15");
        let instrumental = tracks.next().unwrap();
        assert_eq!(instrumental.primary, "Rodolfo BIAGI");
        assert!(instrumental.singers.is_empty());
        assert_eq!(instrumental.track_type, "Tango");
        assert_eq!(tracks.next().unwrap().track_type, "Tango");
    }

    #[test]
    fn importing_into_cortinas_sets_existing_and_new_tracks_to_other() {
        let directory = tempfile::tempdir().unwrap();
        let database = directory.path().join("music.sqlite");
        crate::catalog::seed_user_tracks(&database, &[1, 2]).unwrap();
        let (_, mut settings) = catalog::open(&database).unwrap();
        let tango = directory.path().join("tango.mp3");
        let cortina = directory.path().join("cortina.mp3");
        let vals = directory.path().join("vals.mp3");
        fs::write(&cortina, []).unwrap();
        fs::create_dir(&vals).unwrap();
        settings
            .db
            .execute(
                "UPDATE tracks SET is_local = 1,
                     is_cortina = (id = 2), file_path = CASE id WHEN 1 THEN ?1 ELSE ?2 END
                 WHERE id IN (1, 2)",
                [tango.to_str(), cortina.to_str()],
            )
            .unwrap();
        let import = Import {
            name: "Cortinas".into(),
            folders: Vec::new(),
            tracks: [&tango, &cortina, &vals]
                .into_iter()
                .map(|file| TrackReference {
                    file: file.to_str().unwrap().into(),
                    tags: audio::TrackTags {
                        genre: Some("Vals".into()),
                        ..Default::default()
                    },
                    mixxx: Some(crate::playlist_import::MixxxMetadata {
                        bpm: None,
                        rating: None,
                        is_cortina: false,
                        play_count: 0,
                        added_at: None,
                        last_played_at: None,
                    }),
                })
                .collect(),
            skipped: 0,
        };
        let imports = [import];
        let audio = analyze_import_audio(&settings.db, &imports, true).unwrap();
        let result = settings.import_playlists(&imports, true, &audio).unwrap();
        let playlist = &result.playlists.items[0];
        assert!(playlist.is_cortina);
        let missing_tango = tango.to_str().unwrap();
        assert_eq!(result.missing_files, [missing_tango, vals.to_str().unwrap()]);
        assert_eq!(result.imported, [(playlist.id, 0)]);
        assert_eq!(playlist.tracks.len(), 3);
        assert_eq!(playlist.tracks[0].track, 1);
        assert_eq!(playlist.tracks[1].track, 2);
        for entry in &playlist.tracks {
            let track = result.tracks.iter().find(|track| track.id == entry.track).unwrap();
            assert!(track.is_cortina);
            assert_eq!(track.track_type, library::OTHER_TYPE);
        }

        let issues = crate::library_repair::check(&database).unwrap();
        assert!(issues.iter().any(|issue| issue.path == missing_tango && !issue.unavailable));
        let relocated = directory.path().join("relocated-tango.mp3");
        fs::write(&relocated, []).unwrap();
        let applied = crate::library_repair::apply(
            &database,
            vec![(missing_tango.to_owned(), relocated.clone())],
        )
        .unwrap();
        assert!(applied.repaired.contains(missing_tango));
        let (catalog, _) = catalog::open(&database).unwrap();
        let repaired = catalog.find_track(1).unwrap();
        assert_eq!(repaired.file_path.as_deref(), Some(relocated.as_path()));
        assert!(!repaired.missing_file());
    }

    #[test]
    fn track_deletion_protects_shared_files_and_trashes_only_after_commit() {
        let directory = tempfile::tempdir().unwrap();
        let database = directory.path().join("music.sqlite");
        crate::catalog::seed_user_tracks(&database, &[1, 2]).unwrap();
        let file = directory.path().join("recording.flac");
        let second = directory.path().join("second.flac");
        fs::write(&file, b"recording").unwrap();
        fs::write(&second, b"second").unwrap();
        let db = catalog::connect(&database).unwrap();
        db.execute(
            "UPDATE tracks SET is_local = 1, file_path = ?1 WHERE id IN (1, 2)",
            [file.to_str().unwrap()],
        )
        .unwrap();
        let (_, mut settings) = catalog::open(&database).unwrap();
        let (backing, voice) = crate::karaoke::seed_version(&settings, &file, false);
        let (other, other_voice) = crate::karaoke::seed_version(&settings, &second, true);
        let unrelated = directory.path().join("recording - karaoke version.flac");
        fs::write(&unrelated, b"unrelated").unwrap();
        assert!(settings.delete_music_tracks(&[(1, file.clone())]).is_err());
        assert!(file.is_file());
        db.execute_batch(
            "UPDATE tracks SET file_path = NULL WHERE id = 2;
             CREATE TABLE protected_track (
                 track_id INTEGER REFERENCES tracks(id) DEFERRABLE INITIALLY DEFERRED
             );
             INSERT INTO protected_track VALUES (1);",
        )
        .unwrap();
        db.execute(
            "UPDATE tracks SET file_path = ?1 WHERE id = 2",
            [second.to_str().unwrap()],
        )
        .unwrap();
        assert!(settings
            .delete_music_tracks(&[(1, file.clone()), (2, second.clone())])
            .is_err());
        assert_eq!(fs::read(&file).unwrap(), b"recording");
        assert_eq!(fs::read(&second).unwrap(), b"second");
        assert!(backing.exists() && voice.exists());
        assert!(catalog::read_tracks(&db, true)
            .unwrap()
            .iter()
            .any(|t| t.id == 1));

        db.execute("DELETE FROM protected_track", []).unwrap();
        let bin = directory.path().join("trash");
        fs::create_dir(&bin).unwrap();
        let unavailable = second.canonicalize().unwrap();
        let (_, _, warning) = settings
            .delete_music_tracks_with(&[(1, file.clone()), (2, second.clone())], |path| {
                if path == unavailable {
                    return Err("Trash unavailable".into());
                }
                assert!(path == backing || path == voice || path == file.canonicalize()?);
                fs::rename(path, bin.join(path.file_name().unwrap()))?;
                Ok(())
            })
            .unwrap();
        assert!(warning.unwrap().contains("second.flac"));
        assert_eq!(fs::read(&second).unwrap(), b"second");
        assert_eq!(fs::read(bin.join("recording.flac")).unwrap(), b"recording");
        assert_eq!(fs::read(bin.join(backing.file_name().unwrap())).unwrap(), b"backing");
        assert_eq!(fs::read(bin.join(voice.file_name().unwrap())).unwrap(), b"vocals");
        assert!(crate::karaoke::cues(&settings, &backing).is_err());
        assert!(other.exists() && other_voice.exists() && unrelated.exists());
        assert_eq!(crate::karaoke::voice_level(&settings, &other), Some(20));
        assert!(!file.exists());
    }


}
