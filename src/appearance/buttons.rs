use rune::{Color, El, Icon, TextStyle, Tx};
use rune_kit::{ButtonVariant, ControlSize, IconButtonVariant, Kit, State};

use super::{feedback_ink, readable_ink};

// Rune gives these variants the same fill. Put status colors on the button
// surface and resolve its ink independently of the surrounding panel.
fn neutral_kit(kit: &Kit, variant: ButtonVariant) -> Kit {
    let mut kit = kit.clone();
    let c = &mut kit.c;
    c.bg_button_neutral = match variant {
        ButtonVariant::Danger => c.danger.fg,
        ButtonVariant::Warning => c.warning.fg,
        _ => c.bg_button_neutral,
    };
    c.text_base = readable_ink(c.text_base, c.bg_button_neutral);
    c.danger.fg = c.text_base;
    c.warning.fg = c.text_base;
    let feedback = feedback_ink(c.text_base, c.bg_button_neutral);
    c.hover = feedback.alpha(0.06);
    c.pressed = feedback.alpha(0.10);
    kit
}

macro_rules! forward {
    ($($method:ident($value:ident: $ty:ty)),* $(,)?) => {
        $(
            pub fn $method(mut self, $value: $ty) -> Self {
                self.inner = self.inner.$method($value);
                self
            }
        )*
    };
}

macro_rules! common_methods {
    () => {
        forward!(
            control_size(size: ControlSize),
            disabled(disabled: bool),
            expanded(open: bool),
            help(text: impl Into<String>),
        );

        pub fn on_press<S: 'static>(mut self, f: impl Fn(&mut S) + 'static) -> Self {
            self.inner = self.inner.on_press(f);
            self
        }

        pub fn on_press_tx<S: 'static>(mut self, f: impl Fn(&mut S, &mut Tx) + 'static) -> Self {
            self.inner = self.inner.on_press(f);
            self
        }
    };
}

pub(crate) struct Button {
    inner: rune_kit::Button,
    variant: ButtonVariant,
}

impl Button {
    pub fn new(label: impl Into<String>) -> Self {
        Self {
            inner: rune_kit::Button::new(label),
            variant: ButtonVariant::Neutral,
        }
    }

    common_methods!();
    forward!(
        icon(icon: &'static Icon),
        trailing_with(render: impl FnMut(Color) -> El + 'static),
        label_with(render: impl FnOnce(TextStyle, Color) -> El + 'static),
        state(state: State),
    );

    pub fn variant(mut self, variant: ButtonVariant) -> Self {
        self.inner = self.inner.variant(variant);
        self.variant = variant;
        self
    }

    pub fn build(self, kit: &Kit) -> El {
        let button = if matches!(
            self.variant,
            ButtonVariant::Neutral | ButtonVariant::Danger | ButtonVariant::Warning
        ) {
            self.inner.build(&neutral_kit(kit, self.variant))
        } else if self.variant == ButtonVariant::Contrast {
            let mut kit = kit.clone();
            if kit.c.text_contrast.luminance() > kit.c.bg_contrast.luminance() {
                kit.c.white = Color::BLACK;
            }
            self.inner.build(&kit)
        } else {
            self.inner.build(kit)
        };
        crate::motion::button(button, kit)
    }
}

pub(crate) struct IconButton {
    inner: rune_kit::IconButton,
    variant: IconButtonVariant,
}

impl IconButton {
    pub fn new(icon: &'static Icon) -> Self {
        Self {
            inner: rune_kit::IconButton::new(icon),
            variant: IconButtonVariant::Neutral,
        }
    }

    common_methods!();
    forward!(
        label(text: impl Into<String>),
        shortcut(text: impl Into<String>),
    );

    pub fn variant(mut self, variant: IconButtonVariant) -> Self {
        self.inner = self.inner.variant(variant);
        self.variant = variant;
        self
    }

    pub fn build(self, kit: &Kit) -> El {
        let button = if matches!(self.variant, IconButtonVariant::Neutral) {
            self.inner.build(&neutral_kit(kit, ButtonVariant::Neutral))
        } else {
            self.inner.build(kit)
        };
        crate::motion::button(button, kit)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::appearance::{contrast, Palette};

    #[test]
    fn status_buttons_use_a_contrasting_label_on_the_status_fill() {
        for dark in [false, true] {
            for palette in [
                Palette::default().with_defaults(dark),
                Palette::read("secondary=#2e2772,alert=#767676,tabs=#ffffff,text=#ffffff"),
            ] {
                let (kit, _) = palette.build(dark);
                for (variant, status) in [
                    (ButtonVariant::Danger, kit.c.danger.fg),
                    (ButtonVariant::Warning, kit.c.warning.fg),
                ] {
                    let button = neutral_kit(&kit, variant);
                    let fill = button.c.bg_button_neutral;
                    let ink = match variant {
                        ButtonVariant::Danger => button.c.danger.fg,
                        _ => button.c.warning.fg,
                    };
                    assert_eq!(fill, status);
                    assert!(contrast(ink, fill) >= 4.5);
                    for overlay in [button.c.hover, button.c.pressed] {
                        assert!(contrast(ink, fill.mix(overlay.alpha(1.0), overlay.a)) >= 4.5);
                    }
                }
            }
        }
    }
}
