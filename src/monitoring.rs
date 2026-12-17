use crate::{audio::Playback, catalog::Settings};
use rodio::{
    cpal::{
        self,
        traits::{DeviceTrait, HostTrait, StreamTrait},
    },
    ChannelCount, SampleRate, Source,
};
use rune::Tx;
use rune_kit::NumberFieldState;
use std::{
    sync::{
        atomic::{AtomicU32, Ordering::Relaxed},
        mpsc, Arc,
    },
    time::{Duration, Instant},
};
use sysinfo::{Components, Gpus, System};

pub(crate) struct Metered<S>(pub S, pub Arc<AtomicU32>);

impl<S: Source> Iterator for Metered<S> {
    type Item = f32;
    fn next(&mut self) -> Option<f32> {
        let sample = self.0.next()?;
        // Positive IEEE floats have the same ordering as their unsigned bits.
        let bits = sample.abs().to_bits();
        if bits > self.1.load(Relaxed) && sample.is_finite() {
            self.1.fetch_max(bits, Relaxed);
        }
        Some(sample)
    }
}

impl<S: Source> Source for Metered<S> {
    fn current_span_len(&self) -> Option<usize> {
        self.0.current_span_len()
    }
    fn channels(&self) -> ChannelCount {
        self.0.channels()
    }
    fn sample_rate(&self) -> SampleRate {
        self.0.sample_rate()
    }
    fn total_duration(&self) -> Option<Duration> {
        self.0.total_duration()
    }
}

#[derive(Default, Debug, PartialEq)]
pub(crate) struct Stats {
    pub cpu: Option<f32>,
    pub gpu: Option<f32>,
    pub ram: Option<f32>,
    pub temperature: Option<f32>,
}

struct Worker<T> {
    data: mpsc::Receiver<T>,
    // Disconnecting this sender stops the worker, even during a long wait.
    _stop: mpsc::Sender<()>,
}

fn worker<T: Send + 'static>(
    run: impl FnOnce(mpsc::Sender<T>, mpsc::Receiver<()>) + Send + 'static,
) -> Worker<T> {
    let (send, data) = mpsc::channel();
    let (_stop, stop) = mpsc::channel();
    std::thread::spawn(move || run(send, stop));
    Worker { data, _stop }
}

