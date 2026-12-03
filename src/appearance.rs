use rune::{
    color::{hex, srgb_decode},
    Color,
};
use rune_kit::{Hsv, Kit, PaletteFocus, PaletteSeed};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Role {
    Primary,
    Secondary,
    Background,
    Surface,
    Text,
    Alert,
    Duplicate,
    Cortina,
    Played,
    PreviousSet,
}

impl Role {
    pub const INTERFACE: [Self; 5] = [
        Self::Primary,
        Self::Secondary,
        Self::Background,
        Self::Surface,
        Self::Text,
    ];
    pub const STATUS: [Self; 5] = [
        Self::Alert,
        Self::Duplicate,
        Self::Cortina,
        Self::Played,
        Self::PreviousSet,
    ];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Primary => "primary",
            Self::Secondary => "secondary",
            Self::Background => "background",
            Self::Surface => "surface",
            Self::Text => "text",
            Self::Alert => "alert",
            Self::Duplicate => "duplicate",
            Self::Cortina => "cortina",
            Self::Played => "played",
            Self::PreviousSet => "previous-set",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Palette([Option<[u8; 3]>; Role::INTERFACE.len() + Role::STATUS.len()]);

impl Palette {
    pub fn read(value: &str) -> Self {
        let mut palette = Self::default();
        for (id, code) in value.split(',').filter_map(|entry| entry.split_once('=')) {
            if let Some(role) = Self::roles().find(|role| role.id() == id) {
                if let Some(hsv) = Hsv::from_hex(code) {
                    palette.set(role, hsv.to_srgb8());
                }
            }
        }
        palette
    }

    pub fn encode(self) -> String {
        Self::roles()
            .filter_map(|role| {
                let [r, g, b] = self.0[role as usize]?;
                Some(format!("{}=#{r:02x}{g:02x}{b:02x}", role.id()))
            })
            .collect::<Vec<_>>()
            .join(",")
    }

    fn roles() -> impl Iterator<Item = Role> {
        Role::INTERFACE.into_iter().chain(Role::STATUS)
    }

    pub fn set(&mut self, role: Role, rgb: [u8; 3]) {
        self.0[role as usize] = Some(rgb);
    }

    pub fn color(self, role: Role) -> Option<Color> {
        self.0[role as usize].map(|rgb| {
            let [r, g, b] = rgb.map(|byte| srgb_decode(f32::from(byte) / 255.0));
            Color { r, g, b, a: 1.0 }
        })
    }

    pub fn build(self, dark: bool) -> (Kit, BroadcastColors) {
        let [bg, fg, accent, surface, cortina, cortina_border, played, previous_set] = if dark {
            [
                "#21191c", "#f6e9e4", "#eea0b3", "#302328", "#233c59", "#79adf3", "#302e30",
                "#ffb170",
            ]
        } else {
            [
                "#f7f1e9", "#302323", "#782b42", "#fffaf4", "#dceaff", "#3c73c5", "#eae7e5",
                "#934000",
            ]
        }
        .map(|code| hex(code).unwrap());
        let seed = PaletteSeed {
            bg: self.color(Role::Background).unwrap_or(bg),
            fg: self.color(Role::Text).unwrap_or(fg),
            accent: self.color(Role::Primary).unwrap_or(accent),
        };
        let mut kit = Kit::from_palette_focus(seed, PaletteFocus::Accent);
        let duplicate = self.color(Role::Duplicate).unwrap_or_else(|| {
            if kit.dark == dark {
                kit.c.danger.fg
            } else {
                Kit::neutral(dark).c.danger.fg
            }
        });
        // Selecting unusual background/text colors must not change which palette is active.
        kit.dark = dark;
        kit.c.layer_01 = self.color(Role::Surface).unwrap_or(surface);
        kit.c.bg_icon_button_contrast = seed.accent;
        if self.color(Role::Primary).is_some() {
            kit.c.bg_contrast = seed.accent;
            kit.c.text_contrast = readable_ink(seed.bg, seed.accent);
            kit.c.submit_fg = kit.c.text_contrast;
            kit.c.submit_icon = kit.c.text_contrast;
        }
        if let Some(surface) = self.color(Role::Surface) {
            kit.c.surface_weak = surface;
            kit.c.surface_raised = surface;
            kit.c.surface_raised_base = surface;
        }
        if let Some(secondary) = self.color(Role::Secondary) {
            kit.c.bg_button_neutral = secondary;
        }
        if let Some(alert) = self.color(Role::Alert) {
            kit.c.danger.fg = alert;
            kit.c.danger.icon = alert;
            kit.c.danger.bg = kit.c.layer_01.mix(alert, 0.12);
            kit.c.danger.border = kit.c.layer_01.mix(alert, 0.35);
        }
        let custom_cortina = self.color(Role::Cortina);
        let broadcast = BroadcastColors {
            duplicate,
            cortina: custom_cortina.unwrap_or(cortina),
            cortina_border: custom_cortina.map_or(cortina_border, |color| {
                color.mix(readable_ink(seed.fg, color), 0.35)
            }),
            played: self.color(Role::Played).unwrap_or(played),
            previous_set: self.color(Role::PreviousSet).unwrap_or(previous_set),
        };
        (kit, broadcast)
    }

    pub fn low_contrast(self, kit: &Kit, broadcast: BroadcastColors) -> bool {
        let c = &kit.c;
        let pairs = [
            (Role::Text, Role::Background, c.text_base, c.page),
            (Role::Text, Role::Surface, c.text_base, c.layer_01),
            (
                Role::Text,
                Role::Secondary,
                c.text_base,
                c.bg_button_neutral,
            ),
            (Role::Primary, Role::Background, c.text_accent, c.page),
            (Role::Primary, Role::Surface, c.text_accent, c.layer_01),
            (Role::Alert, Role::Surface, c.danger.fg, c.layer_01),
            (
                Role::Alert,
                Role::Secondary,
                c.danger.fg,
                c.bg_button_neutral,
            ),
            (
                Role::Duplicate,
                Role::Surface,
                broadcast.duplicate,
                c.layer_01,
            ),
            (
                Role::PreviousSet,
                Role::Surface,
                broadcast.previous_set,
                c.layer_01,
            ),
            (Role::Text, Role::Cortina, c.text_base, broadcast.cortina),
            (Role::Text, Role::Played, c.text_muted, broadcast.played),
        ];
        pairs.into_iter().any(|(fg, bg, ink, surface)| {
            (self.color(fg).is_some() || self.color(bg).is_some()) && contrast(ink, surface) < 4.5
        })
    }
}

#[derive(Clone, Copy)]
pub(crate) struct BroadcastColors {
    pub duplicate: Color,
    pub cortina: Color,
    pub cortina_border: Color,
    pub played: Color,
    pub previous_set: Color,
}

pub(crate) fn settings_key(dark: bool) -> &'static str {
    if dark {
        "palette_dark"
    } else {
        "palette_light"
    }
}

fn contrast(ink: Color, surface: Color) -> f32 {
    let (a, b) = (ink.luminance(), surface.luminance());
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

fn readable_ink(preferred: Color, surface: Color) -> Color {
    if contrast(preferred, surface) >= 4.5 {
        preferred
    } else if contrast(Color::BLACK, surface) >= contrast(Color::WHITE, surface) {
        Color::BLACK
    } else {
        Color::WHITE
    }
}
