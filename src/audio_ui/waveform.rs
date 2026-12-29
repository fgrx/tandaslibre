use crate::{
    appearance::contrasting_tint,
    audio::{Waveform, WaveformWindow},
    i18n::Language,
    ui::App,
};
use rune::{canvas_with, col, row, text, Color, El, Path, Shape};
use rune_kit::Kit;
use std::{path::Path as FilePath, sync::Arc, time::Duration};

#[derive(Default)]
pub(crate) struct CandidateTimeline {
    wave: Option<Waveform>,
    scrub: Option<Duration>,
}

pub(crate) fn poll_candidates<'a>(
    files: impl Iterator<Item = (&'a FilePath, &'a mut CandidateTimeline)>,
    waker: &Option<rune::Waker>,
    tx: &mut rune::Tx,
) -> bool {
    let mut changed = false;
    let mut loading = 0;
    for (path, timeline) in files {
        let wave = timeline
            .wave
            .get_or_insert_with(|| Waveform::start(path, false, None, waker.clone()));
        changed |= wave.poll(tx);
        if wave.loading() {
            loading += 1;
            if loading == 2 {
                break;
            }
        }
    }
    changed
}

impl CandidateTimeline {
    pub(crate) fn view(
        &self,
        app: &App,
        kit: &Kit,
        prefix: &'static str,
        index: usize,
        lookup: impl Fn(&mut App) -> Option<&mut Self> + 'static,
    ) -> El {
        const HEIGHT: f32 = 40.;
        let lang = app.language();
        let Some(wave) = &self.wave else {
            return pending(kit, lang, true).h(HEIGHT);
        };
        let Some(analysis) = wave.result.as_ref().filter(|a| !a.duration.is_zero()) else {
            return pending(kit, lang, wave.loading()).h(HEIGHT);
        };
        let duration = analysis.duration;
        let path = wave.path.clone();
        let position = self
            .scrub
            .or_else(|| app.audio.candidate_position(&path))
            .unwrap_or_default()
            .min(duration);
        let canvas = view(
            kit,
            lang,
            analysis.envelope.clone(),
            position.as_secs_f32() / duration.as_secs_f32(),
            HEIGHT,
            0.,
            peak_scale(&analysis.envelope),
        )
        .key(format!("{prefix}-waveform-{index}"))
        .cursor(rune::Cursor::Pointer)
        .on_drag(move |app: &mut App, drag, _| {
            let Some(timeline) = lookup(app) else { return };
            if !timeline
                .wave
                .as_ref()
                .is_some_and(|wave| wave.matches(&path, None))
            {
                return;
            }
            if drag.cancelled() || drag.w <= 0. {
                timeline.scrub = None;
                return;
            }
            let target = duration
                .mul_f64(f64::from((drag.x / drag.w).clamp(0., 1.)))
                .min(duration.saturating_sub(Duration::from_millis(1)));
            if drag.phase != rune::Phase::Up {
                timeline.scrub = Some(target);
                return;
            }
            timeline.scrub = None;
            if let Ok((_, settings)) = &app.catalog {
                app.audio.candidate_preview(&path, settings, Some(target));
            }
        });
        let clock_len = super::duration_label(Some(duration)).len();
        let clock = super::duration_label(Some(position));
        row()
            .w_full()
            .center_y()
            .gap(8.)
            .child(col().grow(1.).min_w(0.).child(canvas))
            .child(
                text(format!("{clock:>clock_len$}"))
                    .font(kit.ty.ui.mono())
                    .color(kit.c.text_base)
                    .key(format!("{prefix}-clock-{index}")),
            )
    }
}

pub(crate) const PLAYER_HEIGHT: f32 = 26.0;
// Half the diameter of the mini slider's knob.
pub(crate) const MINI_INSET: f32 = 6.0;

pub(crate) fn peak_scale(samples: &[WaveformWindow]) -> f32 {
    // Keep quiet recordings legible without making near-silence fill the display.
    samples
        .iter()
        .map(|sample| sample.peak())
        .fold(0.10, f32::max)
}

