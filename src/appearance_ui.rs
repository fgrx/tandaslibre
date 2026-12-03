use crate::{
    appearance::{Palette, Role},
    catalog::Settings,
    i18n::Language,
    reference_ui::SettingsSection,
    ui::{action, copy, App},
};
use rune::{col, el, row, text, Color, El, TextEdit, Tx};
use rune_kit::{ButtonVariant, ColorPicker, Divider, Hsv, Kit, Switch, TextInput};

pub(crate) const TAB: &str = "appearance";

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

    pub fn view(&self, app: &App, settings: &Settings, kit: &Kit, low_contrast: bool) -> El {
        let lang = settings.language();
        let mut body = col().padding(16.0).gap(12.0).w_full();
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
                                .build(kit)
                                .key("appearance-hex"),
                        )
                        .child(
                            action(lang.tr("Apply", "Appliquer", "Aplicar"))
                                .on_press_tx(submit_hex)
                                .build(kit)
                                .key("appearance-apply-hex"),
                        ),
                );
        } else {
            let name = if settings.dark_mode() {
                lang.tr("Dark palette", "Palette sombre", "Paleta oscura")
            } else {
                lang.tr("Light palette", "Palette claire", "Paleta clara")
            };
            body = body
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
                        .key("dark-mode"),
                )
                .child(Divider::horizontal().build(kit))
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
                            Role::INTERFACE,
                        ))
                        .child(group(
                            app,
                            kit,
                            lang.tr("Status colors", "Couleurs d’état", "Colores de estado"),
                            Role::STATUS,
                        )),
                );
        }
        if low_contrast {
            body = body.child(copy(lang.tr(
                "Some colors have low contrast. You can adjust them or reset this palette.",
                "Certaines couleurs manquent de contraste. Tu peux les ajuster ou réinitialiser cette palette.",
                "Algunos colores tienen poco contraste. Puedes ajustarlos o restablecer esta paleta.",
            ), kit).color(kit.c.warning.fg).key("appearance-contrast"));
        }
        if let Some(error) = &self.error {
            body = body.child(copy(error, kit).color(kit.c.danger.fg));
        }
        body.into()
    }
}

pub(crate) fn reset_button(app: &App, kit: &Kit) -> El {
    let disabled = app.catalog.as_ref().map_or(true, |(_, settings)| {
        settings.palette() == Palette::default()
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

fn group(app: &App, kit: &Kit, title: &str, roles: [Role; 5]) -> El {
    col()
        .w(232.0)
        .grow(1.0)
        .gap(4.0)
        .child(text(title).font(kit.ty.ui_medium).color(kit.c.text_muted))
        .children(roles.map(|role| {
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
    let previous = Hsv::from_color(effective_color(app, role)).to_srgb8();
    if previous != rgb
        && !save(app, tx, |settings| {
            let mut palette = settings.palette();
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
    match role {
        Role::Primary => c.bg_accent,
        Role::Secondary => c.bg_button_neutral,
        Role::Background => c.page,
        Role::Surface => c.layer_01,
        Role::Text => c.text_base,
        Role::Alert => c.danger.fg,
        Role::Duplicate => broadcast.duplicate,
        Role::Cortina => broadcast.cortina,
        Role::Played => broadcast.played,
        Role::PreviousSet => broadcast.previous_set,
    }
}

fn label(role: Role, lang: Language) -> &'static str {
    match role {
        Role::Primary => lang.tr("Primary", "Principale", "Principal"),
        Role::Secondary => lang.tr("Secondary", "Secondaire", "Secundario"),
        Role::Background => lang.tr("Background", "Fond", "Fondo"),
        Role::Surface => lang.tr("Panels", "Panneaux", "Paneles"),
        Role::Text => lang.tr("Text", "Texte", "Texto"),
        Role::Alert => lang.tr("Alerts", "Alertes", "Alertas"),
        Role::Duplicate => lang.tr("Duplicates", "Doublons", "Duplicados"),
        Role::Cortina => lang.tr("Cortinas", "Cortinas", "Cortinas"),
        Role::Played => lang.tr("Played tracks", "Morceaux joués", "Temas reproducidos"),
        Role::PreviousSet => lang.tr("Previous sets", "Sets précédents", "Sets anteriores"),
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
            "Background of panels, cards and dialogs.",
            "Fond des panneaux, cartes et fenêtres de dialogue.",
            "Fondo de los paneles, tarjetas y diálogos.",
        ),
        Role::Text => lang.tr(
            "Main text throughout the application.",
            "Texte principal de l’application.",
            "Texto principal de la aplicación.",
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
        Role::Cortina => lang.tr(
            "Background of cortinas in the broadcast queue.",
            "Fond des cortinas dans la file de diffusion.",
            "Fondo de las cortinas en la cola de difusión.",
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
    }
}
