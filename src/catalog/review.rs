use super::{builtin_tracks, key, read, Catalog, Settings, Track};
use rusqlite::TransactionBehavior;
use std::{collections::HashSet, sync::OnceLock};

pub(crate) const TYPES: [&str; 3] = ["Tango", "Vals", "Milonga"];

pub(crate) struct Recording {
    pub id: i64,
    pub title: &'static str,
    pub orchestra: &'static str,
    pub release: &'static str,
    pub date: &'static str,
    pub note: &'static str,
    singers: &'static str,
    search: String,
}

impl Recording {
    pub(crate) fn matches(&self, words: &[String]) -> bool {
        words.iter().all(|word| self.search.contains(word))
    }
}

fn recordings() -> &'static [Recording] {
    static RECORDINGS: OnceLock<Vec<Recording>> = OnceLock::new();
    RECORDINGS.get_or_init(|| {
        include_str!(concat!(env!("OUT_DIR"), "/recordings-to-review.tsv"))
            .lines()
            .map(|line| {
                let fields: Vec<_> = line.splitn(9, '\t').collect();
                let [id, orchestra, release, date, _, title, _, singers, note] = fields[..] else {
                    panic!("Invalid built-in recording: {line}");
                };
                Recording {
                    id: builtin_tracks::TRACK_ID_OFFSET + id.parse::<i64>().expect("recording ID"),
                    title,
                    orchestra,
                    release,
                    date,
                    note,
                    singers,
                    search: [orchestra, release, title, singers].map(key).join(" "),
                }
            })
            .collect()
    })
}

pub(super) fn pending(tracks: &[Track]) -> Vec<&'static Recording> {
    let published: HashSet<_> = tracks
        .iter()
        .map(|track| track.id)
        .filter(|&id| id < builtin_tracks::TRACK_ID_OFFSET)
        .collect();
    recordings()
        .iter()
        .filter(|recording| !published.contains(&recording.id))
        .collect()
}

impl Settings {
    pub(crate) fn classify_recording(
        &mut self,
        recording: &Recording,
        style: &str,
    ) -> rusqlite::Result<Catalog> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let already_classified = tx
            .prepare("SELECT 1 FROM tracks WHERE id = ?1 AND NOT is_user_track")?
            .exists([recording.id])?;
        if !already_classified {
            let singers: Vec<_> = recording
                .singers
                .split(';')
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .map(str::to_owned)
                .collect();
            crate::reference_data::add_builtin_singers(&tx, &singers)?;
            builtin_tracks::insert(
                &tx,
                recording.id,
                recording.title,
                recording.date,
                style,
                recording.orchestra,
            )?;
            for singer in singers {
                builtin_tracks::link_singer(&tx, recording.id, &singer)?;
            }
        }
        let catalog = read(&tx)?;
        tx.commit()?;
        Ok(catalog)
    }
}
