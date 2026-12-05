use super::{drag_entries, TitleKey};
use crate::{
    broadcast::{graph_groups, graph_tandas, Broadcast, BroadcastTanda, Entry, QueueDrag, Removal},
    i18n::Language,
    music_ui::TRASH_ICON,
    tandas,
    track_color,
    ui::{self, App},
};
use rune::{col, el, icon, row, text, Cursor, El, Icon, Live, ScrollSpec, TextStyle};
use crate::appearance::{Button, IconButton, Role};
use rune_kit::{ButtonVariant, Dialog, IconButtonVariant, Kit};

const CONNECTOR: Icon = Icon::svg(
    "broadcast-graph-connector",
    r#"<svg viewBox="0 0 24 24"><path d="M12 0v19m-4-4 4 5 4-5" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/></svg>"#,
);
const SAVE_TANDA: Icon = Icon::svg(
    "broadcast-save-tanda-icon",
    r#"<svg viewBox="0 0 24 24"><path d="M5 3h12l4 4v12a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2Zm2 0v6h9V3M7 21v-8h10v8" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"/></svg>"#,
);

pub(super) struct CardDrop {
    first: i64,
    last: i64,
    rect: Live<[f32; 4]>,
}

impl CardDrop {
    pub fn anchor(&self, y: f32) -> (i64, bool) {
        let [_, top, _, height] = self.rect.get();
        if y >= top + height / 2.0 {
            (self.last, true)
        } else {
            (self.first, false)
        }
    }
}

pub(super) fn can_drop_tanda(
    queue: &Broadcast,
    drag: &QueueDrag,
    anchor: i64,
    after: bool,
) -> bool {
    let Some(current) = queue.current() else {
        return true;
    };
    let Some(current_index) = queue.entries.iter().position(|entry| entry.id == current) else {
        return true;
    };
    // The playing entry keeps its slot. A drop cannot leave it inside the moved block.
    let start = queue
        .entries
        .iter()
        .take_while(|entry| entry.id != anchor)
        .filter(|entry| !drag.ids.contains(&entry.id) && entry.id != current)
        .count()
        + usize::from(after);
    start >= current_index || start + drag.ids.len() <= current_index
}

pub(super) fn view(
    app: &App,
    keys: &[TitleKey],
    render_track: impl Fn(&Entry, &TitleKey) -> El,
) -> El {
    let mut offset = 0;
    col()
        .key("broadcast-graph")
        .w_full()
        .items_center()
        .children(
            graph_groups(&app.audio.broadcast.entries).flat_map(|group| {
                let connector = (offset != 0).then(|| {
                    row().w_full().justify_center().child(
                        icon(&CONNECTOR, 24.0)
                            .color(app.kit.c.text_muted)
                            .a11y_hidden(),
                    )
                });
                let group_keys = &keys[offset..offset + group.len()];
                offset += group.len();
                [connector, Some(card(app, group, group_keys, &render_track))]
                    .into_iter()
                    .flatten()
            }),
        )
}

