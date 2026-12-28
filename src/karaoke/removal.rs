use super::{db, destination, lyrics, vocals, Session, SUFFIXES};
use rusqlite::{params, Connection, OptionalExtension};
use std::{error::Error, io, path::Path};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

pub(crate) struct Removal(Option<Connection>);

impl Removal {
    pub(crate) fn open(catalog: &Connection) -> Result<Self> {
        let Some(file) = catalog.path().filter(|p| !p.is_empty()) else {
            return Ok(Self(None));
        };
        let path = lyrics::database_path(Path::new(file));
        Ok(Self(if path.try_exists()? { Some(db(&path)?) } else { None }))
    }

    // Only called after the original has reached the Trash. Never infer ownership
    // from a filename alone: two recordings can have the same stem.
    pub(crate) fn after_delete(
        &mut self,
        catalog: &Connection,
        original: &Path,
        trash: &mut impl FnMut(&Path) -> Result<()>,
    ) -> Result<()> {
        let Some(c) = &mut self.0 else { return Ok(()) };
        for suffix in SUFFIXES {
            let backing = destination(original, suffix);
            let key = params![backing.to_str(), original.to_str()];
            let Some(has_voice) = c.query_row(
                "SELECT voice_level IS NOT NULL FROM karaoke
                 WHERE backing=?1 AND original=?2 AND NOT lyrics_only",
                key, |r| r.get::<_, bool>(0),
            ).optional()? else { continue };
            let voice = vocals(&backing);
            let mut files = Vec::new();
            for path in [&voice, &backing] {
                if path == &voice && !has_voice {
                    continue;
                }
                match path.symlink_metadata() {
                    Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                    Err(e) => return Err(e.into()),
                    Ok(meta) if !meta.is_file() => return Err(path.display().to_string().into()),
                    Ok(_) => (),
                }
                if catalog.query_row(
                    "SELECT EXISTS(SELECT 1 FROM version_files WHERE file_path=?1 OR restored_file_path=?1)",
                    [path.to_str()], |r| r.get::<_, bool>(0),
                )? {
                    return Err(path.display().to_string().into());
                }
                files.push(path);
            }
            for path in files {
                trash(path).map_err(|e| format!("{e}\n{}", path.display()))?;
            }
            catalog.execute(
                "UPDATE playlist_tracks SET broadcast_karaoke=NULL WHERE broadcast_karaoke=?1",
                [backing.to_str()],
            )?;
            c.execute("DELETE FROM karaoke WHERE backing=?1 AND original=?2", key)?;
        }
        Ok(())
    }
}

impl Session {
    pub(crate) fn queued_original(&self, path: &Path) -> bool {
        self.queue.iter().any(|j| j.original == path)
    }

    pub(crate) fn refresh_versions(&mut self) {
        if self.known.is_empty() {
            return;
        }
        let mut current = Self::default();
        if let Err(e) = db(&self.database).and_then(|c| current.read_versions(&c)) {
            self.error = Some(e.to_string());
            return;
        }
        self.known = current.known;
        self.legacy = current.legacy;
        self.levels = current.levels;
        self.untimed = current.untimed;
        self.refresh_lyrics = true;
    }
}
