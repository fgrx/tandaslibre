use crate::{appearance::Button, i18n::Language, ui::App};
use rune::{col, color::hex, el, icon, row, text, Color, El, HasPopup};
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
        Self::new("bordeaux", "#c4a2ac", ["Burgundy", "Bordeaux", "Burdeos"]);
    pub const FOREST: Self = Self::new(
        "forest",
        "#a0baaf",
        ["Forest green", "Vert forêt", "Verde bosque"],
    );
    pub const YELLOW: Self = Self::new(
        "yellow",
        "#f8eab1",
        ["Sun yellow", "Jaune soleil", "Amarillo sol"],
    );
    pub const VIOLET: Self = Self::new("violet", "#c4b2da", ["Violet", "Violet", "Violeta"]);

    const ALL: [Self; 16] = [
        Self::BORDEAUX,
        Self::new(
            "cherry",
            "#e0a3ae",
            ["Cherry red", "Rouge cerise", "Rojo cereza"],
        ),
        Self::new("coral", "#f9c8c4", ["Coral", "Corail", "Coral"]),
        Self::new(
            "raspberry",
            "#ecb1ce",
            ["Raspberry pink", "Rose framboise", "Rosa frambuesa"],
        ),
        Self::YELLOW,
        Self::new("amber", "#f4d7a7", ["Amber", "Ambre", "Ámbar"]),
        Self::new("orange", "#f7c49c", ["Orange", "Orange", "Naranja"]),
        Self::new("copper", "#d8b3a4", ["Copper", "Cuivre", "Cobre"]),
        Self::FOREST,
        Self::new(
            "apple",
            "#d6e7b3",
            ["Apple green", "Vert pomme", "Verde manzana"],
        ),
        Self::new("mint", "#ccf1e0", ["Mint", "Menthe", "Menta"]),
        Self::new(
            "turquoise",
            "#a2d9d7",
            ["Turquoise", "Turquoise", "Turquesa"],
        ),
        Self::new("sky", "#c5e2f9", ["Sky blue", "Bleu ciel", "Azul cielo"]),
        Self::new(
            "cobalt",
            "#a7b7e4",
            ["Cobalt blue", "Bleu cobalt", "Azul cobalto"],
        ),
        Self::VIOLET,
        Self::new("lavender", "#e1d3f4", ["Lavender", "Lavande", "Lavanda"]),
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

pub(crate) fn most_common<T: PartialEq>(values: impl Iterator<Item = T>) -> Option<T> {
    let mut counts = Vec::<(T, usize)>::new();
    for value in values {
        if let Some((_, count)) = counts.iter_mut().find(|(seen, _)| *seen == value) {
            *count += 1;
        } else {
            counts.push((value, 1));
        }
    }
    // max_by_key takes the last match; reverse to favor the first track in a tie.
    counts
        .into_iter()
        .rev()
        .max_by_key(|&(_, count)| count)
        .map(|(value, _)| value)
}

pub(crate) fn picker(
    app: &App,
    kit: &Kit,
    key: &'static str,
    selected: Option<Option<TrackColor>>,
    choose: fn(&mut App, Option<TrackColor>),
    layers: &mut Vec<El>,
) -> El {
    let lang = app.language();
    let label = lang.tr("Color", "Couleur", "Color");
    let color = selected.flatten();
    let value = color.map_or_else(|| default_label(lang), |color| color.label(lang));
    let open = app.open_select == Some(key);
    let trigger = Button::new(format!("{label} : {value}"))
        .control_size(ControlSize::Small)
        .variant(ButtonVariant::Outline)
        .label_with(move |font, ink| {
            row()
                .center_y()
                .gap(6.0)
                .child(text(label).font(font).color(ink))
                .children(color.map(|color| swatch(color, ink)))
        })
        .on_press(move |app: &mut App| {
            app.open_select = (app.open_select != Some(key)).then_some(key);
        })
        .build(kit)
        .has_popup(HasPopup::Dialog);
    let mut popover = Popover::new(key)
        .title(label)
        .trigger(trigger)
        .placement(Placement::BottomStart)
        .open(open)
        .on_close(|app: &mut App| app.open_select = None);
    if open {
        popover = popover.child(palette(lang, kit, selected, false, move |app, color| {
            if let Some(color) = color {
                choose(app, color);
            }
        }));
    }
    popover.build(kit, layers)
}

pub(crate) fn tanda_picker(
    app: &App,
    kit: &Kit,
    current: Option<Option<TrackColor>>,
    pending: Option<Option<TrackColor>>,
    choose: fn(&mut App, Option<Option<TrackColor>>),
) -> El {
    const KEY: &str = "tanda-track-color";
    let lang = app.language();
    let open = app.open_select == Some(KEY);
    let label = lang.tr("Track colors", "Couleur des morceaux", "Color de los temas");
    let color = pending.or(current);
    let value = color.map_or(
        lang.tr("Mixed colors", "Couleurs différentes", "Colores distintos"),
        |color| color.map_or_else(|| default_label(lang), |color| color.label(lang)),
    );
    let chevron = if open {
        kit.glyph.chevron_up
    } else {
        kit.glyph.chevron_down
    };
    col()
        .key(KEY)
        .gap(6.0)
        .child(text(label).font(kit.ty.ui).color(kit.c.text_base))
        .child(row().child(
            Button::new(format!("{label} : {value}"))
                .variant(ButtonVariant::Outline)
                .label_with(move |font, ink| {
                    row()
                        .center_y()
                        .gap(8.0)
                        .children(color.flatten().map(|color| swatch(color, ink)))
                        .child(text(value).font(font).color(ink))
                        .child(icon(chevron, 12.0).color(ink))
                })
                .on_press_tx(|app: &mut App, tx| {
                    app.open_select = (app.open_select != Some(KEY)).then_some(KEY);
                    if app.open_select == Some(KEY) {
                        tx.scroll_into_view(KEY);
                    }
                })
                .build(kit)
                .key("tanda-track-color-trigger")
                .expanded(open),
        ))
        .children(open.then(|| {
            col()
                .gap(6.0)
                .child(
                    text(lang.tr(
                        "Apply to all tracks",
                        "Appliquer à tous les morceaux",
                        "Aplicar a todos los temas",
                    ))
                    .font(kit.ty.ui)
                    .color(kit.c.text_muted),
                )
                .child(palette(lang, kit, pending, true, choose).key("tanda-track-color-palette"))
        }))
}

fn palette(
    lang: Language,
    kit: &Kit,
    selected: Option<Option<TrackColor>>,
    can_keep: bool,
    choose: impl Fn(&mut App, Option<Option<TrackColor>>) + Copy + 'static,
) -> El {
    let columns = if can_keep { 8 } else { 4 };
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
    col()
        .gap(5.0)
        .children(TrackColor::ALL.chunks(columns).map(|family| {
            row()
                .gap(5.0)
                .flex_wrap()
                .children(family.iter().copied().map(|color| {
                    let name = color.label(lang);
                    option(name, selected == Some(Some(color)))
                        .label_with(move |_, ink| swatch(color, ink))
                        .help(name)
                        .on_press(move |app: &mut App| pick(app, Some(Some(color))))
                        .build(kit)
                        .key(color.id)
                }))
        }))
        .child(
            row()
                .gap(5.0)
                .flex_wrap()
                .child(
                    option(default_label(lang), selected == Some(None))
                        .on_press(move |app: &mut App| pick(app, Some(None)))
                        .build(kit)
                        .key("default"),
                )
                .children(can_keep.then(|| {
                    option(
                        lang.tr("No change", "Sans changement", "Sin cambios"),
                        selected.is_none(),
                    )
                    .on_press(move |app: &mut App| pick(app, None))
                    .build(kit)
                    .key("unchanged")
                })),
        )
}

fn default_label(lang: Language) -> &'static str {
    lang.tr("Default", "Par défaut", "Por defecto")
}

pub(crate) fn swatch(color: TrackColor, ink: Color) -> El {
    el()
        .size(16.0, 16.0)
        .radius(4.0)
        .fill(color.color())
        .border(1.0, ink.alpha(0.35))
        .a11y_hidden()
}
