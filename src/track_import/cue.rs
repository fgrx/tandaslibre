use super::{audio, safe_stem, Files};
use crate::restoration::media;
use anyhow::{ensure, Context, Result};
use std::{
    collections::{HashMap, HashSet},
    fs, io,
    path::{Component, Path, PathBuf},
};
use tempfile::TempDir;

pub(super) fn is_sheet(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("cue"))
}

pub(super) fn staged(dirs: &[TempDir], path: &Path) -> bool {
    dirs.iter().any(|dir| path.starts_with(dir.path()))
}

struct Track {
    source: PathBuf,
    title: String,
    artist: String,
    start: Option<u32>,
}

fn frames(time: &str) -> Option<u32> {
    let mut parts = time.split(':');
    let mut next = || parts.next()?.parse::<u32>().ok();
    let (minutes, seconds, frames) = (next()?, next()?, next()?);
    if seconds >= 60 || frames >= 75 || parts.next().is_some() {
        return None;
    }
    minutes
        .checked_mul(4500)?
        .checked_add(seconds * 75 + frames)
}

fn parse(sheet: &Path) -> Result<Vec<Track>> {
    let root = sheet.parent().context("CUE directory")?;
    ensure!(sheet.metadata()?.len() <= 2_000_000, "CUE too large");
    let bytes = fs::read(sheet)?;
    let text = std::str::from_utf8(&bytes)
        .map(std::borrow::Cow::Borrowed)
        .unwrap_or_else(|_| encoding_rs::WINDOWS_1252.decode(&bytes).0);
    let mut tracks: Vec<Track> = Vec::new();
    let mut source = None;
    let mut artist = String::new();
    let mut sources = HashSet::new();
    for line in text.trim_start_matches('\u{feff}').lines() {
        let Some((key, rest)) = line.trim().split_once(char::is_whitespace) else {
            continue;
        };
        let value = rest.trim().trim_matches('"');
        match key.to_ascii_uppercase().as_str() {
            "FILE" => {
                let (name, _) = rest
                    .trim()
                    .rsplit_once(char::is_whitespace)
                    .context("CUE FILE")?;
                let name = name.trim().trim_matches('"').replace('\\', "/");
                ensure!(
                    Path::new(&name)
                        .components()
                        .all(|c| matches!(c, Component::Normal(_) | Component::CurDir)),
                    "CUE FILE: {name}"
                );
                let path = root.join(name).canonicalize()?;
                ensure!(
                    path.starts_with(root)
                        && path.is_file()
                        && audio::is_audio(&path)
                        && sources.insert(path.clone()),
                    "CUE FILE: {}",
                    path.display()
                );
                source = Some(path);
            }
            "TRACK" => {
                ensure!(
                    tracks.len() < 99
                        && rest
                            .split_whitespace()
                            .nth(1)
                            .is_some_and(|v| v.eq_ignore_ascii_case("audio")),
                    "CUE TRACK"
                );
                tracks.push(Track {
                    source: source.clone().context("CUE FILE")?,
                    title: format!("Track {:02}", tracks.len() + 1),
                    artist: artist.clone(),
                    start: None,
                });
            }
            "PERFORMER" => match tracks.last_mut() {
                Some(track) => track.artist = value.to_owned(),
                None => artist = value.to_owned(),
            },
            "TITLE" => {
                if let Some(track) = tracks.last_mut() {
                    track.title = value.to_owned();
                }
            }
            "INDEX" => {
                let mut fields = rest.split_whitespace();
                if fields.next() == Some("01") {
                    let track = tracks.last_mut().context("CUE TRACK")?;
                    ensure!(track.start.is_none(), "Duplicate CUE INDEX 01");
                    track.start = Some(fields.next().and_then(frames).context("CUE INDEX 01")?);
                }
            }
            _ => {}
        }
    }
    ensure!(
        !tracks.is_empty() && tracks.iter().all(|t| t.start.is_some()),
        "Missing CUE INDEX 01"
    );
    Ok(tracks)
}

fn split(tracks: &[Track], dir: &Path) -> Result<Vec<PathBuf>> {
    let mut paths = Vec::new();
    for (i, track) in tracks.iter().enumerate() {
        let start = track.start.context("CUE INDEX 01")?;
        let end = tracks
            .get(i + 1)
            .filter(|next| next.source == track.source)
            .and_then(|t| t.start);
        let output = dir.join(format!("{:02} - {}.flac", i + 1, safe_stem(&track.title)));
        let mut cmd = media::ffmpeg()?;
        cmd.arg("-ss")
            .arg(format!("{:.9}", f64::from(start) / 75.0));
        media::local_input(&mut cmd, &track.source);
        if let Some(end) = end {
            ensure!(end > start, "CUE INDEX 01");
            cmd.arg("-t")
                .arg(format!("{:.9}", f64::from(end - start) / 75.0));
        }
        cmd.args(["-map", "0:a:0", "-c:a", "flac", "-metadata"])
            .arg(format!("title={}", track.title))
            .arg("-metadata")
            .arg(format!("track={}", i + 1));
        if !track.artist.is_empty() {
            cmd.arg("-metadata").arg(format!("artist={}", track.artist));
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000);
        }
        let status = cmd.arg(&output).output().context("FFmpeg (CUE)")?;
        ensure!(
            status.status.success() && audio::track_duration(&output).is_some(),
            "FFmpeg (CUE): {}",
            track.source.display()
        );
        paths.push(output);
    }
    Ok(paths)
}

