use crate::{
    appearance_ui,
    catalog::{self, Settings},
    i18n::Language,
    reference_data::{Entry, Kind, Usage},
    ui::{self, action, copy, App},
};
use rune::{col, icon, row, text, El, Icon, TextEdit};
use crate::appearance::Role;
use rune_kit::{ButtonVariant, Kit, SelectAppearance, TextInput};
use rusqlite::TransactionBehavior;

const LOCK: Icon = Icon::svg(
    "reference-locked",
    r#"<svg viewBox="0 0 24 24"><rect x="5" y="10" width="14" height="11" rx="2" fill="none" stroke="currentColor" stroke-width="2"/><path d="M8 10V7a4 4 0 1 1 8 0v3" fill="none" stroke="currentColor" stroke-width="2"/></svg>"#,
);
const APPEARANCE_ICON: Icon = Icon::svg(
    "settings-appearance",
    r#"<svg viewBox="0 0 24 24"><path d="M12 3a9 9 0 1 0 0 18h1a2 2 0 0 0 1.5-3.3 1.7 1.7 0 0 1 1.3-2.7H18a3 3 0 0 0 3-3 9 9 0 0 0-9-9Z" fill="none" stroke="currentColor" stroke-width="1.8"/><circle cx="8" cy="11" r="1.2" fill="currentColor"/><circle cx="12" cy="7" r="1.2" fill="currentColor"/><circle cx="16.5" cy="9" r="1.2" fill="currentColor"/></svg>"#,
);
const ORCHESTRA_ICON: Icon = Icon::svg(
    "reference-orchestras",
    r#"<svg viewBox="0 0 24 24"><g fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"><circle cx="12" cy="7" r="3"/><path d="M6 20v-2a6 6 0 0 1 12 0v2M5 5a3 3 0 0 0 0 6m14-6a3 3 0 0 1 0 6M2 19v-2a4 4 0 0 1 3-4m17 6v-2a4 4 0 0 0-3-4"/></g></svg>"#,
);
const SINGER_ICON: Icon = Icon::svg(
    "reference-singers",
    r#"<svg viewBox="0 0 24 24"><g fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"><rect x="9" y="2" width="6" height="12" rx="3"/><path d="M5 10v1a7 7 0 0 0 14 0v-1m-7 8v4m-3 0h6"/></g></svg>"#,
);
const TAG_ICON: Icon = Icon::svg(
    "reference-tags",
    r#"<svg viewBox="0 0 24 24"><g fill="none" stroke="currentColor" stroke-width="1.8" stroke-linejoin="round"><path d="M3 3h8l10 10-8 8L3 11Z"/><circle cx="7.5" cy="7.5" r="1"/></g></svg>"#,
);
const MUSICAL_TYPE_ICON: Icon = Icon::svg(
    "reference-musical-types",
    r#"<svg viewBox="0 0 24 24"><g fill="none" stroke="currentColor" stroke-width="1.8" stroke-linejoin="round"><path d="M9 17V5l12-3v12M9 9l12-3"/><ellipse cx="6" cy="17" rx="3" ry="2.5"/><ellipse cx="18" cy="14" rx="3" ry="2.5"/></g></svg>"#,
);
const GENERAL: &str = "general";
const MANAGEMENT: &str = "management";

#[derive(Default)]
pub(crate) struct Panel {
    pub section: SettingsSection,
    edit: Option<Edit>,
    error: Option<String>,
}

#[derive(Default)]
pub(crate) enum SettingsSection {
    #[default]
    General,
    Management,
    LocalModels,
    Shortcuts,
    SecondaryDisplay,
    Appearance(appearance_ui::Panel),
    Reference(Kind),
}

impl SettingsSection {
    fn id(&self) -> &'static str {
        match self {
            Self::General => GENERAL,
            Self::Management => MANAGEMENT,
            Self::LocalModels => "local-models",
            Self::Shortcuts => "shortcuts",
            Self::SecondaryDisplay => "secondary-display",
            Self::Appearance(_) => appearance_ui::TAB,
            Self::Reference(kind) => kind.table(),
        }
    }
}

