//! Short, interruptible UI feedback. Audio commands never wait for a transition.
use crate::{appearance::IconButton, ui::App};
use rune::{el, text, Anim, Beat, Curve, Cx, Easing, El, Live, Sequence, Spring, Transition, Tx};
use rune_kit::Kit;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(crate) enum Mode {
    #[default]
    System,
    Full,
    Reduced,
    Off,
}

impl Mode {
    pub fn id(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Full => "full",
            Self::Reduced => "reduced",
            Self::Off => "off",
        }
    }

    pub fn read(value: Option<&str>) -> Self {
        [Self::Full, Self::Reduced, Self::Off]
            .into_iter()
            .find(|mode| Some(mode.id()) == value)
            .unwrap_or_default()
    }

    pub fn apply(self, cx: &mut Cx<App>) {
        let reduced = match self {
            Self::System => cx.system_reduced_motion(),
            Self::Full => false,
            Self::Reduced | Self::Off => true,
        };
        cx.reduced_motion(reduced);
    }

    pub fn configure(self, kit: &mut Kit) {
        if self == Self::Off {
            kit.motion.control = Spring::NONE;
            kit.motion.overlay = Spring::NONE;
            kit.motion.disclosure = Spring::NONE;
            kit.motion.hover = Some((Anim::INSTANT, Anim::INSTANT));
            kit.motion.press = kit.motion.hover;
        } else {
            kit.motion.control = Spring::new(0.17, 0.);
            kit.motion.overlay = Spring::new(0.18, 0.);
            kit.motion.disclosure = Spring::new(0.2, 0.);
            kit.motion.hover = Some((ease(0.1).into(), ease(0.1).into()));
            kit.motion.press = Some((ease(0.065).into(), ease(0.12).into()));
        }
    }
}

pub fn mode(app: &App) -> Mode {
    app.catalog
        .as_ref()
        .map(|(_, s)| s.animations)
        .unwrap_or_default()
}

pub fn ease(seconds: f32) -> Curve {
    Curve::tween(seconds, Easing::EASE_OUT)
}

pub fn button(button: El, kit: &Kit) -> El {
    if kit.motion.control == Spring::NONE {
        button.press_scale(1.)
    } else {
        button.press_scale(0.96)
    }
}

pub fn fade(view: El, duration: f32) -> El {
    view.transition(Transition::opacity())
        .transition_motion(ease(duration), ease(duration))
}

pub fn rise(view: El, distance: f32) -> El {
    view.transition(Transition::offset(0., distance).combined(Transition::opacity()))
        .transition_motion(ease(0.21), ease(0.14))
}

pub fn feedback(view: El, error: bool) -> El {
    const SHAKE: &[Beat] = &[
        Beat::new(0.),
        Beat::new(0.045).translate(-3., 0.),
        Beat::new(0.105).translate(3., 0.),
        Beat::new(0.155).translate(-1., 0.),
        Beat::new(0.2),
    ];
    const POP: &[Beat] = &[
        Beat::new(0.).scale(0.85),
        Beat::new(0.12).scale(1.19),
        Beat::new(0.25),
    ];
    view.sequence(Sequence::new(if error { SHAKE } else { POP }).release())
}

pub fn growth() -> rune::GrowthSpec {
    rune::GrowthSpec {
        spring: Spring::new(0.2, 0.),
        ..Default::default()
    }
}

// Keep the slider's track and hit area stationary while the knob responds.
pub fn slider(mut control: El, kit: &Kit) -> El {
    fn decorate(view: &mut El) {
        if view.key_ref() == Some("knob") {
            *view = std::mem::replace(view, el())
                .group_press_scale(1.18)
                .group_scale(1.08)
                .press_motion(ease(0.08), ease(0.12));
        } else {
            view.children.iter_mut().for_each(decorate);
        }
    }
    if kit.motion.control != Spring::NONE {
        decorate(&mut control);
        control = control.press_group().hover_group();
    }
    control
}

pub fn lift(view: El, moving: bool) -> El {
    let view = view
        .scale(if moving { 1.012 } else { 1. })
        .scale_motion(Spring::new(0.18, 0.06))
        .opacity_motion(ease(0.12));
    if moving {
        view.shadow(4., 12., rune::Color::BLACK.alpha(0.18))
    } else {
        view
    }
}

pub fn insertion(active: bool, kit: &Kit) -> El {
    el().w_full()
        .animated_height(if active { 12. } else { 2. }, ease(0.15))
        .opacity(if active { 1. } else { 0. })
        .opacity_motion(ease(0.1))
        .center()
        .child(el().w_full().h(2.).fill(kit.c.text_accent))
}

// Rune-kit emits the scrim and the centered dialog layer as siblings.
// Animate only its panel, keeping the hit shield fixed over the window.
pub fn overlays(layers: &mut [El]) {
    for layer in layers {
        match layer.key_ref() {
            Some(key) if key.ends_with("-layer") && layer.children.len() == 1 => {
                let panel = layer.children.pop().unwrap();
                layer.children.push(
                    panel
                        .transition(
                            Transition::scale(0.97)
                                .combined(Transition::offset(0., 8.))
                                .combined(Transition::opacity()),
                        )
                        .transition_motion(ease(0.2), ease(0.14)),
                );
            }
            Some(key) if key.ends_with("-scrim") => {
                *layer = std::mem::replace(layer, el())
                    .transition(Transition::opacity())
                    .transition_motion(ease(0.18), ease(0.14));
            }
            _ => {}
        }
    }
}

