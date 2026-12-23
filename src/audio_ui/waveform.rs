use crate::{appearance::contrasting_tint, audio::WaveformWindow, i18n::Language};
use rune::{canvas_with, row, text, Color, El, Path, Shape};
use rune_kit::Kit;
use std::sync::Arc;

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