enum Edit {
    Name {
        entry: Option<Entry>,
        input: TextEdit,
    },
    Delete {
        entry: Entry,
        usage: Usage,
        replacement: Option<Entry>,
    },
}

fn reference_tab(kind: Kind, lang: Language) -> (&'static str, &'static Icon) {
    match kind {
        Kind::Orchestra => (
            lang.tr("Orchestras", "Orchestres", "Orquestas"),
            &ORCHESTRA_ICON,
        ),
        Kind::Singer => (lang.tr("Singers", "Chanteurs", "Cantantes"), &SINGER_ICON),
        Kind::Tag => (lang.tr("Tags", "Tags", "Etiquetas"), &TAG_ICON),
        Kind::MusicalType => (
            lang.tr("Musical types", "Types musicaux", "Tipos musicales"),
            &MUSICAL_TYPE_ICON,
        ),
    }
}

impl Panel {
    pub fn navigation(&self, lang: Language, kit: &Kit) -> El {
        let general = (
            GENERAL,
            lang.tr("General", "Général", "General"),
            &ui::SETTINGS_ICON,
        );
        let management = (
            MANAGEMENT,
            lang.tr("Management", "Gestion", "Gestión"),
            &crate::audio_ui::FOLDER_ICON,
        );
        let appearance = (
            appearance_ui::TAB,
            lang.tr("Appearance", "Apparence", "Apariencia"),
            &APPEARANCE_ICON,
        );
        let models = (
            "local-models",
            lang.tr("Local models", "Modèles locaux", "Modelos locales"),
            &MUSICAL_TYPE_ICON,
        );
        let secondary_display = ("secondary-display", crate::secondary_display::label(lang), &crate::secondary_display::ICON);
        let shortcuts = ("shortcuts", ui::commands::title(lang), &ui::commands::ICON);
        let sections = [general, management, models, appearance, shortcuts, secondary_display]
            .into_iter()
            .chain(Kind::ALL.map(|kind| {
                let (label, icon) = reference_tab(kind, lang);
                (kind.table(), label, icon)
            }));
        ui::section_list("settings-navigation", lang.settings(), ui::SECTION_WIDTH)
            .children(sections.map(|(id, label, icon)| {
                let active = id == self.section.id();
                ui::section_button(
                    kit, label, icon, active, false,
                    move |app| {
                        app.commands.cancel_capture();
                        if let Some(panel) = app.audio.reference_panel_mut() {
                            if id != panel.section.id() {
                                let section = match id {
                                    GENERAL => SettingsSection::General,
                                    MANAGEMENT => SettingsSection::Management,
                                    "local-models" => SettingsSection::LocalModels,
                                    "shortcuts" => SettingsSection::Shortcuts,
                                    "secondary-display" => SettingsSection::SecondaryDisplay,
                                    appearance_ui::TAB => {
                                        SettingsSection::Appearance(appearance_ui::Panel::default())
                                    }
                                    _ => {
                                        let kind = Kind::ALL
                                            .into_iter()
                                            .find(|kind| kind.table() == id)
                                            .unwrap();
                                        SettingsSection::Reference(kind)
                                    }
                                };
                                *panel = Self {
                                    section,
                                    ..Self::default()
                                };
                                app.open_select = None;
                                app.audio.stop_candidate_preview();
                            }
                        }
                    },
                )
                .key(format!("t-{id}"))
            }))
            .into()
    }

