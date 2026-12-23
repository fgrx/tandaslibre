use crate::{
    appearance::{IconButton, Palette, Role},
    catalog::Settings,
    i18n::Language,
    motion::Mode,
    reference_ui::SettingsSection,
    ui::{action, copy, App},
};
use rune::{col, el, row, text, Color, El, TextEdit, Tx};
use rune_kit::{
    glyphs, ButtonVariant, ColorPicker, ControlSize, Divider, Hsv, Kit, Switch, TextInput,
};

pub(crate) const TAB: &str = "appearance";
const ZOOM_STEP: u8 = 10;

#[derive(Default)]
pub(crate) struct Panel {
    editor: Option<Editor>,
    error: Option<String>,
}

struct Editor {
    role: Role,
    hsv: Hsv,
    hex: TextEdit,
}

impl Panel {
    pub fn scroll_key(&self) -> &'static str {
        if self.editor.is_some() {
            "appearance-editor-scroll"
        } else {
            "appearance-scroll"
        }
    }

    pub fn view(&self, app: &App, settings: &Settings, kit: &Kit) -> El {
        let lang = settings.language();
        let mut body = col().padding(16.0).gap(12.0).w_full();
        let error = self.error.as_ref().map(|error| {
            crate::motion::feedback(copy(error, kit).color(kit.c.danger.fg), true)
        });
        if let Some(editor) = &self.editor {
            let label = label(editor.role, lang);
            body = body
                .child(
                    row().child(
                        action(lang.tr(
                            "Back to colors",
                            "Retour aux couleurs",
                            "Volver a los colores",
                        ))
                        .variant(ButtonVariant::Outline)
                        .on_press(|app| {
                            if let Some(panel) = panel_mut(app) {
                                *panel = Self::default();
                            }
                        })
                        .build(kit)
                        .key("appearance-back"),
                    ),
                )
                .child(
                    col()
                        .gap(2.0)
                        .child(text(label).font(kit.ty.body_medium).color(kit.c.text_base))
                        .child(copy(description(editor.role, lang), kit)),
                )
                .child(
                    ColorPicker::new(editor.hsv)
                        .size(252.0, 120.0)
                        .on_change(save_color)
                        .build(kit)
                        .label(label),
                )
                .child(
                    row()
                        .gap(8.0)
                        .center_y()
                        .flex_wrap()
                        .child(
                            el().size(24.0, 24.0)
                                .radius(kit.radius.sm)
                                .fill(effective_color(app, editor.role))
                                .border(1.0, kit.c.border_hover)
                                .a11y_hidden(),
                        )
                        .child(
                            TextInput::new(&editor.hex)
                                .label(lang.tr(
                                    "Hex color",
                                    "Couleur hexadécimale",
                                    "Color hexadecimal",
                                ))
                                .placeholder("#rrggbb")
                                .width(Some(112.0))
                                .on_edit(|app| {
                                    &mut panel_mut(app).unwrap().editor.as_mut().unwrap().hex
                                })
                                .on_submit(submit_hex)
                                .build(&app.field_kit(kit, Role::Form))
                                .key("appearance-hex"),
                        )
                        .child(
                            action(lang.tr("Apply", "Appliquer", "Aplicar"))
                                .on_press_tx(submit_hex)
                                .build(kit)
                                .key("appearance-apply-hex"),
                        ),
                )
                .children(error);
        } else {
            let name = if settings.dark_mode() {
                lang.tr("Dark palette", "Palette sombre", "Paleta oscura")
            } else {
                lang.tr("Light palette", "Palette claire", "Paleta clara")
            };
            let switches = col().w_full().max_w(280.0).gap(12.0)
                .child(
                    Switch::new(settings.dark_mode())
                        .label(lang.tr("Dark mode", "Mode sombre", "Modo oscuro"))
                        .standard()
                        .on_toggle_tx(|app: &mut App, tx| {
                            save(app, tx, |settings| {
                                settings.set_dark_mode(!settings.dark_mode())
                            });
                        })
                        .build(kit)
                        .w_full().justify_between()
                        .key("dark-mode"),
                )
                .child(
                    Switch::new(settings.show_track_colors())
                        .label(lang.tr(
                            "Track colors",
                            "Couleurs des morceaux",
                            "Colores de los temas",
                        ))
                        .standard()
                        .on_toggle_tx(|app: &mut App, tx| {
                            save(app, tx, |settings| {
                                settings.set_show_track_colors(!settings.show_track_colors())
                            });
                        })
                        .build(kit)
                        .w_full().justify_between()
                        .key("appearance-show-track-colors"),
                )
                .child(
                    Switch::new(settings.show_track_numbers())
                        .label(lang.tr("Track numbers", "Numéros des pistes", "Números de pista"))
                        .standard()
                        .on_toggle_tx(|app: &mut App, tx| {
                            save(app, tx, |settings| {
                                settings.set_show_track_numbers(!settings.show_track_numbers())
                            });
                        })
                        .build(kit)
                        .w_full().justify_between()
                        .key("appearance-show-track-numbers"),
                )
                .child(
                    Switch::new(settings.animations != Mode::Off)
                        .label(lang.tr("Animations", "Animations", "Animaciones"))
                        .standard()
                        .on_toggle_tx(|app: &mut App, tx| {
                            save(app, tx, |settings| {
                                settings.set_animations(if settings.animations == Mode::Off {
                                    Mode::System
                                } else {
                                    Mode::Off
                                })
                            });
                        })
                        .build(kit)
                        .w_full().justify_between()
                        .key("appearance-animations"),
                );
            body = body
                .child(switches)
                .child(zoom_controls(settings, kit))
                .children(error)
                .child(app.divider(kit, Divider::horizontal()))
                .child(
                    col()
                        .gap(2.0)
                        .child(text(name).font(kit.ty.body_medium).color(kit.c.text_base))
                        .child(copy(
                            lang.tr(
                                "Colors are saved automatically for this mode.",
                                "Les couleurs sont enregistrées automatiquement pour ce mode.",
                                "Los colores se guardan automáticamente para este modo.",
                            ),
                            kit,
                        )),
                )
                .child(
                    row()
                        .w_full()
                        .gap(14.0)
                        .flex_wrap()
                        .child(group(
                            app,
                            kit,
                            lang.tr("Interface", "Interface", "Interfaz"),
                            &Role::INTERFACE,
                        ))
                        .child(group(
                            app,
                            kit,
                            lang.tr(
                                "Surfaces and fields",
                                "Surfaces et champs",
                                "Superficies y campos",
                            ),
                            &Role::SURFACES,
                        ))
                        .child(group(
                            app,
                            kit,
                            lang.tr("Status colors", "Couleurs d’état", "Colores de estado"),
                            &Role::STATUS,
                        ))
                        .child(group(
                            app,
                            kit,
                            lang.tr(
                                "Colors by musical type",
                                "Couleurs par type musical",
                                "Colores por tipo musical",
                            ),
                            &Role::TRACK_TYPES,
                        )),
                );
        }
        body.into()
    }
}

