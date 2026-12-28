use super::{decoder_at, Playback, Settings};
use crate::karaoke;
use rodio::{ChannelCount, SampleRate, Source};
use std::{
    error::Error,
    ops::Range,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU8, Ordering},
        Arc,
    },
    time::Duration,
};

pub(super) struct Voice {
    backing: PathBuf,
    level: Arc<AtomicU8>,
}

impl Voice {
    pub(super) fn load(settings: &Settings, backing: &Path) -> Option<Self> {
        Some(Self {
            backing: backing.to_owned(),
            level: Arc::new(AtomicU8::new(karaoke::voice_level(settings, backing)?)),
        })
    }
}

impl Playback {
    pub(crate) fn set_voice_level(&self, backing: &Path, level: u8) {
        if let Some(voice) = self.voice.as_ref().filter(|v| v.backing == backing) {
            voice.level.store(level, Ordering::Relaxed);
        }
    }
}

pub(super) fn mix(
    backing: impl Source + Send + 'static,
    voice: Option<&Voice>,
    position: Duration,
    range: Option<&Range<Duration>>,
) -> Result<Box<dyn Source + Send>, Box<dyn Error>> {
    let Some(voice) = voice else {
        return Ok(Box::new(backing));
    };
    let vocals = decoder_at(&karaoke::vocals(&voice.backing), position, range)?;
    if vocals.channels() != backing.channels() || vocals.sample_rate() != backing.sample_rate() {
        return Err("Incompatible karaoke stems".into());
    }
    Ok(Box::new(Mix {
        gain: f32::from(voice.level.load(Ordering::Relaxed)) / 100.,
        step: 1.
            / (0.005 * backing.sample_rate().get() as f32 * f32::from(backing.channels().get())),
        backing,
        vocals,
        level: voice.level.clone(),
    }))
}

struct Mix<B, V> {
    backing: B,
    vocals: V,
    level: Arc<AtomicU8>,
    gain: f32,
    step: f32,
}

impl<B: Source, V: Source> Iterator for Mix<B, V> {
    type Item = f32;
    fn next(&mut self) -> Option<f32> {
        let sample = self.backing.next()?;
        // Consume both stems even when muted. Ramp changes to avoid clicks.
        let vocal = self.vocals.next().unwrap_or_default();
        let target = f32::from(self.level.load(Ordering::Relaxed)) / 100.;
        self.gain += (target - self.gain).clamp(-self.step, self.step);
        Some(sample + self.gain * vocal)
    }
}

impl<B: Source, V: Source> Source for Mix<B, V> {
    fn current_span_len(&self) -> Option<usize> {
        self.backing.current_span_len()
    }
    fn channels(&self) -> ChannelCount {
        self.backing.channels()
    }
    fn sample_rate(&self) -> SampleRate {
        self.backing.sample_rate()
    }
    fn total_duration(&self) -> Option<Duration> {
        self.backing.total_duration()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rodio::buffer::SamplesBuffer;

    #[test]
    fn karaoke_stems_seek_together_inside_a_trimmed_range() -> Result<(), Box<dyn Error>> {
        check_seek("flac", include_bytes!("../test_audio/tone.flac"))?;
        check_seek("mp3", include_bytes!("../test_audio/tone.mp3"))
    }

    fn check_seek(extension: &str, tone: &[u8]) -> Result<(), Box<dyn Error>> {
        let dir = tempfile::tempdir()?;
        let backing = dir.path().join(format!("Test - karaoke version.{extension}"));
        std::fs::write(&backing, tone)?;
        std::fs::write(karaoke::vocals(&backing), tone)?;
        let voice = Voice {
            backing,
            level: Arc::new(AtomicU8::new(30)),
        };
        let range = Duration::from_millis(13)..Duration::from_millis(150);
        let pos = Duration::from_millis(31);
        let decode = || decoder_at(&voice.backing, pos, Some(&range));
        let mut mixed = mix(decode()?, Some(&voice), pos, Some(&range))?;
        let mut reference = decode()?;
        for _ in 0..512 {
            assert!((mixed.next().unwrap() - reference.next().unwrap() * 1.3).abs() < 1e-6);
        }
        Ok(())
    }

    #[test]
    fn karaoke_live_levels_keep_the_backing_and_vocal_clock() {
        let samples = |data: Vec<f32>| SamplesBuffer::new(rodio::nz!(2), rodio::nz!(44100), data);
        let level = Arc::new(AtomicU8::new(0));
        let mut mix = Mix {
            backing: samples(vec![0.25; 12]),
            vocals: samples(vec![
                0., 0., 0.1, 0.1, 0.2, 0.2, 0.3, 0.3, 0.4, 0.4, 0.5, 0.5,
            ]),
            level: level.clone(),
            step: 1.,
            gain: 0.,
        };
        for (i, n) in [0, 10, 20, 30, 100, 0].into_iter().enumerate() {
            level.store(n, Ordering::Relaxed);
            for _ in 0..2 {
                let expected = 0.25 + i as f32 * f32::from(n) / 1000.;
                assert!((mix.next().unwrap() - expected).abs() < 1e-6);
            }
        }
        assert_eq!(mix.next(), None);
    }
}
