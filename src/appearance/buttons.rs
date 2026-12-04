use rune::{Color, El, Icon, TextStyle, Tx};
use rune_kit::{ButtonVariant, ControlSize, IconButtonVariant, Kit, State};

use super::{feedback_ink, readable_ink, readable_tint};

// Rune uses the surrounding text color for neutral buttons. Resolve their ink
// separately, since the user's button and panel backgrounds can be opposites.
fn neutral_kit(kit: &Kit) -> Kit {
    let mut kit = kit.clone();
    let c = &mut kit.c;
    c.text_base = readable_ink(c.text_base, c.bg_button_neutral);
    c.danger.fg = readable_tint(c.danger.fg, c.bg_button_neutral);
    c.warning.fg = readable_tint(c.warning.fg, c.bg_button_neutral);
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
            self.inner = self.inner.on_press_tx(f);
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
        label_with(render: impl FnOnce(TextStyle, Color) -> El + 'static),
        state(state: State),
    );

    pub fn variant(mut self, variant: ButtonVariant) -> Self {
        self.inner = self.inner.variant(variant);
        self.variant = variant;
        self
    }

    pub fn build(self, kit: &Kit) -> El {
        if matches!(
            self.variant,
            ButtonVariant::Neutral | ButtonVariant::Danger | ButtonVariant::Warning
        ) {
            self.inner.build(&neutral_kit(kit))
        } else if self.variant == ButtonVariant::Contrast {
            let mut kit = kit.clone();
            if kit.c.text_contrast.luminance() > kit.c.bg_contrast.luminance() {
                kit.c.white = Color::BLACK;
            }
            self.inner.build(&kit)
        } else {
            self.inner.build(kit)
        }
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
        if matches!(self.variant, IconButtonVariant::Neutral) {
            self.inner.build(&neutral_kit(kit))
        } else {
            self.inner.build(kit)
        }
    }
}