fn zoom_controls(settings: &Settings, kit: &Kit) -> El {
    let lang = settings.language();
    let percent = settings.interface_zoom();
    let value = match lang {
        Language::French => format!("{percent}\u{a0}%"),
        _ => format!("{percent}%"),
    };
    col()
        .gap(6.0)
        .child(
            text(lang.tr(
                "Interface zoom",
                "Zoom de l’interface",
                "Zoom de la interfaz",
            ))
            .font(kit.ty.body_medium)
            .color(kit.c.text_base),
        )
        .child(
            row()
                .gap(8.0)
                .center_y()
                .flex_wrap()
                .child(
                    IconButton::new(&glyphs::MINUS)
                        .control_size(ControlSize::Large)
                        .help(lang.tr("Zoom out", "Dézoomer", "Alejar"))
                        .disabled(percent == Settings::MIN_INTERFACE_ZOOM)
                        .on_press_tx(|app, tx| {
                            save(app, tx, |settings| {
                                settings.set_interface_zoom(settings.interface_zoom() - ZOOM_STEP)
                            });
                        })
                        .build(kit)
                        .key("appearance-zoom-out"),
                )
                .child(
                    row()
                        .w(44.0)
                        .justify_center()
                        .child(text(value).font(kit.ty.body_medium).color(kit.c.text_base)),
                )
                .child(
                    IconButton::new(&glyphs::PLUS)
                        .control_size(ControlSize::Large)
                        .help(lang.tr("Zoom in", "Zoomer", "Acercar"))
                        .disabled(percent == Settings::MAX_INTERFACE_ZOOM)
                        .on_press_tx(|app, tx| {
                            save(app, tx, |settings| {
                                settings.set_interface_zoom(settings.interface_zoom() + ZOOM_STEP)
                            });
                        })
                        .build(kit)
                        .key("appearance-zoom-in"),
                )
                .child(
                    action(lang.tr("Reset", "Réinitialiser", "Restablecer"))
                        .variant(ButtonVariant::Outline)
                        .help(lang.tr("Reset to 100%", "Revenir à 100 %", "Volver al 100%"))
                        .disabled(percent == Settings::DEFAULT_INTERFACE_ZOOM)
                        .on_press_tx(|app, tx| {
                            save(app, tx, |settings| {
                                settings.set_interface_zoom(Settings::DEFAULT_INTERFACE_ZOOM)
                            });
                        })
                        .build(kit)
                        .key("appearance-zoom-reset"),
                ),
        )
        .into()
}