// Keep the sheet's position in a mixed drop and omit its full-length album.
// Temporary tracks live through review and are copied only on confirmation.
pub(super) fn expand(inputs: Vec<PathBuf>, files: &mut Files) -> io::Result<()> {
    let mut albums = HashSet::new();
    let mut replacements = HashMap::new();
    for sheet in inputs.iter().filter(|path| is_sheet(path)) {
        let result = (|| -> Result<()> {
            let tracks = parse(sheet)?;
            if tracks.iter().any(|t| albums.contains(&t.source)) {
                return Ok(());
            }
            let dir = tempfile::tempdir()?;
            let paths = split(&tracks, dir.path())?;
            albums.extend(tracks.into_iter().map(|t| t.source));
            files.staged.push(dir);
            replacements.insert(sheet.clone(), paths);
            Ok(())
        })();
        if let Err(error) = result {
            if inputs.len() == 1 {
                return Err(io::Error::other(format!("{}: {error:#}", sheet.display())));
            }
            files.unreadable += 1;
        }
    }
    for path in inputs {
        if albums.contains(&path) {
            continue;
        }
        if is_sheet(&path) {
            for output in replacements.remove(&path).unwrap_or_default() {
                let tags = audio::track_tags(&output);
                files.paths.push((output, tags));
            }
        } else {
            let tags = audio::track_tags(&path);
            files.paths.push((path, tags));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        catalog,
        i18n::Language,
        track_import::{discover, Review},
    };
    use std::time::Duration;

    #[test]
    fn sheet_rejects_external_sources_and_invalid_frames() {
        assert_eq!(frames("01:02:74"), Some(4724));
        assert_eq!(frames("00:60:00"), None);
        assert_eq!(frames("00:00:75"), None);
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        fs::create_dir(root.join("album")).unwrap();
        fs::write(root.join("outside.wav"), []).unwrap();
        let sheet = root.join("album/test.cue");
        fs::write(
            &sheet,
            "FILE \"../outside.wav\" WAVE\nTRACK 01 AUDIO\nINDEX 01 00:00:00",
        )
        .unwrap();
        assert!(parse(&sheet).is_err());
    }

    #[test]
    fn sheet_import_copies_only_tracks_and_cleans_up_on_cancel_or_save() {
        if crate::restoration::ffmpeg::available() != (true, true) {
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let album = root.join("Album test.wav");
        let sheet = root.join("Disc.CUE");
        let library = root.join("Library");
        fs::create_dir(&library).unwrap();
        let original = include_bytes!("../test_audio/tone.wav");
        fs::write(&album, original).unwrap();
        fs::write(&sheet, "\u{feff}PERFORMER \"Orquesta\"\nFILE \"Album test.wav\" WAVE\n\
            TRACK 01 AUDIO\nTITLE \"Uno\"\nINDEX 01 00:00:00\n\
            TRACK 02 AUDIO\nTITLE \"Dos\"\nPERFORMER \"Otra\"\nINDEX 00 00:00:40\nINDEX 01 00:00:45").unwrap();
        let files = discover(&library, &[sheet.clone()], false).unwrap();
        let preview = files.paths[0].0.clone();
        drop(files);
        assert!(!preview.exists());
        assert_eq!(fs::read_dir(&library).unwrap().count(), 0);
        let files = discover(&library, &[root.clone()], false).unwrap();
        assert_eq!(files.paths.len(), 2);
        for ((path, tags), (title, artist)) in files
            .paths
            .iter()
            .zip([("Uno", "Orquesta"), ("Dos", "Otra")])
        {
            assert_eq!(tags.title.as_deref(), Some(title));
            assert_eq!(tags.artist.as_deref(), Some(artist));
            assert_eq!(
                audio::track_duration(path),
                Some(Duration::from_millis(600))
            );
        }
        let db = root.join("test.sqlite");
        catalog::seed_user_tracks(&db, &[]).unwrap();
        let (_, mut settings) = catalog::open(&db).unwrap();
        let mut review = Review::load(&settings.db, files, None).unwrap();
        for row in review.rows.iter_mut().flatten() {
            row.set_voice(true);
        }
        review.save(&mut settings.db, Language::French).unwrap();
        drop(review);
        let (catalog, _) = catalog::open(&db).unwrap();
        assert_eq!(catalog.music_tracks.len(), 2);
        for track in &catalog.music_tracks {
            let path = track.file_path.as_ref().unwrap();
            assert!(path.starts_with(&library) && path.is_file());
        }
        assert_eq!(fs::read(&album).unwrap(), original);
    }
}
