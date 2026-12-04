use crate::{
    audio::TrackTags,
    playlist_import::{self, Import, MixxxMetadata, TrackReference},
};
use rusqlite::{Connection, OpenFlags};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};

pub(crate) struct Playlist {
    pub id: i64,
    pub name: String,
}

pub(crate) struct Source {
    db: Connection,
    directory: PathBuf,
    pub playlists: Vec<Playlist>,
}

impl Source {
    pub(crate) fn open(path: &Path) -> rusqlite::Result<Self> {
        let directory = path.parent().unwrap_or(Path::new(".")).to_owned();
        let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        // Mixxx stores Auto DJ and previous sessions alongside ordinary playlists.
        let playlists = db
            .prepare(
                "SELECT id, name FROM Playlists WHERE hidden = 0
                 ORDER BY coalesce(position, id), id",
            )?
            .query_map([], |row| {
                let id = row.get(0)?;
                let name: Option<String> = row.get(1)?;
                Ok(Playlist {
                    id,
                    name: playlist_name(id, name),
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(Self {
            db,
            directory,
            playlists,
        })
    }

    pub(crate) fn read(&self, selected: &HashSet<i64>) -> rusqlite::Result<Vec<Import>> {
        let tx = self.db.unchecked_transaction()?;
        // Some Mixxx databases do not include these fields.
        let (has_last_played, has_comment): (bool, bool) = tx.query_row(
            "SELECT count(*) FILTER (WHERE name = 'last_played_at') > 0,
                    count(*) FILTER (WHERE name = 'comment') > 0
             FROM pragma_table_info('library')",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        let last_played = if has_last_played {
            "datetime(l.last_played_at)"
        } else {
            "NULL"
        };
        let comment = if has_comment { "l.comment" } else { "NULL" };
        let imports = {
            let mut name_query =
                tx.prepare("SELECT name FROM Playlists WHERE id = ?1 AND hidden = 0")?;
            let mut query = tx.prepare(&format!(
                "SELECT tl.location, l.title, l.artist, l.album_artist, l.genre,
                        CASE
                            WHEN trim(l.year) GLOB '[0-9][0-9][0-9][0-9]'
                              OR (length(trim(l.year)) = 7
                                  AND date(trim(l.year) || '-01', '+0 days') = trim(l.year) || '-01')
                              OR (length(trim(l.year)) = 10
                                  AND date(trim(l.year), '+0 days') = trim(l.year))
                            THEN trim(l.year)
                        END,
                        CAST(l.bpm AS REAL),
                        CASE WHEN l.rating IN (1, 2, 3, 4, 5) THEN CAST(l.rating AS INTEGER) END,
                        max(0, coalesce(CAST(l.timesplayed AS INTEGER), 0)),
                        datetime(l.datetime_added), {last_played}, {comment}
                 FROM PlaylistTracks pt
                 LEFT JOIN library l ON l.id = pt.track_id
                 LEFT JOIN track_locations tl ON tl.id = l.location
                 WHERE pt.playlist_id = ?1
                 ORDER BY pt.position, pt.id"
            ))?;
            let mut imports = Vec::new();
            for playlist in self.playlists.iter().filter(|p| selected.contains(&p.id)) {
                let name = name_query.query_row([playlist.id], |row| row.get(0))?;
                let mut rows = query.query([playlist.id])?;
                let mut tracks = Vec::new();
                let mut skipped = 0;
                while let Some(row) = rows.next()? {
                    let location: Option<String> = row.get(0)?;
                    let Some(file) = location
                        .as_deref()
                        .filter(|path| !path.trim().is_empty())
                        .and_then(|path| playlist_import::local_entry(&self.directory, path))
                    else {
                        skipped += 1;
                        continue;
                    };
                    let genre = nonempty_option(row.get(4)?);
                    let bpm: Option<f64> = row.get(6)?;
                    let is_cortina =
                        is_cortina(genre.as_deref(), location.as_deref().unwrap_or_default());
                    tracks.push(TrackReference {
                        position: tracks.len() + skipped,
                        file,
                        tags: TrackTags {
                            title: nonempty_option(row.get(1)?),
                            artist: nonempty_option(row.get(2)?),
                            album_artist: nonempty_option(row.get(3)?),
                            genre,
                            comment: nonempty_option(row.get(11)?),
                            date: row.get(5)?,
                            bpm: None,
                        },
                        mixxx: Some(MixxxMetadata {
                            bpm: bpm.filter(|bpm| bpm.is_finite() && *bpm > 0.0),
                            rating: row.get(7)?,
                            is_cortina,
                            play_count: row.get(8)?,
                            added_at: row.get(9)?,
                            last_played_at: row.get(10)?,
                        }),
                    });
                }
                imports.push(Import {
                    name: playlist_name(playlist.id, name),
                    tracks,
                    skipped,
                });
            }
            imports
        };
        tx.commit()?;
        Ok(imports)
    }
}

fn playlist_name(id: i64, name: Option<String>) -> String {
    nonempty_option(name).unwrap_or_else(|| format!("Mixxx #{id}"))
}

fn nonempty(value: String) -> Option<String> {
    let value = value.trim();
    (!value.is_empty()).then(|| value.to_owned())
}

fn nonempty_option(value: Option<String>) -> Option<String> {
    value.and_then(nonempty)
}

fn is_cortina(genre: Option<&str>, location: &str) -> bool {
    let is_label =
        |name: &str| name.eq_ignore_ascii_case("cortina") || name.eq_ignore_ascii_case("cortinas");
    genre.is_some_and(is_label)
        || location
            .rsplit(['/', '\\'])
            .skip(1)
            .take_while(|part| !part.is_empty())
            .any(is_label)
}