pub(crate) fn reset_button(app: &App, kit: &Kit) -> El {
    let disabled = app.catalog.as_ref().map_or(true, |(_, settings)| {
        settings.palette_overrides() == Palette::default()
    });
    action(app.language().tr(
        "Reset this palette",
        "Réinitialiser cette palette",
        "Restablecer esta paleta",
    ))
    .variant(ButtonVariant::Outline)
    .disabled(disabled)
    .on_press_tx(|app, tx| {
        if save(app, tx, |settings| settings.set_palette(Palette::default())) {
            if let Some(panel) = panel_mut(app) {
                panel.editor = None;
            }
        }
    })
    .build(kit)
    .key("appearance-reset")
}

fn group(app: &App, kit: &Kit, title: &str, roles: &[Role]) -> El {
    col()
        .w(232.0)
        .grow(1.0)
        .gap(4.0)
        .child(text(title).font(kit.ty.ui_medium).color(kit.c.text_muted))
        .children(roles.iter().copied().map(|role| {
            let label = label(role, app.language());
            let color = effective_color(app, role);
            let code = Hsv::from_color(color).hex();
            let border = kit.c.border_hover;
            action(label)
                .variant(ButtonVariant::Outline)
                .label_with(move |font, ink| {
                    row()
                        .w_full()
                        .gap(8.0)
                        .center_y()
                        .child(
                            el().size(15.0, 15.0)
                                .radius(3.0)
                                .fill(color)
                                .border(1.0, border),
                        )
                        .child(text(label).font(font).color(ink).grow(1.0))
                        .child(text(code).font(font).color(ink))
                })
                .on_press(move |app: &mut App| {
                    let hsv = Hsv::from_color(effective_color(app, role));
                    if let Some(panel) = panel_mut(app) {
                        panel.error = None;
                        panel.editor = Some(Editor {
                            role,
                            hsv,
                            hex: TextEdit::new(hsv.hex()),
                        });
                    }
                })
                .build(kit)
                .w_full()
                .key(format!("appearance-{}", role.id()))
        }))
        .into()
}

fn panel_mut(app: &mut App) -> Option<&mut Panel> {
    match &mut app.audio.reference_panel_mut()?.section {
        SettingsSection::Appearance(panel) => Some(panel),
        _ => None,
    }
}

fn submit_hex(app: &mut App, tx: &mut Tx) {
    let lang = app.language();
    let Some(panel) = panel_mut(app) else { return };
    let Some(editor) = &panel.editor else { return };
    let Some(hsv) = Hsv::from_hex(&editor.hex.text) else {
        panel.error = Some(
            lang.tr(
                "Enter a hex color, for example #782b42.",
                "Saisis une couleur hexadécimale, par exemple #782b42.",
                "Introduce un color hexadecimal, por ejemplo #782b42.",
            )
            .into(),
        );
        return;
    };
    let hsv = hsv.keep_hue(editor.hsv);
    save_color(app, hsv, tx);
}

fn save_color(app: &mut App, hsv: Hsv, tx: &mut Tx) {
    let Some(editor) = panel_mut(app).and_then(|panel| panel.editor.as_mut()) else {
        return;
    };
    let role = editor.role;
    let rgb = hsv.to_srgb8();
    let previous = app.palette().color(role).map(|color| Hsv::from_color(color).to_srgb8());
    if previous != Some(rgb)
        && !save(app, tx, |settings| {
            let mut palette = settings.palette_overrides();
            palette.set(role, rgb);
            settings.set_palette(palette)
        })
    {
        return;
    }
    if let Some(panel) = panel_mut(app) {
        panel.error = None;
        if let Some(editor) = &mut panel.editor {
            editor.hsv = hsv;
            let hex = hsv.hex();
            if editor.hex.text != hex {
                editor.hex.replace_text(hex);
            }
        }
    }
}

