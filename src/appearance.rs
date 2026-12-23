use rune::{
    color::{hex, srgb_decode},
    Color, Shadow,
};
use rune_kit::{CheckboxColors, Hsv, Kit, PaletteFocus, PaletteSeed};

use crate::track_color::TrackColor;

mod buttons;
pub(crate) use buttons::{Button, IconButton};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Role {
    Primary,
    Secondary,
    Background,
    Surface,
    Text,
    Search,
    Form,
    Tabs,
    Cards,
    Sidebars,
    Separator,
    Alert,
    Duplicate,
    Played,
    PreviousSet,
    MainTitles,
    TabTitles,
    TangoTrack,
    ValsTrack,
    MilongaTrack,
    OtherTrack,
}

impl Role {
    pub const INTERFACE: [Self; 7] = [
        Self::Primary,
        Self::Secondary,
        Self::Background,
        Self::Surface,
        Self::Text,
        Self::MainTitles,
        Self::TabTitles,
    ];
    pub const SURFACES: [Self; 6] = [
        Self::Search,
        Self::Form,
        Self::Tabs,
        Self::Cards,
        Self::Sidebars,
        Self::Separator,
    ];
    pub const STATUS: [Self; 4] = [Self::Alert, Self::Duplicate, Self::Played, Self::PreviousSet];
    pub const TRACK_TYPES: [Self; 4] = [
        Self::TangoTrack,
        Self::ValsTrack,
        Self::MilongaTrack,
        Self::OtherTrack,
    ];

    pub fn for_musical_type(name: &str) -> Self {
        let name = name.trim();
        if name.eq_ignore_ascii_case("Tango") {
            Self::TangoTrack
        } else if name.eq_ignore_ascii_case("Vals") || name.eq_ignore_ascii_case("Valse") {
            Self::ValsTrack
        } else if name.eq_ignore_ascii_case("Milonga") {
            Self::MilongaTrack
        } else {
            Self::OtherTrack
        }
    }

    fn default_track_color(self, dark: bool) -> Color {
        match self {
            Self::TangoTrack => TrackColor::YELLOW.color(),
            Self::ValsTrack => TrackColor::FOREST.color(),
            Self::MilongaTrack => TrackColor::BORDEAUX.color(),
            _ => hex(if dark { "#53677f" } else { "#e5efff" }).unwrap(),
        }
    }

