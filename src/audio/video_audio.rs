use crate::{i18n::Language, restoration::media};
use rodio::{ChannelCount, SampleRate, Source};
use std::{
    error::Error,
    io::{BufRead, BufReader, Read},
    path::Path,
    process::{Child, ChildStdout, Stdio},
    time::Duration,
};

pub(super) fn playback_error(path: &Path, lang: Language) -> &'static str {
    if !super::is_video(path) {
        return lang.tr(
            "Cannot read this audio file. Check the file and install FFmpeg in Settings → Local models.",
            "Impossible de lire ce fichier audio. Vérifiez le fichier et installez FFmpeg dans Paramètres → Modèles locaux.",
            "No se puede leer este archivo de audio. Comprueba el archivo e instala FFmpeg en Ajustes → Modelos locales.",
        );
    }
    if media::has_audio_stream(path) == Some(false) {
        return lang.tr(
            "This video has no audio track.",
            "Cette vidéo ne contient aucune piste audio.",
            "Este vídeo no contiene ninguna pista de audio.",
        );
    }
    lang.tr(
        "Cannot read the audio in this video. Check the file and install FFmpeg in Settings → Local models.",
        "Impossible de lire le son de cette vidéo. Vérifiez le fichier et installez FFmpeg dans Paramètres → Modèles locaux.",
        "No se puede leer el audio de este vídeo. Comprueba el archivo e instala FFmpeg en Ajustes → Modelos locales.",
    )
}

pub(super) fn duration(path: &Path) -> Result<Duration, Box<dyn Error>> {
    Ok(Duration::try_from_secs_f64(media::inspect(path)?.duration)?)
}