fn save(
    app: &mut App,
    tx: &mut Tx,
    update: impl FnOnce(&mut Settings) -> rusqlite::Result<()>,
) -> bool {
    let lang = app.language();
    let Ok((_, settings)) = &mut app.catalog else {
        return false;
    };
    match update(settings) {
        Ok(()) => {
            if let Some(panel) = panel_mut(app) {
                panel.error = None;
            }
            app.appearance_changed(tx);
            true
        }
        Err(error) => {
            if let Some(panel) = panel_mut(app) {
                let message = lang.tr(
                    "Could not save the appearance",
                    "Impossible d’enregistrer l’apparence",
                    "No se pudo guardar la apariencia",
                );
                panel.error = Some(format!("{message}: {error}"));
            }
            false
        }
    }
}

fn effective_color(app: &App, role: Role) -> Color {
    let c = &app.kit.c;
    let broadcast = app.broadcast_colors;
    if let Some(color) = app.palette().color(role) {
        return color;
    }
    match role {
        Role::Primary => c.bg_icon_button_contrast,
        Role::Secondary => c.bg_button_neutral,
        Role::Background => c.page,
        Role::Surface => c.layer_01,
        Role::Text | Role::MainTitles | Role::TabTitles => c.text_base,
        Role::Search | Role::Tabs | Role::Cards | Role::Sidebars => c.layer_01,
        Role::Form => c.bg_base,
        Role::Separator => c.border_base,
        Role::Alert => c.danger.fg,
        Role::Duplicate => broadcast.duplicate,
        Role::Played => broadcast.played,
        Role::PreviousSet => broadcast.previous_set,
        Role::TangoTrack | Role::ValsTrack | Role::MilongaTrack | Role::OtherTrack => {
            app.palette().track_background(role, app.kit.dark)
        }
    }
}

fn label(role: Role, lang: Language) -> &'static str {
    match role {
        Role::Primary => lang.tr("Primary buttons", "Boutons primaires", "Botones principales"),
        Role::Secondary => lang.tr("Secondary buttons", "Boutons secondaires", "Botones secundarios"),
        Role::Background => lang.tr("Background", "Fond", "Fondo"),
        Role::Surface => lang.tr("Panels", "Panneaux", "Paneles"),
        Role::Text => lang.tr("Text", "Texte", "Texto"),
        Role::MainTitles => lang.tr("Main headings", "Titres principaux", "Títulos principales"),
        Role::TabTitles => lang.tr("Tab titles", "Titres des onglets", "Títulos de las pestañas"),
        Role::Search => lang.tr("Search fields", "Champs de recherche", "Campos de búsqueda"),
        Role::Form => lang.tr("Form fields", "Champs de formulaire", "Campos de formulario"),
        Role::Tabs => lang.tr("Tab background", "Fond des onglets", "Fondo de las pestañas"),
        Role::Cards => lang.tr("Card background", "Fond des cartes", "Fondo de las tarjetas"),
        Role::Sidebars => lang.tr("Side menus", "Menus latéraux", "Menús laterales"),
        Role::Separator => lang.tr("Separators", "Séparateurs", "Separadores"),
        Role::Alert => lang.tr("Alerts", "Alertes", "Alertas"),
        Role::Duplicate => lang.tr("Duplicates", "Doublons", "Duplicados"),
        Role::Played => lang.tr("Played tracks", "Morceaux joués", "Temas reproducidos"),
        Role::PreviousSet => lang.tr("Previous sets", "Sets précédents", "Sets anteriores"),
        Role::TangoTrack => "Tango",
        Role::ValsTrack => lang.tr("Vals", "Valse", "Vals"),
        Role::MilongaTrack => "Milonga",
        Role::OtherTrack => lang.tr("Other / Cortinas", "Autres / Cortinas", "Otros / Cortinas"),
    }
}

