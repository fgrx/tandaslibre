use rodio::{source::SeekError, ChannelCount, SampleRate, Source};
use std::{error::Error, path::Path, sync::Arc, time::Duration};
use symphonia::core::{
    audio::SampleBuffer,
    codecs::Decoder,
    errors::Error as DecodeError,
    formats::{FormatReader, SeekMode, SeekTo, Track},
    probe::ProbeResult,
    units::TimeBase,
};

// Only probe failed playback attempts. Library scans and successful previews
// should not start a subprocess for each track.
pub(super) fn playback_error(path: &Path, lang: crate::i18n::Language) -> &'static str {
    match crate::restoration::media::has_audio_stream(path) {
        Some(false) => lang.tr(
            "This MP4 has no audio track. Import a version of the video that includes sound.",
            "Ce MP4 ne contient aucune piste audio. Importez une version de la vidéo avec du son.",
            "Este MP4 no contiene ninguna pista de audio. Importa una versión del vídeo con sonido.",
        ),
        Some(true) => lang.tr(
            "The audio track in this MP4 could not be decoded. Try a version with AAC audio.",
            "La piste audio de ce MP4 est illisible. Essayez une version avec du son au format AAC.",
            "No se pudo decodificar la pista de audio de este MP4. Prueba una versión con audio AAC.",
        ),
        None => lang.tr(
            "Could not read the audio in this MP4. Check that the file includes a compatible audio track, such as AAC.",
            "Impossible de lire le son de ce MP4. Vérifiez que le fichier contient une piste audio compatible, par exemple en AAC.",
            "No se pudo leer el audio de este MP4. Comprueba que el archivo contiene una pista de audio compatible, por ejemplo AAC.",
        ),
    }
}

// Rodio's generic decoder can pass interleaved video packets to the audio
// codec and use the video timescale for seeks. Keep one audio track throughout.
pub(super) fn audio_track(probe: &ProbeResult) -> Option<&Track> {
    probe.format.tracks().iter().find(|t| {
        symphonia::default::get_codecs()
            .get_codec(t.codec_params.codec)
            .is_some()
    })
}

pub(super) fn open(path: &Path) -> Result<super::AudioDecoder, Box<dyn Error>> {
    let probe = super::probe_audio(path).ok_or("Invalid MP4")?;
    let track = audio_track(&probe).ok_or("No supported MP4 audio track")?;
    let params = &track.codec_params;
    let codec = symphonia::default::get_codecs().make(params, &Default::default())?;
    let base = params.time_base.ok_or("Missing MP4 time base")?;
    let mut source = Audio {
        id: track.id,
        base,
        duration: params.n_frames.map(|n| base.calc_time(n).into()),
        // The channel layout may only be known after decoding the first packet.
        rate: SampleRate::MIN,
        channels: ChannelCount::MIN,
        format: probe.format,
        codec,
        samples: None,
        offset: 0,
    };
    source.fill()?;
    Ok(Box::new(source))
}

struct Audio {
    id: u32,
    base: TimeBase,
    duration: Option<Duration>,
    rate: SampleRate,
    channels: ChannelCount,
    format: Box<dyn FormatReader>,
    codec: Box<dyn Decoder>,
    samples: Option<SampleBuffer<f32>>,
    offset: usize,
}

impl Audio {
    fn fill(&mut self) -> Result<(), DecodeError> {
        loop {
            let packet = self.format.next_packet()?;
            if packet.track_id() != self.id {
                continue;
            }
            let decoded = match self.codec.decode(&packet) {
                Err(DecodeError::DecodeError(_)) => continue,
                result => result?,
            };
            if decoded.frames() == 0 {
                continue;
            }
            let spec = *decoded.spec();
            self.rate = SampleRate::new(spec.rate)
                .ok_or(DecodeError::DecodeError("Invalid sample rate"))?;
            self.channels = ChannelCount::new(spec.channels.count() as u16)
                .ok_or(DecodeError::DecodeError("Invalid channel count"))?;
            if self
                .samples
                .as_ref()
                .is_none_or(|b| b.capacity() < decoded.frames() * spec.channels.count())
            {
                self.samples = Some(SampleBuffer::new(decoded.capacity() as u64, spec));
            }
            self.samples.as_mut().unwrap().copy_interleaved_ref(decoded);
            self.offset = 0;
            return Ok(());
        }
    }
}

impl Iterator for Audio {
    type Item = f32;
    fn next(&mut self) -> Option<f32> {
        if self.offset >= self.samples.as_ref()?.len() {
            self.fill().ok()?;
        }
        let value = self.samples.as_ref()?.samples()[self.offset];
        self.offset += 1;
        Some(value)
    }
}

impl Source for Audio {
    fn current_span_len(&self) -> Option<usize> {
        None
    }
    fn sample_rate(&self) -> SampleRate {
        self.rate
    }
    fn channels(&self) -> ChannelCount {
        self.channels
    }
    fn total_duration(&self) -> Option<Duration> {
        self.duration
    }

    fn try_seek(&mut self, pos: Duration) -> Result<(), SeekError> {
        let result = self
            .format
            .seek(
                SeekMode::Accurate,
                SeekTo::Time {
                    time: pos.into(),
                    track_id: Some(self.id),
                },
            )
            .map_err(|e| SeekError::Other(Arc::new(e)))?;
        self.codec.reset();
        self.fill().map_err(|e| SeekError::Other(Arc::new(e)))?;
        let delta: Duration = self
            .base
            .calc_time(result.required_ts.saturating_sub(result.actual_ts))
            .into();
        let frames = (delta.as_secs_f64() * f64::from(self.rate.get())).round() as usize;
        let skip = frames * usize::from(self.channels.get());
        if skip > 0 {
            self.nth(skip - 1);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn video_first_audio_decodes_and_seeks() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Cortina.MP4");
        let result = crate::restoration::media::ffmpeg()
            .unwrap()
            .args([
                "-f",
                "lavfi",
                "-i",
                "color=red:s=64x48:r=25:d=2",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:duration=2",
                "-c:v",
                "mpeg4",
                "-c:a",
                "aac",
            ])
            .arg(&path)
            .status();
        if matches!(&result, Err(e) if e.kind() == std::io::ErrorKind::NotFound) {
            return;
        }
        assert!(result.unwrap().success());
        assert!(super::super::is_audio(&path));
        assert!(super::super::audio_digest(&path).is_some());
        let mut audio = super::super::open_decoder(&path).unwrap();
        assert!((audio.total_duration().unwrap().as_secs_f64() - 2.).abs() < 0.05);
        let total = audio.by_ref().count();
        assert!((88200..91000).contains(&total));
        audio.try_seek(Duration::from_secs(1)).unwrap();
        assert_eq!(audio.count(), total - 44100);
        if crate::restoration::media::has_audio_stream(&path).is_none() {
            return; // FFprobe is optional.
        }
        assert_eq!(
            crate::restoration::media::has_audio_stream(&path),
            Some(true)
        );
        let silent = dir.path().join("video-only.mp4");
        assert!(crate::restoration::media::ffmpeg()
            .unwrap()
            .arg("-i")
            .arg(&path)
            .args(["-an", "-c:v", "copy"])
            .arg(&silent)
            .status()
            .unwrap()
            .success());
        let error = super::super::PlaybackSource::open(
            &silent,
            0,
            None,
            None,
            crate::i18n::Language::French,
        )
        .err()
        .unwrap();
        assert!(error.to_string().contains("aucune piste audio"), "{error}");
    }
}