    pub fn scroll_key(&self) -> &'static str {
        if self.edit.is_some() {
            return "reference-editor-scroll";
        }
        match &self.section {
            SettingsSection::General => "audio-settings-scroll",
            SettingsSection::Management => "management-settings-scroll",
            SettingsSection::LocalModels => "local-models-settings-scroll",
            SettingsSection::Shortcuts => "shortcuts-settings-scroll",
            SettingsSection::SecondaryDisplay => "secondary-display-settings-scroll",
            SettingsSection::Appearance(panel) => panel.scroll_key(),
            SettingsSection::Reference(Kind::Orchestra) => "reference-orchestras-scroll",
            SettingsSection::Reference(Kind::Singer) => "reference-singers-scroll",
            SettingsSection::Reference(Kind::Tag) => "reference-tags-scroll",
            SettingsSection::Reference(Kind::MusicalType) => "reference-types-scroll",
        }
    }

    fn kind(&self) -> Option<Kind> {
        match self.section {
            SettingsSection::Reference(kind) => Some(kind),
            _ => None,
        }
    }

    pub fn view(&self, app: &App, settings: &Settings, layers: &mut Vec<El>) -> El {
        let kit = &app.dialog_kit();
        let mut body = col().padding(16.0).gap(10.0).w_full();
        if let Some(error) = &self.error {
            body = body.child(copy(error, kit).color(kit.c.danger.fg));
        }
        let kind = self.kind().expect("reference tab");
        let entries = match kind.entries(&settings.db) {
            Ok(entries) => entries,
            Err(error) => {
                return body
                    .child(copy(error.to_string(), kit).color(kit.c.danger.fg))
                    .into()
            }
        };
        match &self.edit {
            Some(Edit::Name { entry, input }) => {
                body.child(name_editor(app, entry.is_some(), input))
            }
            Some(Edit::Delete {
                entry,
                usage,
                replacement,
            }) => body.child(delete_editor(
                app,
                kind,
                entry,
                *usage,
                replacement.as_ref(),
                entries,
                layers,
            )),
            None => body.child(list(app, entries)),
        }
        .into()
    }
}

fn list(app: &App, entries: Vec<Entry>) -> El {
    let lang = app.language();
    let kit = &app.dialog_kit();
    let mut body = col().gap(10.0).child(
        row().child(
            action(lang.tr("Add", "Ajouter", "Añadir"))
                .on_press(|app| edit_name(app, None))
                .build(kit)
                .key("reference-add"),
        ),
    );
    for (builtin, title) in [
        (false, lang.tr("Personal", "Personnelles", "Personales")),
        (
            true,
            lang.tr("From the catalogue", "Du catalogue", "Del catálogo"),
        ),
    ] {
        body = body.child(text(title).font(kit.ty.body_medium).color(kit.c.text_base));
        let mut group = entries
            .iter()
            .filter(|entry| entry.is_builtin == builtin)
            .peekable();
        if group.peek().is_none() {
            body = body.child(copy(
                lang.tr("No entries", "Aucune entrée", "No hay entradas"),
                kit,
            ));
        }
        for entry in group {
            let mut item = row()
                .key(format!("reference-entry-{}", entry.id))
                .gap(8.0)
                .items_center();
            if builtin {
                item = item.child(icon(&LOCK, 16.0).color(kit.c.text_muted));
            }
            item = item.child(copy(&entry.name, kit).grow(1.0).min_w(0.0));
            if !builtin {
                let editable = entry.clone();
                let deletable = entry.clone();
                item = item
                    .child(
                        action(lang.tr("Edit", "Modifier", "Editar"))
                            .variant(ButtonVariant::Outline)
                            .on_press(move |app| edit_name(app, Some(editable.clone())))
                            .build(kit)
                            .key(format!("reference-edit-{}", entry.id)),
                    )
                    .child(
                        action(lang.tr("Delete", "Supprimer", "Eliminar"))
                            .variant(ButtonVariant::Outline)
                            .on_press(move |app| prepare_delete(app, deletable.clone()))
                            .build(kit)
                            .no_press_on_return()
                            .key(format!("reference-delete-{}", entry.id)),
                    );
            }
            body = body.child(item);
        }
    }
    body.into()
}

fn edit_name(app: &mut App, entry: Option<Entry>) {
    if let Some(panel) = app.audio.reference_panel_mut() {
        let input = TextEdit::new(entry.as_ref().map_or("", |entry| entry.name.as_str()));
        panel.edit = Some(Edit::Name { entry, input });
        panel.error = None;
    }
}