pub(crate) fn pending(kit: &Kit, lang: Language, loading: bool) -> El {
    let status = if loading {
        lang.tr(
            "Analyzing waveform…",
            "Analyse de la forme d’onde…",
            "Analizando la forma de onda…",
        )
    } else {
        lang.tr(
            "Waveform unavailable",
            "Forme d’onde indisponible",
            "Forma de onda no disponible",
        )
    };
    row()
        .w_full()
        .h(PLAYER_HEIGHT)
        .center_y()
        .justify_center()
        .gap(6.)
        .children(loading.then(|| crate::loading::dancers(kit)))
        .child(
            text(status)
                .font(kit.ty.ui_compact)
                .color(kit.c.text_muted)
                .truncate(),
        )
}

pub(crate) fn view(
    kit: &Kit,
    lang: Language,
    samples: Arc<[WaveformWindow]>,
    progress: f32,
    height: f32,
    inset: f32,
    peak_scale: f32,
) -> El {
    let surface = kit.c.layer_01;
    let played = contrasting_tint(kit.c.text_accent, surface, 3.0);
    let remaining = contrasting_tint(kit.c.text_muted.mix(played, 0.18), surface, 3.0);
    let progress = progress.clamp(0.0, 1.0);
    canvas_with(move |[width, height], scale| {
        let travel = width - 2.0 * inset;
        if travel <= 0.0 || samples.is_empty() {
            return Shape::new();
        }
        let columns = samples.len().min(travel.ceil() as usize);
        let step = travel / columns as f32;
        let center = height / 2.0;
        let half_pixel = 0.5 / scale;
        let amplitude = (center - half_pixel).max(0.0) / peak_scale;
        let mut points = Vec::with_capacity(columns + 2);
        for column in 0..columns {
            let range = column * samples.len() / columns..(column + 1) * samples.len() / columns;
            let sample = samples[range]
                .iter()
                .copied()
                .fold(WaveformWindow::default(), WaveformWindow::merge);
            let rms = sample.rms() * amplitude;
            let up = sample.max * amplitude;
            let down = -sample.min * amplitude;
            points.push(Column {
                x: inset + step * (column as f32 + 0.5),
                bands: [
                    [center - up.max(half_pixel), center + down.max(half_pixel)],
                    [center - rms.min(up), center + rms.min(down)],
                ],
            });
        }
        points.insert(
            0,
            Column {
                x: inset,
                ..points[0]
            },
        );
        points.push(Column {
            x: inset + travel,
            ..points[columns]
        });

        let shape = Shape::new();
        if progress <= 0.0 {
            return fill(shape, &points, remaining);
        }
        if progress >= 1.0 {
            return fill(shape, &points, played);
        }
        // Both fills share the same interpolated edge, exactly at the seek position.
        let split = inset + progress * travel;
        let right = points
            .partition_point(|point| point.x < split)
            .clamp(1, points.len() - 1);
        let before = points[right - 1];
        let after = points[right];
        let fraction = (split - before.x) / (after.x - before.x);
        let edge = Column {
            x: split,
            bands: std::array::from_fn(|band| {
                std::array::from_fn(|side| {
                    let start = before.bands[band][side];
                    start + (after.bands[band][side] - start) * fraction
                })
            }),
        };
        let mut unplayed = points.split_off(right);
        points.push(edge);
        if edge.x < after.x {
            unplayed.insert(0, edge);
        }
        let shape = fill(shape, &unplayed, remaining);
        fill(shape, &points, played)
    })
    .w_full()
    .h(height)
    .role("image")
    .label(lang.tr(
        "Audio waveform",
        "Forme d’onde audio",
        "Forma de onda de audio",
    ))
}

#[derive(Clone, Copy)]
struct Column {
    x: f32,
    bands: [[f32; 2]; 2],
}

fn fill(mut shape: Shape, points: &[Column], color: Color) -> Shape {
    for (band, color) in [color, color.mix(Color::WHITE, 0.28)]
        .into_iter()
        .enumerate()
    {
        let polygon: Vec<_> = points
            .iter()
            .map(|point| [point.x, point.bands[band][0]])
            .chain(
                points
                    .iter()
                    .rev()
                    .map(|point| [point.x, point.bands[band][1]]),
            )
            .collect();
        shape = shape.fill_path(&Path::new().polygon(polygon), color);
    }
    shape
}