#[derive(Default)]
pub(crate) struct Addition {
    serial: u64,
    until: Option<Instant>,
    origin: Option<[f32; 4]>,
    count: usize,
}

impl Addition {
    pub fn start(&mut self, count: usize) {
        self.serial = self.serial.wrapping_add(1);
        self.until = Some(Instant::now() + Duration::from_millis(650));
        self.origin = None;
        self.count = count;
    }

    pub fn poll(&mut self, tx: &mut Tx) -> bool {
        let Some(until) = self.until else {
            return false;
        };
        if let Some(delay) = until.checked_duration_since(Instant::now()) {
            tx.wake_after(delay);
            return false;
        }
        self.until = None;
        true
    }

    pub fn pulse(&self, label: El) -> El {
        const PULSE: &[Beat] = &[Beat::new(0.), Beat::new(0.085).scale(1.08), Beat::new(0.21)];
        if self.until.is_none() {
            return label;
        }
        label
            .key(format!("received-{}", self.serial))
            .transition(Transition::none())
            .sequence(Sequence::new(PULSE).delay(0.34).release())
    }

    pub fn flight(&self, app: &App, cx: &Cx<App>) -> Option<El> {
        self.until?;
        if cx.is_reduced_motion() {
            return None;
        }
        let [x, y, w, h] = cx.window_layout("broadcast-destination")?;
        let [left, top, width, height] = self
            .origin
            .filter(|[_, _, width, height]| *width > 0. && *height > 0.)
            .or_else(|| cx.window_layout("app-page"))?;
        let (x, y) = (x + w * 0.5, y + h * 0.5);
        let dx = left + width * 0.5 - x;
        let dy = top + height * 0.5 - y;
        let kit = &app.kit;
        let card = || {
            el().size(30., 30.)
                .radius(6.)
                .fill(kit.c.bg_contrast)
                .border(1., kit.c.layer_01)
                .center()
        };
        let cover = app
            .audio
            .broadcast
            .entries
            .last()
            .filter(|_| app.active_tab != crate::catalog::Tab::Broadcast)
            .and_then(|entry| app.player_artwork(entry.orchestra_id, entry.cortina))
            .map(|art| art.size(28., 28.).clip_rounded(5.))
            .unwrap_or_else(|| {
                text("♫")
                    .font(kit.ty.body_medium)
                    .color(kit.c.text_contrast)
            });
        const ARC: &[Beat] = &[
            Beat::new(0.),
            Beat::new(0.18).translate(-16., -10.).scale(0.95),
            Beat::new(0.34).scale(0.58),
            Beat::new(0.41).scale(0.3).opacity(0.),
        ];
        Some(
            el().key(format!("flight-{}", self.serial))
                .absolute(x - 15., y - 15.)
                .size(30., 30.)
                .inert()
                .a11y_hidden()
                .enter_in_instant()
                .transition(Transition::asymmetric(
                    Transition::offset(dx, dy),
                    Transition::identity(),
                ))
                .transition_motion(Curve::tween(0.38, Easing::EASE_IN_OUT), Anim::INSTANT)
                .child(
                    el().size(30., 30.)
                        .sequence(Sequence::new(ARC))
                        .children((self.count > 1).then(|| card().absolute(4., -4.)))
                        .child(card().child(cover)),
                ),
        )
    }
}

pub fn add_button(button: IconButton, kit: &Kit, add: impl Fn(&mut App) + 'static) -> El {
    let bounds = Live::new([0.; 4]);
    let source = bounds.clone();
    button
        .on_press(move |app: &mut App| {
            let before = app.audio.addition.serial;
            add(app);
            if app.audio.addition.serial != before {
                app.audio.addition.origin = Some(source.get());
            }
        })
        .build(kit)
        .drawn_rect_into(&bounds)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn animation_flight_is_transient_and_respects_reduced_motion() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("motion.sqlite");
        crate::catalog::seed_user_tracks(&path, &[]).unwrap();
        let app = App::new(crate::catalog::open(&path));
        let mut rt = rune::App::new(crate::ui::spec())
            .init(move || app)
            .headless_runtime((1050., 800.), rune::Env::default());
        rt.frame(0.);
        rt.frame(0.3);
        assert!(rt.find("broadcast-destination").is_some());
        rt.update(|app, tx| {
            tx.animated();
            app.audio.addition.start(3);
        });
        rt.frame(0.02);
        let ([_, start, _, _], _) = rt.presented("flight-1").unwrap();
        rt.frame(0.22);
        let ([_, mid, _, _], _) = rt.presented("flight-1").unwrap();
        assert!(start > mid + 20., "{start} → {mid}");
        rt.update(|app, _| app.audio.addition.until = Some(Instant::now()));
        rt.frame(0.3);
        assert!(rt.presented("flight-1").is_none());
        rt.set_system_reduced_motion(true);
        rt.update(|app, _| app.audio.addition.start(1));
        rt.frame(0.01);
        assert!(rt.presented("flight-2").is_none());
    }
}