fn system_monitor(send: mpsc::Sender<Stats>, stop: mpsc::Receiver<()>) {
    let Ok(mut system) = System::new() else {
        return;
    };
    system.refresh_cpu_usage();
    let mut gpus = Gpus::new().ok();
    let mut sensors = Components::new().ok();
    if !matches!(
        stop.recv_timeout(sysinfo::MINIMUM_CPU_UPDATE_INTERVAL),
        Err(mpsc::RecvTimeoutError::Timeout)
    ) {
        return;
    }
    loop {
        system.refresh_cpu_usage();
        system.refresh_memory();
        if let Some(list) = &mut sensors {
            list.refresh(true);
        }
        let temperature = sensors
            .iter()
            .flat_map(|list| list.iter())
            .filter(|sensor| {
                let label = sensor.label().to_lowercase();
                [
                    "cpu",
                    "pacc",
                    "eacc",
                    "core ",
                    "coretemp",
                    "package id",
                    "tctl",
                    "tdie",
                ]
                .iter()
                .any(|name| label.contains(name))
                    && !label.contains("gpu")
            })
            .filter_map(|s| s.temperature())
            .filter(|t| (0.0..=130.0).contains(t))
            .reduce(f32::max);
        let gpu = gpus.as_mut().and_then(|list| {
            list.refresh(true);
            list.iter().filter_map(|gpu| gpu.usage()).reduce(f32::max)
        });
        let total = system.total_memory();
        let stats = Stats {
            cpu: (!system.cpus().is_empty()).then(|| system.global_cpu_usage()),
            ram: (total > 0).then(|| system.used_memory() as f32 * 100.0 / total as f32),
            gpu,
            temperature,
        };
        if send.send(stats).is_err()
            || !matches!(
                stop.recv_timeout(Duration::from_secs(2)),
                Err(mpsc::RecvTimeoutError::Timeout)
            )
        {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weighting_matches_reference_tones() {
        for rate in [44100, 48000] {
            for (frequency, expected) in [(100.0, -19.1), (1000.0, 0.0), (4000.0, 1.0)] {
                let mut filter = Weighting::new(rate);
                let power: f64 = (0..rate)
                    .map(|i| {
                        let phase = std::f64::consts::TAU * frequency * i as f64 / rate as f64;
                        filter.apply(phase.sin()).powi(2)
                    })
                    .sum();
                assert!(((2.0 * power / rate as f64).log10() * 10.0 - expected).abs() < 0.3);
            }
        }
    }

    #[test]
    fn peak_preserves_samples_and_detects_negative_overload() {
        let peak = Arc::default();
        let source = rodio::buffer::SamplesBuffer::new(
            rodio::nz!(1),
            rodio::nz!(48000),
            vec![0.4, -1.2, 0.1],
        );
        let samples: Vec<_> = Metered(source, Arc::clone(&peak)).collect();
        assert_eq!(samples, [0.4, -1.2, 0.1]);
        assert_eq!(f32::from_bits(peak.load(Relaxed)), 1.2);
    }

    #[test]
    #[ignore = "requires live hardware"]
    fn hardware_snapshot() {
        let sampler = worker(system_monitor);
        let stats = sampler.data.recv_timeout(Duration::from_secs(5)).unwrap();
        eprintln!("{stats:?}");
        assert!(stats.cpu.is_some() && stats.ram.is_some());
    }

    #[test]
    fn wizard_uses_the_entered_reading_and_saves_it_for_this_microphone() {
        use crate::{
            catalog,
            ui::{self, App},
        };
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("monitor.sqlite");
        catalog::seed_user_tracks(&path, &[]).unwrap();
        let app = App::new(catalog::open(&path));
        let mut rt = rune::App::new(ui::spec())
            .init(move || app)
            .headless_runtime((800.0, 620.0), rune::Env::default());
        let click = |rt: &mut rune::Runtime<App>, key: &str| {
            let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.3);
        };
        rt.frame(0.0);
        click(&mut rt, "t-broadcast");
        rt.update(|app, _| {
            let m = &mut app.audio.broadcast.monitor;
            m.input = Some(Input {
                level: Arc::default(),
                last_sample: Instant::now(),
                key: "test_mic".into(),
                name: "Studio".into(),
            });
            m.raw = Some(-32.0);
            m.start_calibration();
        });
        rt.frame(0.3);
        click(&mut rt, "room-next");
        assert!(rt.state.audio.broadcast.monitor.reading().is_none());
        click(&mut rt, "room-reference");
        rt.paste("76,5");
        rt.frame(0.3);
        click(&mut rt, "room-calibrate");
        let m = &rt.state.audio.broadcast.monitor;
        assert!(m.dialog.is_none());
        assert_eq!(m.offset, Some(108.5));
        assert_eq!(
            read(&rt.state.catalog.as_ref().unwrap().1, "test_mic"),
            m.offset
        );
        click(&mut rt, "room-settings");
        assert!(rt.find("room-threshold").is_some());
    }
}

// Bilinear transform of the six analogue A-weighting poles. Four zeros at
// DC and two at Nyquist, normalized to unity at 1 kHz.
struct Weighting {
    poles: [f64; 6],
    state: [f64; 6],
    gain: f64,
}

impl Weighting {
    fn new(rate: u32) -> Self {
        let k = rate as f64 / std::f64::consts::PI;
        let poles =
            [20.599, 20.599, 107.653, 737.862, 12194.217, 12194.217].map(|f| (k - f) / (k + f));
        let cos = (2000.0 / k).cos();
        let mut gain = 1.0;
        for (i, p) in poles.iter().enumerate() {
            let sign = if i < 4 { -1.0 } else { 1.0 };
            gain *= ((1.0 + p * p - 2.0 * p * cos) / (2.0 + 2.0 * sign * cos)).sqrt();
        }
        Self {
            poles,
            gain,
            state: [0.0; 6],
        }
    }

    fn apply(&mut self, mut x: f64) -> f64 {
        for i in 0..6 {
            let y = x + self.state[i];
            self.state[i] = self.poles[i] * y + if i < 4 { -x } else { x };
            x = y;
        }
        x * self.gain
    }
}

struct Input {
    level: Arc<AtomicU32>,
    last_sample: Instant,
    key: String,
    name: String,
}

fn input_stream<T: cpal::SizedSample + Copy>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    level: Arc<AtomicU32>,
) -> Result<cpal::Stream, cpal::BuildStreamError>
where
    f32: cpal::FromSample<T>,
{
    let rate = config.sample_rate;
    let channels = usize::from(config.channels);
    let mut weighting = Weighting::new(rate);
    let mut power = 0.0;
    let mut frames = 0;
    let mut average = None;
    let failed = level.clone();
    device.build_input_stream(
        config,
        move |data: &[T], _| {
            // First channel only: never mix opposite polarities. Smooth power
            // over approximately one second without retaining audio samples.
            for &sample in data.iter().step_by(channels) {
                let y = weighting.apply(f64::from(cpal::Sample::to_sample::<f32>(sample)));
                power += y * y;
                frames += 1;
                if frames >= rate / 10 {
                    let mean = power / f64::from(frames);
                    let smooth = average.map_or(mean, |old: f64| 0.9 * old + 0.1 * mean);
                    average = Some(smooth);
                    level.store(
                        ((10.0 * smooth.max(1e-12).log10()) as f32).to_bits(),
                        Relaxed,
                    );
                    power = 0.0;
                    frames = 0;
                }
            }
        },
        move |_| failed.store(f32::INFINITY.to_bits(), Relaxed),
        None,
    )
}

