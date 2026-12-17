use rodio::{ChannelCount, Sample, SampleRate, Source};
use std::{
    sync::{
        atomic::{AtomicU32, Ordering},
        Arc,
    },
    time::Duration,
};

pub(crate) const MAX_GAIN: i8 = 12;

#[derive(Clone, Default)]
pub(crate) struct Equalizer {
    gains: Arc<AtomicU32>,
    // The output EQ is a separate filter applied after the track EQ.
    output: Option<Arc<AtomicU32>>,
    pub(crate) broadcast_peak: Option<Arc<AtomicU32>>,
}

impl Equalizer {
    pub(crate) fn for_playback(track: [i8; 3], output: Option<[i8; 3]>) -> Self {
        let mut eq = Self::default();
        eq.set(track);
        if let Some(gains) = output {
            let output_eq = Self::default();
            output_eq.set(gains);
            eq.output = Some(output_eq.gains);
            eq.broadcast_peak = Some(Arc::default());
        }
        eq
    }

    pub(crate) fn output_stage(&self) -> Option<Self> {
        self.output.as_ref().map(|gains| Self {
            gains: gains.clone(),
            output: None,
            broadcast_peak: None,
        })
    }

    pub(crate) fn set(&self, gains: [i8; 3]) {
        let [bass, mid, treble] = gains.map(|gain| gain as u8);
        self.gains.store(
            u32::from_le_bytes([bass, mid, treble, 0]),
            Ordering::Relaxed,
        );
    }

    fn gains(&self) -> [f64; 3] {
        let [bass, mid, treble, _] = self.gains.load(Ordering::Relaxed).to_le_bytes();
        [bass, mid, treble].map(|gain| f64::from(gain as i8))
    }
}

pub(crate) struct Equalized<S> {
    source: S,
    equalizer: Equalizer,
    rate: u32,
    channel: usize,
    history: Vec<[FilterState; 3]>,
    filters: [Biquad; 3],
    gains: [f64; 3],
    frames_until_update: u32,
}

impl<S: Source> Equalized<S> {
    pub(crate) fn new(source: S, equalizer: Equalizer) -> Self {
        let mut equalized = Self {
            history: vec![[FilterState::default(); 3]; usize::from(source.channels().get())],
            rate: source.sample_rate().get(),
            source,
            gains: equalizer.gains(),
            equalizer,
            channel: 0,
            filters: [Biquad::IDENTITY; 3],
            frames_until_update: 0,
        };
        equalized.filters = Biquad::bands(equalized.rate, equalized.gains);
        equalized
    }

    fn update_frame(&mut self) {
        let channels = usize::from(self.source.channels().get());
        let rate = self.source.sample_rate().get();
        if self.rate != rate || self.history.len() != channels {
            self.history.resize(channels, [FilterState::default(); 3]);
            self.history.fill([FilterState::default(); 3]);
            self.rate = rate;
            self.filters = Biquad::bands(rate, self.gains);
            self.frames_until_update = 0;
        }
        if self.frames_until_update == 0 {
            // Update gains in small steps to avoid an abrupt change during playback.
            let target = self.equalizer.gains();
            if self.gains != target {
                for (gain, target) in self.gains.iter_mut().zip(target) {
                    let delta = target - *gain;
                    *gain = if delta.abs() < 0.05 {
                        target
                    } else {
                        *gain + delta * 0.25
                    };
                }
                self.filters = Biquad::bands(rate, self.gains);
            }
            self.frames_until_update = (rate / 1000).max(1);
        }
        self.frames_until_update -= 1;
    }
}

impl<S: Source> Iterator for Equalized<S> {
    type Item = Sample;