fn prepare_delete(app: &mut App, entry: Entry) {
    let (Some(panel), Ok((_, settings))) = (app.audio.reference_panel_mut(), &app.catalog) else {
        return;
    };
    let Some(kind) = panel.kind() else { return };
    let result = (|| {
        let usage = kind.usage(&settings.db, entry.id)?;
        let replacement = match kind.fallback().filter(|_| usage.is_used()) {
            Some(name) => kind
                .entries(&settings.db)?
                .into_iter()
                .find(|item| item.is_builtin && item.name.trim().eq_ignore_ascii_case(name)),
            None => None,
        };
        Ok::<_, rusqlite::Error>(Edit::Delete {
            entry,
            usage,
            replacement,
        })
    })();
    match result {
        Ok(edit) => {
            panel.edit = Some(edit);
            panel.error = None;
        }
        Err(error) => panel.error = Some(error.to_string()),
    }
}

fn cancel_edit(app: &mut App) {
    if let Some(panel) = app.audio.reference_panel_mut() {
        panel.edit = None;
        panel.error = None;
        app.open_select = None;
    }
}

fn name_editor(app: &App, renaming: bool, input: &TextEdit) -> El {
    let lang = app.language();
    let kit = &app.dialog_kit();
    let title = if renaming {
        lang.tr("Rename entry", "Renommer l’entrée", "Cambiar el nombre")
    } else {
        lang.tr("Add an entry", "Ajouter une entrée", "Añadir una entrada")
    };
    let name = lang.tr("Name", "Nom", "Nombre");
    col()
        .gap(10.0)
        .child(text(title).font(kit.ty.body_medium).color(kit.c.text_base))
        .child(copy(name, kit))
        .child(
            TextInput::new(input)
                .label(name)
                .width(None)
                .on_edit(|app: &mut App| {
                    let Some(Edit::Name { input, .. }) = app
                        .audio
                        .reference_panel_mut()
                        .and_then(|panel| panel.edit.as_mut())
                    else {
                        unreachable!()
                    };
                    input
                })
                .on_submit(|app, _| save(app))
                .build(&app.field_kit(kit, Role::Form))
                .key("reference-name"),
        )
        .child(
            row()
                .gap(8.0)
                .justify_end()
                .child(
                    action(lang.cancel())
                        .variant(ButtonVariant::Outline)
                        .on_press(cancel_edit)
                        .build(kit),
                )
                .child(
                    action(lang.tr("Save", "Enregistrer", "Guardar"))
                        .variant(ButtonVariant::Submit)
                        .disabled(input.text.trim().is_empty())
                        .on_press(save)
                        .build(kit)
                        .default_button()
                        .key("reference-save"),
                ),
        )
        .into()
}