fn card(
    app: &App,
    entries: &[Entry],
    keys: &[TitleKey],
    render_track: &impl Fn(&Entry, &TitleKey) -> El,
) -> El {
    let queue = &app.audio.broadcast;
    let lang = app.language();
    let first = entries[0].id;
    let last = entries[entries.len() - 1].id;
    let cortina = entries[0].cortina;
    let tanda = !cortina;
    let collapsed = tanda && queue.collapsed_tandas.contains(&first);
    let playing = entries
        .iter()
        .find(|entry| Some(entry.id) == queue.current());
    let title = if tanda {
        tanda_title(entries, lang).0
    } else {
        "Cortina".to_owned()
    };
    let cortina_color = cortina
        .then(|| app.track_color(None, &entries[0].musical_type, true))
        .flatten();
    let card_color = if cortina {
        cortina_color
    } else {
        track_color::most_common(entries.iter().filter_map(|entry| {
            app.track_color(entry.color, &entry.musical_type, false)
        }))
    };
    let background = card_color
        .unwrap_or_else(|| app.palette().color(Role::Cards).unwrap_or(app.kit.c.layer_01));
    let kit = &app.surface_kit(background);
    let border = if cortina_color.is_some() {
        app.broadcast_colors.cortina_border
    } else {
        kit.c.text_accent
    };
    let insertion = queue
        .drag
        .as_ref()
        .filter(|drag| drag.whole_tanda || collapsed)
        .and_then(|drag| drag.target);
    let line = |anchor, after| {
        el().w_full().h(2.0).fill(kit.c.text_accent).opacity(
            if insertion == Some((anchor, after)) {
                1.0
            } else {
                0.0
            },
        )
    };
    let rect = Live::new([0.0; 4]);
    let header = row()
        .w_full()
        .center_y()
        .gap(6.0)
        .children((tanda && playing.is_none()).then(|| {
            let moving = queue
                .drag
                .as_ref()
                .is_some_and(|drag| drag.whole_tanda && drag.source == first);
            let label = lang.tr("Move the tanda", "Déplacer la tanda", "Mover la tanda");
            el().key("broadcast-drag-tanda")
                .hit()
                .padding(6.0)
                .label(label)
                .help(label)
                .cursor(if moving {
                    Cursor::Grabbing
                } else {
                    Cursor::Grab
                })
                .on_drag(move |app: &mut App, drag, tx| drag_entries(app, first, true, drag, tx))
                .child(
                    icon(&ui::GRIP_ICON, 16.0)
                        .color(kit.c.text_accent)
                        .a11y_hidden(),
                )
        }))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .child(
                    text(&title)
                        .font(if tanda {
                            TextStyle::new(18.0, 670.0)
                        } else {
                            kit.ty.body_medium
                        })
                        .color(kit.c.text_base)
                        .wrap(),
                )
                .children(playing.filter(|_| collapsed).map(|entry| {
                    let label = lang.tr("On air", "En cours de diffusion", "En reproducción");
                    ui::copy(format!("{label} : {}", entry.title(lang)), kit)
                        .color(kit.c.text_accent)
                })),
        )
        .children(tanda.then(|| {
            let label = lang.tr("Save tanda", "Enregistrer la tanda", "Guardar la tanda");
            IconButton::new(&SAVE_TANDA)
                .variant(IconButtonVariant::Ghost)
                .label(label)
                .help(label)
                .on_press(move |app: &mut App| {
                    let lang = app.language();
                    let draft = graph_tandas(&app.audio.broadcast.entries)
                        .find(|group| group[0].id == first)
                        .map(|group| draft(group, lang));
                    if let Some(draft) = draft {
                        tandas::open_broadcast(app, draft);
                    }
                })
                .build(kit)
                .key("broadcast-save-tanda")
        }))
        .child({
            let (label, removal, key) = if cortina {
                (
                    lang.tr("Remove cortina", "Retirer la cortina", "Quitar la cortina"),
                    Removal::Track(first),
                    "broadcast-remove-cortina",
                )
            } else {
                (
                    lang.tr("Remove tanda", "Retirer la tanda", "Quitar la tanda"),
                    Removal::Tanda(first),
                    "broadcast-remove-tanda",
                )
            };
            IconButton::new(&TRASH_ICON)
                .variant(IconButtonVariant::Ghost)
                .label(label)
                .help(label)
                .disabled(playing.is_some())
                .on_press(move |app: &mut App| {
                    app.audio.broadcast.pending_removal = Some(removal);
                })
                .build(kit)
                .key(key)
        })
        .children(tanda.then(|| {
            let label = if collapsed {
                lang.tr("Expand tanda", "Déplier la tanda", "Expandir la tanda")
            } else {
                lang.tr("Collapse tanda", "Replier la tanda", "Plegar la tanda")
            };
            IconButton::new(if collapsed {
                kit.glyph.caret_right
            } else {
                kit.glyph.chevron_down
            })
            .variant(IconButtonVariant::Ghost)
            .label(label)
            .help(label)
            .on_press(move |app: &mut App| {
                let collapsed = &mut app.audio.broadcast.collapsed_tandas;
                if !collapsed.remove(&first) {
                    collapsed.insert(first);
                }
            })
            .build(kit)
            .expanded(!collapsed)
            .key("broadcast-collapse-tanda")
        }));
    col()
        .key(if tanda {
            format!("broadcast-tanda-{first}")
        } else {
            format!("broadcast-card-{first}")
        })
        .hit()
        .drawn_rect_into(&rect)
        .data(CardDrop { first, last, rect })
        .w_frac(0.8)
        .child(line(first, false))
        .child(
            col()
                .w_full()
                .padding(6.0)
                .gap(4.0)
                .radius(8.0)
                .border(1.0, border)
                .fill(background)
                .child(header)
                .children(
                    entries
                        .iter()
                        .zip(keys)
                        .filter(|_| !collapsed)
                        .map(|(entry, key)| render_track(entry, key)),
                ),
        )
        .child(line(last, true))
}

fn draft(entries: &[Entry], lang: Language) -> BroadcastTanda {
    let (title, orchestra, musical_type) = tanda_title(entries, lang);
    BroadcastTanda {
        title,
        orchestra,
        musical_type,
        entries: entries.to_vec(),
    }
}

