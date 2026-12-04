use crate::{appearance::Button, i18n::Language, ui::App};
use rune::{col, color::hex, el, row, text, Color, El, HasPopup};
use rune_kit::{ButtonVariant, ControlSize, Kit, Placement, Popover};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct TrackColor {
    pub id: &'static str,
    code: &'static str,
    names: [&'static str; 3],
}

impl TrackColor {
    const fn new(id: &'static str, code: &'static str, names: [&'static str; 3]) -> Self {
        Self { id, code, names }
    }

    pub const BORDEAUX: Self =
        Self::new("bordeaux", "#782b42", ["Burgundy", "Bordeaux", "Burdeos"]);
    pub const FOREST: Self = Self::new(
        "forest",
        "#286349",
        ["Forest green", "Vert forêt", "Verde bosque"],
    );
    pub const YELLOW: Self = Self::new(
        "yellow",
        "#f0d04e",
        ["Sun yellow", "Jaune soleil", "Amarillo sol"],
    );
    pub const VIOLET: Self = Self::new("violet", "#7850aa", ["Violet", "Violet", "Violeta"]);

    const ALL: [Self; 16] = [
        Self::BORDEAUX,
        Self::new(
            "cherry",
            "#b82f46",
            ["Cherry red", "Rouge cerise", "Rojo cereza"],
        ),
        Self::new("coral", "#f18378", ["Coral", "Corail", "Coral"]),
        Self::new(
            "raspberry",
            "#d34d90",
            ["Raspberry pink", "Rose framboise", "Rosa frambuesa"],
        ),
        Self::YELLOW,
        Self::new("amber", "#e7a337", ["Amber", "Ambre", "Ámbar"]),
        Self::new("orange", "#ed791d", ["Orange", "Orange", "Naranja"]),
        Self::new("copper", "#a75231", ["Copper", "Cuivre", "Cobre"]),
        Self::FOREST,
        Self::new(
            "apple",
            "#a1c852",
            ["Apple green", "Vert pomme", "Verde manzana"],
        ),
        Self::new("mint", "#8ce0b8", ["Mint", "Menthe", "Menta"]),
        Self::new(
            "turquoise",
            "#2ba9a4",
            ["Turquoise", "Turquoise", "Turquesa"],
        ),
        Self::new("sky", "#7bbcf2", ["Sky blue", "Bleu ciel", "Azul cielo"]),
        Self::new(
            "cobalt",
            "#365cc1",
            ["Cobalt blue", "Bleu cobalt", "Azul cobalto"],
        ),
        Self::VIOLET,
        Self::new("lavender", "#ba9ce7", ["Lavender", "Lavande", "Lavanda"]),
    ];

    pub fn from_id(id: Option<&str>) -> Option<Self> {
        Self::ALL.into_iter().find(|color| Some(color.id) == id)
    }

    pub fn color(self) -> Color {
        hex(self.code).unwrap()
    }

    fn label(self, lang: Language) -> &'static str {
        let [en, fr, es] = self.names;
        lang.tr(en, fr, es)
    }
}

pub(crate) fn picker(
    app: &App,
    kit: &Kit,
    key: &'static str,
    selected: Option<Option<TrackColor>>,
    choose: fn(&mut App, Option<TrackColor>),
    unchanged: Option<fn(&mut App)>,
    layers: &mut Vec<El>,
) -> El {
    let lang = app.language();
    let open = app.open_select == Some(key);
    let default = lang.tr("Default", "Par défaut", "Por defecto");
    let keep = lang.tr("No change", "Sans changement", "Sin cambios");
    let all_tracks = unchanged.is_some();
    let label = if all_tracks {
        lang.tr("Track colors", "Couleur des morceaux", "Color de los temas")
    } else {
        lang.tr("Color", "Couleur", "Color")
    };
    let title = if all_tracks {
        lang.tr(
            "Apply to all tracks",
            "Appliquer à tous les morceaux",
            "Aplicar a todos los temas",
        )
    } else {
        label
    };
    let color = selected.flatten();
    let value = selected.map(|color| color.map_or(default, |color| color.label(lang)));
    let accessible_label =
        value.map_or_else(|| label.to_owned(), |value| format!("{label} : {value}"));
    let trigger = Button::new(accessible_label)
        .control_size(ControlSize::Small)
        .variant(ButtonVariant::Outline)
        .label_with(move |font, ink| {
            row()
                .center_y()
                .gap(6.0)
                .child(text(label).font(font).color(ink))
                .children(color.map(|color| swatch(color, ink)))
                .children(
                    (selected == Some(None) && all_tracks)
                        .then(|| text(default).font(font).color(ink)),
                )
        })
        .on_press(move |app: &mut App| {
            app.open_select = (app.open_select != Some(key)).then_some(key);
        })
        .build(kit)
        .has_popup(HasPopup::Dialog);
    let option = |label, active| {
        Button::new(label)
            .control_size(ControlSize::Small)
            .variant(if active {
                ButtonVariant::Outline
            } else {
                ButtonVariant::Ghost
            })
    };
    let pick = move |app: &mut App, color| {
        choose(app, color);
        app.open_select = None;
    };
    let mut popover = Popover::new(key)
        .title(title)
        .trigger(trigger)
        .placement(Placement::BottomStart)
        .open(open)
        .on_close(|app: &mut App| app.open_select = None);
    if open {
        popover = popover.child(
            col()
                .gap(5.0)
                .children(TrackColor::ALL.chunks_exact(4).map(|family| {
                    row()
                        .gap(5.0)
                        .center()
                        .children(family.iter().copied().map(|color| {
                            let name = color.label(lang);
                            option(name, selected == Some(Some(color)))
                                .label_with(move |_, ink| swatch(color, ink))
                                .help(name)
                                .on_press(move |app: &mut App| pick(app, Some(color)))
                                .build(kit)
                                .key(color.id)
                        }))
                }))
                .child(
                    row()
                        .gap(5.0)
                        .center()
                        .child(
                            option(default, selected == Some(None))
                                .on_press(move |app: &mut App| pick(app, None))
                                .build(kit)
                                .key("default"),
                        )
                        .children(unchanged.map(|reset| {
                            option(keep, selected.is_none())
                                .on_press(move |app: &mut App| {
                                    reset(app);
                                    app.open_select = None;
                                })
                                .build(kit)
                                .key("unchanged")
                        })),
                ),
        );
    }
    popover.build(kit, layers)
}

fn swatch(color: TrackColor, ink: Color) -> El {
    el().size(16.0, 16.0)
        .radius(4.0)
        .fill(color.color())
        .border(1.0, ink.alpha(0.35))
        .a11y_hidden()
}
