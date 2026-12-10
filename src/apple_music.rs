use crate::{
    i18n::Language,
    playlist_import::{self, Import, TrackReference},
};
use serde::de::DeserializeOwned;
use std::{path::Path, process::Command};

pub(crate) struct Playlist {
    pub id: String,
    pub name: String,
}

pub(crate) fn list(lang: Language) -> anyhow::Result<Vec<Playlist>> {
    let entries: Vec<(String, String)> = run(&[], lang)?;
    Ok(entries
        .into_iter()
        .map(|(id, name)| Playlist { id, name })
        .collect())
}

pub(crate) fn read(ids: &[String], lang: Language) -> anyhow::Result<Vec<Import>> {
    let entries: Vec<(String, usize, Vec<String>)> = run(ids, lang)?;
    Ok(entries.into_iter().map(import).collect())
}

fn import((name, total, paths): (String, usize, Vec<String>)) -> Import {
    let tracks: Vec<_> = paths
        .into_iter()
        .filter_map(|path| {
            let path = Path::new(&path);
            if !path.is_absolute() {
                return None;
            }
            Some(TrackReference {
                file: playlist_import::local_file(path)?,
                tags: Default::default(),
                mixxx: None,
            })
        })
        .collect();
    let skipped = total.saturating_sub(tracks.len());
    Import {
        name,
        folders: Vec::new(),
        tracks,
        skipped,
    }
}

fn run<T: DeserializeOwned>(ids: &[String], lang: Language) -> anyhow::Result<T> {
    let output = Command::new("/usr/bin/osascript")
        .args(["-e", include_str!("apple_music.applescript"), "--"])
        .args(ids)
        .output()?;
    if !output.status.success() {
        let error = String::from_utf8_lossy(&output.stderr);
        let error = error.trim();
        if error.ends_with("(-1743)") || error.ends_with("(-1744)") {
            anyhow::bail!(lang.tr(
                "In System Settings → Privacy & Security → Automation, allow Tandas Libre to control Music, then try again.",
                "Dans Réglages Système → Confidentialité et sécurité → Automatisation, autorisez Tandas Libre à contrôler Musique, puis réessayez.",
                "En Ajustes del Sistema → Privacidad y seguridad → Automatización, permite que Tandas Libre controle Música y vuelve a intentarlo.",
            ));
        }
        anyhow::bail!("{error}");
    }
    Ok(serde_json::from_slice(&output.stdout)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_local_paths_and_repeats_and_counts_skipped_tracks() {
        let name = "Café & vals";
        let directory = tempfile::tempdir().unwrap();
        let directory_path = directory.path().canonicalize().unwrap();
        let first = directory_path.join("01 Café\nlive.mp3");
        let second = directory_path.join("02 Vals #1.flac");
        let cover = directory_path.join("cover.jpg");
        for path in [&first, &second] {
            std::fs::write(path, []).unwrap();
        }
        let first = first.to_str().unwrap();
        let second = second.to_str().unwrap();
        let result = import((
            name.into(),
            6,
            [
                first,
                "https://example.com/stream.mp3",
                second,
                first,
                cover.to_str().unwrap(),
            ]
            .map(str::to_owned)
            .to_vec(),
        ));
        assert_eq!(result.name, name);
        assert_eq!(result.skipped, 3);
        assert_eq!(
            result
                .tracks
                .iter()
                .map(|track| track.file.as_str())
                .collect::<Vec<_>>(),
            [first, second, first]
        );
    }
}
