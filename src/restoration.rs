//! Music-only adaptation of PerfectSound's local signal diagnostic and restoration.
mod blocks;
mod download;
pub(crate) mod ffmpeg;
pub(crate) mod diagnostic;
pub(crate) mod media;
pub(crate) mod models;
mod runtime;
pub(crate) mod speech;
pub(crate) use media::Render;
mod spectral;
use crate::i18n::Language;
use blocks::blocks;
use std::{
    fs, io,
    path::{Path, PathBuf},
    time::SystemTime,
};

pub(crate) fn badge(lang: Language) -> &'static str {
    lang.tr("Restored", "Restauré", "Restaurado")
}

#[derive(Default)]
pub(crate) struct Version {
    pub copy: Option<PathBuf>,
    pub prefer: bool,
    pub replaced: bool,
}
impl Version {
    pub fn from_row(row: &rusqlite::Row, i: usize) -> rusqlite::Result<Self> {
        Ok(Self {
            copy: row.get::<_, Option<String>>(i)?.map(Into::into),
            prefer: row.get(i + 1)?,
            replaced: row.get(i + 2)?,
        })
    }
    pub fn chosen(&self) -> Option<&Path> {
        self.copy
            .as_deref()
            .filter(|p| self.prefer && crate::audio::local_file_available(p))
    }
    pub fn restored(&self) -> bool {
        self.replaced || self.chosen().is_some()
    }
}

pub fn stamp(path: &Path) -> io::Result<(u64, SystemTime)> {
    let m = fs::metadata(path)?;
    Ok((m.len(), m.modified()?))
}

pub fn render(source: &Path, settings: media::music::Settings) -> anyhow::Result<Render> {
    let track = media::inspect(source)?;
    let audio = track
        .audio
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("No audio stream"))?;
    let (codec, sample_rate, channels) = (audio.codec.clone(), audio.sample_rate, audio.channels);
    let mut render = media::music::render(track, settings, |_| {})?;
    for (i, v) in render.versions.iter_mut().enumerate() {
        let Some(master) = &v.master else { continue };
        let wav = render.work.path().join(format!("export-{i}.wav"));
        media::checked(
            media::ffmpeg()?
                .arg("-i")
                .arg(master)
                .arg("-i")
                .arg(source)
                .args(["-map", "0:a:0", "-map_metadata", "1", "-c:a", "pcm_s24le"])
                .arg(&wav),
        )?;
        fs::remove_file(master)?;
        let mp3 = render.work.path().join(format!("export-{i}.mp3"));
        let mut encoder = media::ffmpeg()?;
        encoder
            .arg("-i")
            .arg(&wav)
            .args(["-map", "0:a:0", "-c:a", "libmp3lame", "-b:a", "320k"]);
        if !matches!(sample_rate, 32_000 | 44_100 | 48_000) {
            encoder.args(["-ar", "44100"]);
        }
        if channels > 2 {
            encoder.args(["-ac", "2"]);
        }
        match media::checked(encoder.arg(&mp3)) {
            Ok(_) => v.mp3 = Some(mp3),
            Err(error) => crate::diagnostics::error("audio.restoration", error),
        }
        v.replacement = source.extension().and_then(|ext| {
            if ext.eq_ignore_ascii_case("mp3") {
                return v.mp3.clone();
            }
            let out = render
                .work
                .path()
                .join(format!("replacement-{i}"))
                .with_extension(ext);
            let codec = match codec.as_str() {
                "mp3" => "libmp3lame",
                "vorbis" => "libvorbis",
                c => c,
            };
            media::checked(
                media::ffmpeg()
                    .ok()?
                    .arg("-i")
                    .arg(&wav)
                    .arg("-i")
                    .arg(source)
                    .args([
                        "-map",
                        "0:a:0",
                        "-map",
                        "1:v?",
                        "-map_metadata",
                        "1",
                        "-c:v",
                        "copy",
                        "-c:a",
                        codec,
                    ])
                    .arg(&out),
            )
            .ok()?;
            crate::audio::track_duration(&out).map(|_| out)
        });
        v.master = Some(wav);
    }

    Ok(render)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires FFmpeg and installed BEATs, SQUIM models"]
    fn local_diagnosis_produces_playable_comparison_tracks() -> anyhow::Result<()> {
        let work = tempfile::tempdir()?;
        let path = work.path().join("test.wav");
        media::checked(
            media::ffmpeg()?
                .args([
                    "-f",
                    "lavfi",
                    "-i",
                    "sine=frequency=330:sample_rate=44100:duration=2",
                ])
                .arg(&path),
        )?;
        assert!(models::installed());
        let result = diagnostic::analyze(&media::inspect(&path)?, true, Language::English, |_| {})?;
        assert!(result.used_models, "{:?}", result.model_error);
        let render = render(&path, result.music[1])?;
        assert_eq!(render.versions.len(), 4);
        for v in &render.versions {
            assert!(
                crate::audio::track_duration(&v.preview)
                    .unwrap()
                    .as_secs_f64()
                    > 1.9
            );
            assert!(!v.wave.is_empty());
            assert_eq!(
                v.master.is_some(),
                !matches!(
                    v.kind,
                    media::VersionKind::Original | media::VersionKind::RemovedNoise
                )
            );
        }
        Ok(())
    }
}