    pub const fn id(self) -> &'static str {
        match self {
            Self::Primary => "primary",
            Self::Secondary => "secondary",
            Self::Background => "background",
            Self::Surface => "surface",
            Self::Text => "text",
            Self::Search => "search",
            Self::Form => "form",
            Self::Tabs => "tabs",
            Self::Cards => "cards",
            Self::Sidebars => "sidebars",
            Self::Separator => "separator",
            Self::Alert => "alert",
            Self::Duplicate => "duplicate",
            Self::Played => "played",
            Self::PreviousSet => "previous-set",
            Self::MainTitles => "main-titles",
            Self::TabTitles => "tab-titles",
            Self::TangoTrack => "track-tango",
            Self::ValsTrack => "track-vals",
            Self::MilongaTrack => "track-milonga",
            Self::OtherTrack => "track-other",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Palette(
    [Option<[u8; 3]>; Role::INTERFACE.len() + Role::SURFACES.len() + Role::STATUS.len()
        + Role::TRACK_TYPES.len()],
);

impl Palette {
    pub fn with_defaults(mut self, dark: bool) -> Self {
        if !dark {
            for role in Self::roles() {
                self.0[role as usize].get_or_insert_with(|| {
                    let rgb: u32 = match role {
                        Role::Primary => 0xd82190,
                        Role::Secondary => 0x2e2772,
                        Role::Background => 0xf69fff,
                        Role::Surface
                        | Role::Text
                        | Role::MainTitles
                        | Role::TabTitles
                        | Role::Sidebars
                        | Role::Separator => 0x2f2567,
                        Role::Search | Role::Form => 0xffffff,
                        Role::Tabs => 0xeeeef8,
                        Role::Cards => 0xfaf3fe,
                        Role::Alert | Role::Duplicate => 0xa83634,
                        Role::Played => 0xeae7e5,
                        Role::PreviousSet => 0x934000,
                        Role::TangoTrack => 0xf8eab1,
                        Role::ValsTrack => 0xa0baaf,
                        Role::MilongaTrack => 0xc4a2ac,
                        Role::OtherTrack => 0xe5efff,
                    };
                    let [_, r, g, b] = rgb.to_be_bytes();
                    [r, g, b]
                });
            }
        }
        self
    }

    pub fn read(value: &str) -> Self {
        let mut palette = Self::default();
        let mut legacy_cortina = None;
        for (id, code) in value.split(',').filter_map(|entry| entry.split_once('=')) {
            if let Some(hsv) = Hsv::from_hex(code) {
                if id == "cortina" {
                    legacy_cortina = Some(hsv.to_srgb8());
                } else if let Some(role) = Self::roles().find(|role| role.id() == id) {
                    palette.set(role, hsv.to_srgb8());
                }
            }
        }
        // The shared setting takes over the color previously used for cortinas.
        if let Some(rgb) = legacy_cortina {
            palette.set(Role::OtherTrack, rgb);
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
        Role::INTERFACE
            .into_iter()
            .chain(Role::SURFACES)
            .chain(Role::STATUS)
            .chain(Role::TRACK_TYPES)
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

    pub fn text_color(self, role: Role, background: Color, fallback: Color) -> Color {
        self.color(role)
            .map_or(fallback, |color| readable_tint(color, background))
    }

    pub fn track_background(self, role: Role, dark: bool) -> Color {
        self.color(role)
            .unwrap_or_else(|| role.default_track_color(dark))
    }

    pub fn build(self, dark: bool) -> (Kit, BroadcastColors) {
        let [bg, fg, accent, surface, cortina_border, played, previous_set] = if dark {
            [
                "#21191c", "#f6e9e4", "#eea0b3", "#302328", "#79adf3", "#302e30",
                "#ffb170",
            ]
        } else {
            [
                "#f7f1e9", "#302323", "#782b42", "#fffaf4", "#3c73c5", "#eae7e5",
                "#934000",
            ]
        }
        .map(|code| hex(code).unwrap());
        let page = self.color(Role::Background).unwrap_or(bg);
        let tab = self.color(Role::Tabs).unwrap_or(page);
        let preferred_ink = self.color(Role::Text).unwrap_or(fg);
        let seed = PaletteSeed {
            bg: page,
            fg: readable_ink(preferred_ink, page),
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
        kit.c.submit_fg = readable_ink(preferred_ink, seed.accent);
        kit.c.submit_icon = kit.c.submit_fg;
        if kit.c.submit_fg.luminance() > seed.accent.luminance() {
            kit.c.submit_highlight = Color::BLACK.alpha(0.20);
        }
        kit.c.submit_hover = feedback_ink(kit.c.submit_fg, seed.accent).alpha(0.12);
        if self.color(Role::Primary).is_some() {
            kit.c.bg_contrast = seed.accent;
            kit.c.text_contrast = kit.c.submit_fg;
            kit.c.contrast_hover = feedback_ink(kit.c.text_contrast, seed.accent).alpha(0.10);
            kit.c.contrast_pressed = feedback_ink(kit.c.text_contrast, seed.accent).alpha(0.20);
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
        let custom_cortina = self.color(Role::OtherTrack);
        let broadcast = BroadcastColors {
            duplicate,
            cortina: self.track_background(Role::OtherTrack, dark),
            cortina_border: custom_cortina.map_or(cortina_border, |color| {
                color.mix(readable_ink(seed.fg, color), 0.35)
            }),
            played: self.color(Role::Played).unwrap_or(played),
            previous_set: self.color(Role::PreviousSet).unwrap_or(previous_set),
        };
        (self.on_surface(&kit, tab), broadcast)
    }

    pub fn on_surface(self, kit: &Kit, surface: Color) -> Kit {
        let mut kit = kit.clone();
        let c = &mut kit.c;
        let preferred = self.color(Role::Text).unwrap_or_else(|| {
            hex(if kit.dark { "#f6e9e4" } else { "#302323" }).unwrap()
        });
        c.text_base = readable_ink(preferred, surface);
        c.text_strong = c.text_base;
        let muted = |ink| {
            if contrast(ink, surface) >= 4.5
                && (ink.luminance() > surface.luminance())
                    == (c.text_base.luminance() > surface.luminance())
            {
                ink
            } else {
                let blended = c.text_base.mix(surface, 0.18);
                if contrast(blended, surface) >= 4.5 {
                    blended
                } else {
                    c.text_base
                }
            }
        };
        c.text_muted = muted(c.text_muted);
        c.text_faint = muted(c.text_faint);
        c.text_weak = c.text_muted;
        c.icon_base = c.text_base;
        c.icon_muted = c.text_muted;
        c.icon_faint = c.text_faint;
        c.icon_weaker = c.text_faint;
        c.std_text = c.text_base;
        c.std_icon = c.icon_muted;
        c.std_icon_strong = c.icon_base;
        c.text_accent = readable_tint(c.bg_accent, surface);
        c.icon_accent = c.text_accent;
        c.border_focus = c.text_accent;
        for state in [&mut c.danger, &mut c.warning, &mut c.success, &mut c.info] {
            state.fg = readable_tint(state.fg, surface);
            state.icon = readable_tint(state.icon, surface);
        }
        let feedback = feedback_ink(c.text_base, surface);
        c.hover = feedback.alpha(0.06);
        c.pressed = feedback.alpha(0.10);
        let checked_fill = c.text_accent;
        kit.metrics.checkbox = Some(CheckboxColors {
            fill: checked_fill,
            border: checked_fill,
            mark: readable_ink(Color::WHITE, checked_fill),
            ..CheckboxColors::kit(&kit)
        });
        kit
    }

    pub fn on_field(self, panel: &Kit, background: Color) -> Kit {
        let surface = panel.c.layer_01;
        let mut kit = self.on_surface(panel, background);
        kit.c.bg_base = background;
        if contrast(background, surface) < 3.0 {
            // Rune paints the input elevation at rest and uses its own focus and error rings.
            kit.elevation = kit.elevation.with_input(vec![Shadow {
                spread: 1.0,
                color: contrasting_tint(surface, surface, 3.0),
                ..Shadow::default()
            }]);
        }
        kit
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

pub(crate) fn contrast(ink: Color, surface: Color) -> f32 {
    let (a, b) = (ink.luminance(), surface.luminance());
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

pub(crate) fn readable_ink(preferred: Color, surface: Color) -> Color {
    if contrast(preferred, surface) >= 4.5 {
        preferred
    } else if contrast(Color::BLACK, surface) >= contrast(Color::WHITE, surface) {
        Color::BLACK
    } else {
        Color::WHITE
    }
}

pub(crate) fn readable_tint(color: Color, surface: Color) -> Color {
    contrasting_tint(color, surface, 4.5)
}

pub(crate) fn contrasting_tint(color: Color, surface: Color, minimum: f32) -> Color {
    if contrast(color, surface) >= minimum {
        return color;
    }
    let ink = readable_ink(color, surface);
    // Keep as much of the status/accent hue as the contrast allows.
    let (mut low, mut high) = (0.0, 1.0);
    for _ in 0..8 {
        let mix = (low + high) / 2.0;
        if contrast(color.mix(ink, mix), surface) >= minimum {
            high = mix;
        } else {
            low = mix;
        }
    }
    color.mix(ink, high)
}

fn feedback_ink(ink: Color, surface: Color) -> Color {
    if contrast(ink, surface.mix(ink, 0.20)) >= 4.5 {
        ink
    } else if ink.luminance() > surface.luminance() {
        Color::BLACK
    } else {
        Color::WHITE
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn light_primary_buttons_keep_white_labels_readable() {
        let (kit, _) = Palette::default().with_defaults(false).build(false);
        let c = &kit.c;
        assert_eq!(c.text_contrast, Color::WHITE);
        assert!(contrast(c.text_contrast, c.bg_contrast) >= 4.5);
        for overlay in [c.contrast_hover, c.contrast_pressed] {
            let fill = c.bg_contrast.mix(overlay.alpha(1.0), overlay.a);
            assert!(contrast(c.text_contrast, fill) >= 4.5);
        }
    }

    #[test]
    fn old_palette_entries_and_new_surface_overrides_round_trip() {
        let mut palette = Palette::read("primary=#fedcba,surface=#202327,text=#ffffff,played=#404448");
        for (index, role) in Role::SURFACES.into_iter().enumerate() {
            palette.set(role, [32 * index as u8, 0, 255]);
        }
        assert_eq!(Palette::read(&palette.encode()), palette);
        let (kit, _) = palette.build(false);
        assert_eq!(kit.c.layer_01, hex("#202327").unwrap());
        assert_eq!(kit.c.bg_icon_button_contrast, hex("#fedcba").unwrap());
    }

    #[test]
    fn musical_type_defaults_and_legacy_cortina_color() {
        let defaults = Palette::default();
        let legacy = Palette::read("cortina=#497eb2,track-other=#7850aa");
        let saved = Palette::read("track-other=#7850aa");
        for (dark, cortina_hex) in [(false, "#e5efff"), (true, "#53677f")] {
            let palette = defaults.with_defaults(dark);
            for role in Role::TRACK_TYPES {
                assert_eq!(
                    palette.track_background(role, dark),
                    defaults.track_background(role, dark)
                );
            }
            let cortina = hex(cortina_hex).unwrap();
            assert_eq!(defaults.track_background(Role::OtherTrack, dark), cortina);
            assert_eq!(defaults.build(dark).1.cortina, cortina);
            assert_eq!(
                defaults.track_background(Role::TangoTrack, dark),
                TrackColor::YELLOW.color()
            );
            assert_eq!(
                defaults.track_background(Role::MilongaTrack, dark),
                TrackColor::BORDEAUX.color()
            );
            assert_eq!(saved.build(dark).1.cortina, hex("#7850aa").unwrap());
            assert_eq!(
                legacy.track_background(Role::OtherTrack, dark),
                hex("#497eb2").unwrap()
            );
            assert_eq!(legacy.build(dark).1.cortina, hex("#497eb2").unwrap());
        }
        assert_eq!(legacy.encode(), "track-other=#497eb2");
    }

    #[test]
    fn neighboring_surfaces_keep_opposite_text_colors() {
        let palette = Palette::read("tabs=#111219,cards=#ece3d1,text=#fff5dd,primary=#767676");
        let (kit, _) = palette.build(false);
        let tabs = palette.color(Role::Tabs).unwrap();
        let cards = palette.color(Role::Cards).unwrap();
        let card = palette.on_surface(&kit, cards);
        assert!(kit.c.text_base.luminance() > tabs.luminance());
        assert!(card.c.text_base.luminance() < cards.luminance());
        for (kit, surface) in [(&kit, tabs), (&card, cards)] {
            for ink in [kit.c.text_base, kit.c.text_muted, kit.c.text_faint, kit.c.text_accent] {
                assert!(contrast(ink, surface) >= 4.5);
            }
        }
        assert!(contrast(kit.c.submit_fg, kit.c.bg_icon_button_contrast) >= 4.5);
    }

    #[test]
    fn checked_boxes_keep_a_visible_mark_on_track_backgrounds() {
        for dark in [false, true] {
            for (colors, background) in [
                ("primary=#832783,text=#322263", "#dbe7fa"),
                ("primary=#832783,text=#322263", "#832783"),
                ("primary=#000000,text=#757575", "#777777"),
            ] {
                let palette = Palette::read(colors);
                let (kit, _) = palette.build(dark);
                for surface in [
                    hex(background).unwrap(),
                    palette.track_background(Role::OtherTrack, dark),
                ] {
                    let row = palette.on_surface(&kit, surface);
                    let checked = row.metrics.checkbox.unwrap();
                    let hovered = checked.fill.mix(row.c.hover.alpha(1.0), row.c.hover.a);
                    assert!(contrast(checked.fill, surface) >= 4.5);
                    assert!(contrast(checked.mark, checked.fill) >= 4.5);
                    assert!(contrast(checked.mark, hovered) >= 3.0);
                }
            }
        }
    }

    #[test]
    fn fields_have_a_visible_edge_when_they_match_the_panel() {
        let palette = Palette::read("tabs=#eeeef8,form=#ffffff");
        let (mut panel, _) = palette.build(false);
        panel.c.layer_01 = palette.color(Role::Tabs).unwrap();
        let field = palette.on_field(&panel, palette.color(Role::Form).unwrap());
        let edge = &field.elevation.input()[0];
        assert!(edge.spread >= 1.0);
        assert!(contrast(edge.color, panel.c.layer_01) >= 3.0);
        assert!(contrast(field.c.text_faint, field.c.bg_base) >= 4.5);
    }
}
