use rune::{canvas_with, el, Color, Cycle, El, Path, Shape};
use rune_kit::Kit;
use std::f32::consts::TAU;

const FRAMES: usize = 32;
const FPS: f32 = 16.;

pub(crate) fn processing_bar(kit: &Kit, status: impl Into<String>) -> El {
    rune_kit::Progress::new(None).build(kit).label(status.into())
}

// Keep the poses on Rune's shared animation clock. Only the side view remains
// visible with reduced motion, and no application timer is needed.
fn cycle(index: usize) -> Cycle {
    const STEP: f32 = 1.0 / FRAMES as f32;
    Cycle {
        period: FRAMES as f32 / FPS,
        fps: FPS,
        phase: (index as f32 - 0.5) * STEP,
        stops: &[(0., 1.), (STEP, 1.), (STEP, 0.), (1., 0.)],
        still: if index == 0 { 1. } else { 0. },
    }
}

pub(crate) fn dancers(kit: &Kit) -> El {
    let size = kit.text_size(24.);
    let suit = Color::srgb(0xff579d);
    let dress = Color::WHITE;
    let mut indicator = el()
        .role("progressbar")
        .label(rune::labels::label(rune::Label::Loading))
        .size(size, size);
    if kit.c.bg_base.luminance() > 0.3 {
        indicator = indicator.radius(size / 2.).fill(Color::srgb(0x302032));
    }
    for i in 0..FRAMES {
        indicator = indicator.child(
            canvas_with(move |[w, h], _| pose(w.min(h), i, suit, dress))
                .absolute(0., 0.)
                .size(size, size)
                .a11y_hidden()
                .cycle(cycle(i)),
        );
    }
    indicator
}

fn pose(size: f32, index: usize, suit: Color, dress: Color) -> Shape {
    let angle = TAU * index as f32 / FRAMES as f32;
    let (depth, side) = angle.sin_cos();
    let scale = size / 24.;
    let point = |x: f32, y: f32| [(12. + x) * scale, y * scale];
    let head = |x, y, r: f32| Path::arc(point(x, y), r * scale, 0., TAU);
    let mut shape = Shape::new();

    // Project the embrace and the steps onto the horizontal axis, drawing
    // the nearer partner last as the couple turns.
    let front = if depth >= 0. { 1. } else { -1. };
    for partner in [-front, front] {
        let skirt = partner > 0.;
        let ink = if skirt { dress } else { suit };
        let x = partner * side;
        let hip = 3. * x;
        let shoulder = 2.4 * x;
        let face = 2.2 * x + 1.35 * partner * depth;
        let y = if skirt { 4.5 } else { 3. };
        let step = (2. * angle).cos();
        let foot = 9. * x + 2. * depth;
        let floor = 22. + partner * depth;
        shape = shape
            .stroke(
                [
                    point(hip, 12.),
                    point(hip - 1.5 * x, 17.),
                    point(x - depth, floor),
                ],
                1.7 * scale,
                ink,
            )
            .stroke(
                [
                    point(hip, 12.),
                    point(hip + 3. * x + depth, 17.),
                    point(foot, floor - 1. + step),
                ],
                1.6 * scale,
                ink,
            )
            .fill(
                [
                    point(shoulder - 2.5, 6.5),
                    point(shoulder + 2.5, 6.5),
                    point(hip + 1.9, 13.),
                    point(hip - 1.9, 13.),
                ],
                ink,
            )
            .fill_path(&head(face, y, 2.1), ink);
        if skirt {
            shape = shape
                .fill_path(&head(face + 2. * x, y - 0.7, 1.25), ink)
                .fill(
                    [
                        point(hip - 1.8, 11.),
                        point(hip + 1.8, 11.),
                        point(hip + 4.4 + 2. * x, 16.),
                        point(hip + x, 18.),
                        point(hip - 4.4 + 2. * x, 16.),
                    ],
                    ink,
                );
        } else {
            shape = shape.fill(
                [
                    point(face - 1., 4.),
                    point(face + 1., 4.),
                    point(shoulder + 1., 7.),
                    point(shoulder - 1., 7.),
                ],
                ink,
            );
        }
        let hand = 9. * depth;
        shape = shape.stroke(
            [
                point(shoulder, 7.3),
                point(shoulder + 6. * depth, 9.5),
                point(hand, 7.5 - 3.5 * depth.abs()),
            ],
            1.6 * scale,
            ink,
        );
        if partner == front {
            // The other arm wraps around the nearer partner's back.
            shape = shape.stroke(
                [
                    point(-shoulder, 7.),
                    point(shoulder - 3. * depth, 8.5),
                    point(shoulder, 8.),
                ],
                1.4 * scale,
                if skirt { suit } else { dress },
            );
        }
    }
    shape
}

#[test]
fn dancers_turn_and_hold_the_side_view_under_reduced_motion() {
    let mut rt = rune::Runtime::new(
        (),
        |_, _| {
            let kit = Kit::neutral(true);
            el().child(dancers(&kit).key("dance"))
        },
        (64., 64.),
        rune::Env::new(true, 2.),
    );
    rt.frame(0.);
    let capture = |rt: &mut rune::Runtime<()>| rt.capture_subtree_pixels("dance").unwrap().rgba();
    let first = capture(&mut rt);
    for i in 1..FRAMES {
        rt.frame(1. / FPS as f64);
        let pixels = capture(&mut rt);
        assert!(pixels.chunks_exact(4).any(|p| p[3] > 128), "empty pose {i}");
        assert!(first != pixels, "unchanged pose {i}");
    }
    rt.set_system_reduced_motion(true);
    rt.frame(0.5);
    let still = capture(&mut rt);
    assert!(still == first);
    rt.frame(0.5);
    assert!(capture(&mut rt) == still);
}