fn description(role: Role, lang: Language) -> &'static str {
    match role {
        Role::Primary => lang.tr(
            "Main actions and selections.",
            "Actions principales et sélections.",
            "Acciones principales y selecciones.",
        ),
        Role::Secondary => lang.tr(
            "Background of secondary buttons.",
            "Fond des boutons secondaires.",
            "Fondo de los botones secundarios.",
        ),
        Role::Background => lang.tr(
            "Main background of the application.",
            "Fond principal de l’application.",
            "Fondo principal de la aplicación.",
        ),
        Role::Surface => lang.tr(
            "Panel background. Cards and side menus use it by default.",
            "Fond des panneaux. Les cartes et menus latéraux l’utilisent par défaut.",
            "Fondo de los paneles. Las tarjetas y los menús laterales lo usan por defecto.",
        ),
        Role::Text => lang.tr(
            "Preferred text color. It adapts automatically to stay readable on each background.",
            "Couleur de texte préférée. Elle s’adapte automatiquement pour rester lisible sur chaque fond.",
            "Color de texto preferido. Se adapta automáticamente para seguir siendo legible sobre cada fondo.",
        ),
        Role::MainTitles => lang.tr(
            "Headings such as All tracks, All cortinas, and playlist names.",
            "Titres comme « Tous les morceaux », « Toutes les cortinas » et les noms de playlists.",
            "Títulos como « Todos los temas », « Todas las cortinas » y los nombres de las listas.",
        ),
        Role::TabTitles => lang.tr(
            "Names in the main tab bar.",
            "Noms dans la barre d’onglets principale.",
            "Nombres en la barra principal de pestañas.",
        ),
        Role::Search => lang.tr(
            "Background of search fields.",
            "Fond des champs de recherche.",
            "Fondo de los campos de búsqueda.",
        ),
        Role::Form => lang.tr(
            "Background of inputs, text areas and field selectors.",
            "Fond des champs de saisie, zones de texte et listes déroulantes de formulaire.",
            "Fondo de las entradas, áreas de texto y selectores de formulario.",
        ),
        Role::Tabs => lang.tr(
            "Shared background of the tab bar, tab content and dialogs.",
            "Fond commun à la barre d’onglets, à leur contenu et aux fenêtres de dialogue.",
            "Fondo compartido por la barra de pestañas, su contenido y los diálogos.",
        ),
        Role::Cards => lang.tr("Background of cards.", "Fond des cartes.", "Fondo de las tarjetas."),
        Role::Sidebars => lang.tr(
            "Shared background of the left and right menus.",
            "Fond commun aux menus de gauche et de droite.",
            "Fondo compartido por los menús izquierdo y derecho.",
        ),
        Role::Separator => lang.tr(
            "Color of horizontal and vertical dividing lines.",
            "Couleur des lignes de séparation horizontales et verticales.",
            "Color de las líneas divisorias horizontales y verticales.",
        ),
        Role::Alert => lang.tr(
            "Errors and destructive actions.",
            "Erreurs et actions destructives.",
            "Errores y acciones destructivas.",
        ),
        Role::Duplicate => lang.tr(
            "Text indicating a duplicate in the broadcast queue.",
            "Texte signalant un doublon dans la file de diffusion.",
            "Texto que indica un duplicado en la cola de difusión.",
        ),
        Role::Played => lang.tr(
            "Background of tracks already played in the broadcast queue.",
            "Fond des morceaux déjà joués dans la file de diffusion.",
            "Fondo de los temas ya reproducidos en la cola de difusión.",
        ),
        Role::PreviousSet => lang.tr(
            "Text indicating a match with a previous set.",
            "Texte signalant une correspondance avec un set précédent.",
            "Texto que indica una coincidencia con un set anterior.",
        ),
        Role::OtherTrack => lang.tr(
            "Default background for Other tracks and cortinas, including cortina cards in the broadcast graph.",
            "Fond par défaut des morceaux de type Autres et des cortinas, y compris les cartes de cortina dans la vue graphique de Diffusion.",
            "Fondo predeterminado de los temas de tipo Otros y de las cortinas, incluidas las tarjetas de cortina en la vista gráfica de Difusión.",
        ),
        Role::TangoTrack | Role::ValsTrack | Role::MilongaTrack => lang.tr(
            "Background for tracks of this type without an assigned color.",
            "Fond des morceaux de ce type sans couleur attribuée.",
            "Fondo de los temas de este tipo sin color asignado.",
        ),
    }
}