    fn next(&mut self) -> Option<Sample> {
        let sample = self.source.next()?;
        if self.channel == 0 {
            self.update_frame();
        }
        let channels = self.history.len();
        let history = &mut self.history[self.channel];
        self.channel = (self.channel + 1) % channels;
        let mut output = f64::from(sample);
        for (filter, state) in self.filters.iter().zip(history) {
            output = filter.apply(output, state);
        }
        Some(output as Sample)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.source.size_hint()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rodio::buffer::SamplesBuffer;

    #[test]
    fn bands_change_their_target_frequencies_without_leaking_between_channels() {
        const RATE: SampleRate = rodio::nz!(48_000);
        for (band, frequency) in [40.0, 1000.0, 14_000.0].into_iter().enumerate() {
            let samples: Vec<_> = (0..RATE.get())
                .flat_map(|frame| {
                    let phase =
                        std::f64::consts::TAU * frequency * f64::from(frame) / f64::from(RATE.get());
                    [(0.1 * phase.sin()) as Sample, 0.0]
                })
                .collect();
            let flat = Equalized::new(
                SamplesBuffer::new(rodio::nz!(2), RATE, samples.clone()),
                Equalizer::default(),
            );
            assert!(flat.eq(samples.iter().copied()));

            for gain in [-12, 12] {
                let mut gains = [0; 3];
                gains[band] = gain;
                let equalizer = Equalizer::default();
                let source = SamplesBuffer::new(rodio::nz!(2), RATE, samples.clone());
                let mut wet = Equalized::new(source, equalizer.clone());
                assert!(wet.by_ref().take(2).eq(samples.iter().take(2).copied()));
                equalizer.set(gains);
                let mut dry_energy = 0.0;
                let mut wet_energy = 0.0;
                for (index, (wet, dry)) in wet
                    .zip(samples.iter().copied().skip(2))
                    .enumerate()
                    .skip(RATE.get() as usize)
                {
                    if index % 2 == 0 {
                        dry_energy += dry * dry;
                        wet_energy += wet * wet;
                    } else {
                        assert_eq!(wet, 0.0);
                    }
                }
                let measured_db = 10.0 * (wet_energy / dry_energy).log10();
                assert!(
                    (measured_db - f32::from(gain)).abs() < 1.0,
                    "band {band}: {measured_db} dB"
                );
            }
        }
    }
}

impl<S: Source> Source for Equalized<S> {
    fn current_span_len(&self) -> Option<usize> {
        self.source.current_span_len()
    }

    fn channels(&self) -> ChannelCount {
        self.source.channels()
    }

    fn sample_rate(&self) -> SampleRate {
        self.source.sample_rate()
    }

    fn total_duration(&self) -> Option<Duration> {
        self.source.total_duration()
    }
}

#[derive(Clone, Copy, Default)]
struct FilterState {
    z1: f64,
    z2: f64,
}

#[derive(Clone, Copy)]
struct Biquad {
    b: [f64; 3],
    a: [f64; 2],
}

impl Biquad {
    const IDENTITY: Self = Self {
        b: [1.0, 0.0, 0.0],
        a: [0.0; 2],
    };

    fn bands(rate: u32, gains: [f64; 3]) -> [Self; 3] {
        let [bass, mid, treble] = gains;
        [
            Self::shelf(rate, 180.0, bass, false),
            Self::peak(rate, 1000.0, mid),
            Self::shelf(rate, 4500.0, treble, true),
        ]
    }

    fn normalized(b: [f64; 3], [a0, a1, a2]: [f64; 3]) -> Self {
        Self {
            b: b.map(|value| value / a0),
            a: [a1 / a0, a2 / a0],
        }
    }

    fn angle(rate: u32, frequency: f64) -> (f64, f64) {
        let rate = f64::from(rate);
        (std::f64::consts::TAU * frequency.min(rate * 0.45) / rate).sin_cos()
    }

    // Audio EQ Cookbook biquads: peaking Q = 0.8, shelving slope = 1.
    fn peak(rate: u32, frequency: f64, gain: f64) -> Self {
        if gain == 0.0 {
            return Self::IDENTITY;
        }
        let (sin, cos) = Self::angle(rate, frequency);
        let amplitude = 10.0_f64.powf(gain / 40.0);
        let alpha = sin / (2.0 * 0.8);
        Self::normalized(
            [1.0 + alpha * amplitude, -2.0 * cos, 1.0 - alpha * amplitude],
            [1.0 + alpha / amplitude, -2.0 * cos, 1.0 - alpha / amplitude],
        )
    }

    fn shelf(rate: u32, frequency: f64, gain: f64, high: bool) -> Self {
        if gain == 0.0 {
            return Self::IDENTITY;
        }
        let (sin, cos) = Self::angle(rate, frequency);
        let amplitude = 10.0_f64.powf(gain / 40.0);
        let slope = (2.0 * amplitude).sqrt() * sin;
        let sum = amplitude + 1.0;
        let difference = amplitude - 1.0;
        let sign = if high { 1.0 } else { -1.0 };
        Self::normalized(
            [
                amplitude * (sum + sign * difference * cos + slope),
                -2.0 * sign * amplitude * (difference + sign * sum * cos),
                amplitude * (sum + sign * difference * cos - slope),
            ],
            [
                sum - sign * difference * cos + slope,
                2.0 * sign * (difference - sign * sum * cos),
                sum - sign * difference * cos - slope,
            ],
        )
    }

    fn apply(self, input: f64, state: &mut FilterState) -> f64 {
        if self.b == Self::IDENTITY.b {
            *state = FilterState::default();
            return input;
        }
        let output = self.b[0] * input + state.z1;
        state.z1 = self.b[1] * input - self.a[0] * output + state.z2;
        state.z2 = self.b[2] * input - self.a[1] * output;
        output
    }
}