fn microphone(send: mpsc::Sender<Input>, stop: mpsc::Receiver<()>) {
    let Some(device) = cpal::default_host().default_input_device() else {
        return;
    };
    let Ok(config) = device.default_input_config() else {
        return;
    };
    let Ok(id) = device.id() else { return };
    let name = device
        .description()
        .map(|d| d.name().to_owned())
        .unwrap_or_default();
    let key = format!("room_calibration_{id}_{}", config.sample_rate());
    let level = Arc::new(AtomicU32::new(f32::NAN.to_bits()));
    let stream = match config.sample_format() {
        cpal::SampleFormat::F32 => input_stream::<f32>(&device, &config.config(), level.clone()),
        cpal::SampleFormat::I16 => input_stream::<i16>(&device, &config.config(), level.clone()),
        cpal::SampleFormat::U16 => input_stream::<u16>(&device, &config.config(), level.clone()),
        cpal::SampleFormat::I32 => input_stream::<i32>(&device, &config.config(), level.clone()),
        _ => return,
    };
    let Ok(stream) = stream else { return };
    if stream.play().is_ok()
        && send
            .send(Input {
                level,
                key,
                name,
                last_sample: Instant::now(),
            })
            .is_ok()
    {
        let _ = stop.recv();
    }
}

fn read(settings: &Settings, key: &str) -> Option<f32> {
    settings
        .db
        .query_row("SELECT value FROM settings WHERE key=?1", [key], |r| {
            r.get::<_, String>(0)
        })
        .ok()?
        .parse::<f32>()
        .ok()
        .filter(|v| v.is_finite())
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum MicDialog {
    Prepare,
    Measure,
    Settings,
}

#[derive(Default)]
pub(crate) struct Monitor {
    system: Option<Worker<Stats>>,
    mic: Option<Worker<Input>>,
    input: Option<Input>,
    next: Option<Instant>,
    pub stats: Stats,
    pub peak: Option<f32>,
    pub raw: Option<f32>,
    pub offset: Option<f32>,
    pub failed: bool,
    pub dialog: Option<MicDialog>,
    prompted: bool,
    pub threshold: f32,
    pub limit_field: NumberFieldState,
    pub reference: rune::TextEdit,
}

impl Monitor {
    pub fn load(&mut self, settings: &Settings) {
        self.threshold = read(settings, "room_threshold")
            .unwrap_or(85.0)
            .clamp(40.0, 120.0);
        self.limit_field = NumberFieldState::new(Some(self.threshold.into()));
    }

    pub fn enabled(&self) -> bool {
        self.mic.is_some()
    }
    pub fn name(&self) -> &str {
        self.input.as_ref().map_or("", |i| &i.name)
    }

    pub fn toggle(&mut self) {
        self.dialog = None;
        self.failed = false;
        self.input = None;
        self.raw = None;
        self.offset = None;
        self.mic = self.mic.is_none().then(|| worker(microphone));
    }

    pub fn start_calibration(&mut self) {
        self.prompted = true;
        self.reference = rune::TextEdit::new("");
        self.dialog = Some(MicDialog::Prepare);
    }

    pub fn reading(&self) -> Option<f32> {
        self.reference
            .text
            .trim()
            .replace(',', ".")
            .parse::<f32>()
            .ok()
            .filter(|v| (20.0..=140.0).contains(v))
    }

    pub fn calibrate(&mut self, settings: &Settings) -> rusqlite::Result<()> {
        if let (Some(input), Some(raw), Some(reference)) = (&self.input, self.raw, self.reading()) {
            let offset = reference - raw;
            settings.write(&input.key, &offset.to_string())?;
            self.offset = Some(offset);
            self.dialog = None;
        }
        Ok(())
    }

    pub fn poll(
        &mut self,
        visible: bool,
        playback: &Playback,
        settings: &Settings,
        tx: &mut Tx,
    ) -> bool {
        if !visible {
            self.system = None;
            self.next = None;
            if self.enabled() {
                self.toggle();
            }
            return false;
        }
        let now = Instant::now();
        if let Some(next) = self.next.filter(|t| *t > now) {
            tx.wake_after(next - now);
            return false;
        }
        if self.system.is_none() {
            self.stats = Stats::default();
            self.system = Some(worker(system_monitor));
            playback.take_peak();
        }
        let interval = Duration::from_millis(125);
        self.next = Some(now + interval);
        tx.wake_after(
            if self.enabled() || playback.playing.is_some() || self.stats.cpu.is_none() {
                interval
            } else {
                Duration::from_secs(2)
            },
        );
        let before = (self.peak, self.raw, self.failed, self.offset);
        let mut changed = false;
        if let Some(stats) = self.system.as_ref().and_then(|w| w.data.try_iter().last()) {
            changed = self.stats != stats;
            self.stats = stats;
        }
        let peak = playback.take_peak();
        self.peak = (peak > 0.0).then(|| 20.0 * peak.log10());
        if let Some(mic) = &self.mic {
            match mic.data.try_recv() {
                Ok(input) => {
                    self.offset = read(settings, &input.key);
                    self.input = Some(input);
                    if self.offset.is_none() && !self.prompted {
                        self.start_calibration();
                    }
                    changed = true;
                }
                Err(mpsc::TryRecvError::Disconnected) => self.failed = true,
                _ => {}
            }
            if let Some(input) = &mut self.input {
                let level = f32::from_bits(input.level.swap(f32::NAN.to_bits(), Relaxed));
                if level.is_finite() {
                    input.last_sample = now;
                    self.raw = (level > -120.0).then_some(level);
                }
                self.failed |= level.is_infinite()
                    || now.duration_since(input.last_sample) > Duration::from_secs(2);
            }
            if self.failed {
                self.toggle();
                self.failed = true;
            }
        }
        changed || before != (self.peak, self.raw, self.failed, self.offset)
    }
}