fn delete_editor(
    app: &App,
    kind: Kind,
    entry: &Entry,
    usage: Usage,
    replacement: Option<&Entry>,
    options: Vec<Entry>,
    layers: &mut Vec<El>,
) -> El {
    let lang = app.language();
    let kit = &app.dialog_kit();
    let title = match lang {
        Language::English => format!("Delete “{}”?", entry.name),
        Language::French => format!("Supprimer « {} » ?", entry.name),
        Language::Spanish => format!("¿Eliminar «{}»?", entry.name),
    };
    let mut body = col().gap(10.0).child(copy(title, kit));
    let mut disabled = false;
    if usage.is_used() {
        let impact = match lang {
            Language::English => format!(
                "Affected tracks: {} · Affected tandas: {}",
                usage.tracks, usage.tandas
            ),
            Language::French => format!(
                "Morceaux concernés : {} · Tandas concernées : {}",
                usage.tracks, usage.tandas
            ),
            Language::Spanish => format!(
                "Temas afectados: {} · Tandas afectadas: {}",
                usage.tracks, usage.tandas
            ),
        };
        let label = lang.tr(
            "Replacement",
            "Entrée de remplacement",
            "Entrada de reemplazo",
        );
        let placeholder = lang.tr(
            "Choose a replacement",
            "Choisir un remplacement",
            "Elegir un reemplazo",
        );
        let options: Vec<_> = options
            .into_iter()
            .filter(|item| item.id != entry.id)
            .collect();
        let selected = replacement.and_then(|replacement| {
            options
                .iter()
                .position(|item| item.id == replacement.id && item.name == replacement.name)
        });
        disabled = selected.is_none();
        let names = options.iter().map(|item| item.name.clone()).collect();
        let choose = move |app: &mut App, index: usize| {
            if let Some(Edit::Delete { replacement, .. }) = app
                .audio
                .reference_panel_mut()
                .and_then(|panel| panel.edit.as_mut())
            {
                *replacement = Some(options[index].clone());
            }
        };
        let key = "reference-replacement";
        let field = if matches!(kind, Kind::Orchestra | Kind::Singer) {
            ui::search_select(app, key, label, names, selected, placeholder, choose)
                .fill()
                .build(kit, layers)
        } else {
            ui::select(app, key, label, names, selected, placeholder, choose)
                .appearance(SelectAppearance::Field)
                .fill()
                .build(kit, layers)
        };
        body = body
            .child(copy(impact, kit))
            .child(copy(label, kit))
            .child(field);
    }
    body.child(
        row()
            .gap(8.0)
            .justify_end()
            .child(
                action(lang.cancel())
                    .variant(ButtonVariant::Outline)
                    .on_press(cancel_edit)
                    .build(kit),
            )
            .child(
                action(lang.tr("Delete", "Supprimer", "Eliminar"))
                    .variant(ButtonVariant::Danger)
                    .disabled(disabled)
                    .on_press(save)
                    .build(kit)
                    .no_press_on_return()
                    .key("reference-confirm-delete"),
            ),
    )
    .into()
}

fn save(app: &mut App) {
    let lang = app.language();
    let (Some(panel), Ok((_, settings))) = (app.audio.reference_panel_mut(), &mut app.catalog)
    else {
        return;
    };
    let (Some(kind), Some(edit)) = (panel.kind(), &mut panel.edit) else {
        return;
    };
    let result = (|| {
        let tx = settings
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let refresh = match edit {
            Edit::Name { entry, input } => {
                let name = input.text.trim();
                if name.is_empty() {
                    return Err(lang
                        .tr("Enter a name.", "Saisissez un nom.", "Introduce un nombre.")
                        .into());
                }
                if kind.name_taken(&tx, entry.as_ref(), name)? {
                    return Err(lang
                        .tr(
                            "This name is already in use.",
                            "Ce nom est déjà utilisé.",
                            "Este nombre ya está en uso.",
                        )
                        .into());
                }
                kind.save_name(&tx, entry.as_ref(), name)?;
                entry.is_some()
            }
            Edit::Delete {
                entry,
                usage,
                replacement,
            } => {
                let current = kind.usage(&tx, entry.id)?;
                if current != *usage {
                    *usage = current;
                    return Err(lang.tr(
                        "The number of affected items changed. Review the counts and confirm again.",
                        "Le nombre d’éléments concernés a changé. Vérifiez les nouveaux chiffres et confirmez à nouveau.",
                        "El número de elementos afectados cambió. Revisa las cifras y vuelve a confirmar.",
                    ).into());
                }
                let chosen = if current.is_used() {
                    Some(replacement.as_ref().ok_or_else(|| {
                        lang.tr(
                            "Choose a replacement.",
                            "Choisissez une entrée de remplacement.",
                            "Elige una entrada de reemplazo.",
                        )
                    })?)
                } else {
                    None
                };
                kind.remove(&tx, entry, chosen)?;
                current.is_used() || kind == Kind::Orchestra
            }
        };
        let updated = refresh.then(|| catalog::read(&tx)).transpose()?;
        tx.commit()?;
        Ok::<_, Box<dyn std::error::Error>>(updated)
    })();
    match result {
        Ok(updated) => {
            cancel_edit(app);
            if let Some(updated) = updated {
                app.reference_data_changed(updated);
            }
        }
        Err(error) => panel.error = Some(error.to_string()),
    }
}