pub(super) fn tanda_title(entries: &[Entry], lang: Language) -> (String, i64, i64) {
    let types = tandas::rank_choices(
        entries
            .iter()
            .map(|entry| (entry.musical_type_id, entry.musical_type.as_str())),
    );
    let orchestras = tandas::rank_choices(
        entries
            .iter()
            .map(|entry| (entry.orchestra_id, entry.orchestra_name.as_str())),
    );
    let type_names = types.iter().enumerate().map(|(index, &(_, name, count))| {
        let plural = index == 0 && count > 1;
        match (lang, index == 0, name, plural) {
            (Language::French, false, "Tango", _) => "tango",
            (Language::French, false, "Vals", _) => "valse",
            (Language::French, false, "Milonga", _) => "milonga",
            (_, _, "Tango", true) => "Tangos",
            (_, _, "Vals", true) => "Valses",
            (_, _, "Milonga", true) => "Milongas",
            (Language::French, _, "Vals", _) => "Valse",
            _ => name,
        }
    });
    let types_label = join_names(type_names, lang);
    let orchestras_label = join_names(orchestras.iter().map(|&(_, name, _)| name), lang);
    (
        format!("{types_label}, {orchestras_label}"),
        orchestras[0].0,
        types[0].0,
    )
}

fn join_names<'a>(names: impl Iterator<Item = &'a str>, lang: Language) -> String {
    let names: Vec<_> = names.collect();
    match names.split_last() {
        Some((last, rest)) if !rest.is_empty() => {
            let conjunction = lang.tr("and", "et", "y");
            format!("{} {conjunction} {last}", rest.join(", "))
        }
        Some((only, _)) => (*only).to_owned(),
        None => String::new(),
    }
}

pub(super) fn save_controls(app: &App, kit: &Kit) -> El {
    let queue = &app.audio.broadcast;
    let lang = app.language();
    col()
        .w_full()
        .gap(4.0)
        .child(
            Button::new(lang.tr(
                "Save all tandas",
                "Enregistrer les tandas",
                "Guardar las tandas",
            ))
            .icon(&SAVE_TANDA)
            .variant(ButtonVariant::Outline)
            .disabled(graph_tandas(&queue.entries).next().is_none())
            .on_press(|app: &mut App| {
                let lang = app.language();
                let queue = &mut app.audio.broadcast;
                queue.tanda_notice = None;
                queue.pending_tandas = graph_tandas(&queue.entries)
                    .map(|group| draft(group, lang))
                    .collect();
            })
            .build(kit)
            .w_full()
            .key("broadcast-save-all-tandas"),
        )
        .children(
            queue
                .tanda_notice
                .as_ref()
                .map(|notice| ui::copy(notice, kit)),
        )
}

pub(super) fn save_dialog(app: &App, layers: &mut Vec<El>) {
    let kit = &app.dialog_kit();
    let lang = app.language();
    let close = |app: &mut App| app.audio.broadcast.pending_tandas.clear();
    let drafts = &app.audio.broadcast.pending_tandas;
    let summary = col().w_full().gap(6.0).children(
        drafts
            .iter()
            .enumerate()
            .map(|(index, draft)| ui::copy(format!("{}. {}", index + 1, draft.title), kit)),
    );
    Dialog::new(
        "broadcast-save-tandas",
        lang.tr(
            "Save all tandas?",
            "Enregistrer toutes les tandas ?",
            "¿Guardar todas las tandas?",
        ),
    )
    .open(true)
    .fit()
    .description(lang.tr(
        "Tandas with the same tracks in the same order will be skipped.",
        "Les tandas qui contiennent les mêmes morceaux dans le même ordre seront ignorées.",
        "Se omitirán las tandas que contengan los mismos temas en el mismo orden.",
    ))
    .close_label(lang.close())
    .on_close(close)
    .child(
        col()
            .padding(12.0)
            .gap(10.0)
            .min_h(0.0)
            .child(
                kit.scroll_bar(
                    col()
                        .w_full()
                        .max_h(180.0)
                        .scroll(ScrollSpec::default())
                        .child(summary),
                ),
            )
            .child(
                row()
                    .justify_end()
                    .gap(8.0)
                    .child(ui::action(lang.cancel()).on_press(close).build(kit))
                    .child(
                        ui::action(lang.tr("Save", "Enregistrer", "Guardar"))
                            .on_press(tandas::save_broadcast_batch)
                            .build(kit)
                            .key("broadcast-confirm-save-tandas"),
                    ),
            ),
    )
    .build(kit, layers);
}