// Stream the first audio track so long videos need no temporary WAV or full
// decode before playback. Each player owns its own process and seek position.
pub(super) fn open(path: &Path, offset: Duration) -> Result<super::AudioDecoder, Box<dyn Error>> {
    let duration = duration(path)?;
    let mut cmd = media::ffmpeg()?;
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let mut child = cmd
        .args([
            "-protocol_whitelist",
            "file,pipe",
            "-f",
            super::extra_audio_demuxer(path).unwrap_or_else(|| super::video_demuxer(path)),
            "-ss",
        ])
        .arg(offset.as_secs_f64().to_string())
        .arg("-i")
        .arg(path)
        .args([
            "-map", "0:a:0", "-ac", "2", "-ar", "48000", "-f", "f32le", "pipe:1",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut audio = Audio {
        reader: BufReader::new(child.stdout.take().unwrap()),
        child,
        duration,
    };
    if audio.reader.fill_buf()?.is_empty() {
        return Err("No decoded audio".into());
    }
    Ok(Box::new(audio))
}

struct Audio {
    reader: BufReader<ChildStdout>,
    child: Child,
    duration: Duration,
}

impl Drop for Audio {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Iterator for Audio {
    type Item = f32;
    fn next(&mut self) -> Option<f32> {
        let mut bytes = [0; 4];
        self.reader.read_exact(&mut bytes).ok()?;
        Some(f32::from_le_bytes(bytes))
    }
}

impl Source for Audio {
    fn current_span_len(&self) -> Option<usize> {
        None
    }
    fn sample_rate(&self) -> SampleRate {
        SampleRate::new(48000).unwrap()
    }
    fn channels(&self) -> ChannelCount {
        ChannelCount::new(2).unwrap()
    }
    fn total_duration(&self) -> Option<Duration> {
        Some(self.duration)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio;

    #[test]
    fn additional_audio_formats_are_not_videos() {
        for ext in ["WMA", "OpUs", "ape", "WV", "ogg", "oga"] {
            let name = format!("Track.{ext}");
            assert!(audio::is_audio(Path::new(&name)));
            assert!(!audio::is_video(Path::new(&name)));
        }
        assert_eq!(
            audio::extra_audio_demuxer(Path::new("Track.APE")),
            Some("ape")
        );
        assert_eq!(
            audio::extra_audio_demuxer(Path::new("src/test_audio/tone.ogg")),
            None
        );
    }

    #[test]
    fn monkeys_audio_reads_apev2_and_seeks_inside_a_frame() {
        if crate::restoration::ffmpeg::available() != (true, true) {
            return;
        }
        // One APE 3.99 stereo silence frame, 57,600 samples per channel.
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/test_audio/silence.ape");
        assert_eq!(audio::track_tags(&path).title.as_deref(), Some("Silence"));
        assert_eq!(audio::track_duration(&path), Some(Duration::from_millis(1200)));
        let samples = audio::decoder_at(&path, Duration::from_millis(600), None).unwrap();
        assert_eq!(samples.count(), 57600);
    }

    #[test]
    fn ffmpeg_audio_tags_duration_waveform_and_seek() {
        if crate::restoration::ffmpeg::available() != (true, true) {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        for (ext, codec) in [
            ("WMA", "wmav2"),
            ("wv", "wavpack"),
            ("opus", "libopus"),
            ("OGG", "libopus"),
            ("oga", "libopus"),
        ] {
            let path = dir.path().join(format!("Test.{ext}"));
            assert!(
                media::ffmpeg()
                    .unwrap()
                    .args([
                        "-i",
                        "src/test_audio/tone.wav",
                        "-ar",
                        "48000",
                        "-c:a",
                        codec,
                        "-metadata",
                        "title=Prueba",
                        "-metadata",
                        "artist=Orquesta"
                    ])
                    .arg(&path)
                    .status()
                    .unwrap()
                    .success(),
                "{ext}"
            );
            let tags = audio::track_tags(&path);
            assert_eq!(tags.title.as_deref(), Some("Prueba"), "{ext}");
            assert_eq!(tags.artist.as_deref(), Some("Orquesta"), "{ext}");
            let duration = audio::track_duration(&path).unwrap();
            assert!(duration.abs_diff(Duration::from_millis(1200)) < Duration::from_millis(100));
            let samples = audio::decoder_at(&path, Duration::from_millis(600), None)
                .unwrap()
                .count();
            assert!(samples.abs_diff(57600) < 9600, "{ext}: {samples}");
            let analysis = audio::analyze_track(&path, false, None, &false.into()).unwrap();
            assert!(analysis.envelope.iter().any(|w| w.peak() > 0.01), "{ext}");
        }
    }

    #[test]
    fn avi_import_duration_waveform_and_seek() {
        check_audio(["avi", "AVI", "Avi"]);
    }

    #[test]
    fn mov_import_duration_waveform_and_seek() {
        check_audio(["mov", "MOV", "Mov"]);
    }

    fn check_audio(extensions: [&str; 3]) {
        for ext in extensions {
            let path = format!("Cortina.{ext}");
            assert!(audio::is_audio(Path::new(&path)));
            assert!(audio::is_video(Path::new(&path)));
        }
        if crate::restoration::ffmpeg::available() != (true, true) {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(format!("Cortina.{}", extensions[1]));
        assert!(media::ffmpeg()
            .unwrap()
            .args([
                "-f",
                "lavfi",
                "-i",
                "color=black:s=64x48:d=2",
                "-f",
                "lavfi",
                "-i",
                "anullsrc=r=44100:cl=mono:d=2",
                "-c:v",
                "mpeg4",
                "-c:a",
                "pcm_s16le"
            ])
            .arg(&path)
            .status()
            .unwrap()
            .success());
        assert_eq!(audio::track_duration(&path), Some(Duration::from_secs(2)));
        let start = Duration::from_millis(1500);
        let audio = audio::decoder_at(&path, start, None).unwrap();
        assert!(audio.count().abs_diff(48000) < 960);
        assert!(audio::analyze_track(&path, false, None, &false.into()).is_some());
    }
}
