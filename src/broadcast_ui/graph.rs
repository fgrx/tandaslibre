use super::{drag_entries, edit_queue, TitleKey};
use crate::{
    audio_ui::{queue_duration_label, sum_durations},
    broadcast::{graph_groups, graph_tandas, Broadcast, BroadcastTanda, Edit, Entry, QueueDrag, Removal},
    i18n::Language,
    music_ui::TRASH_ICON,
    tandas,
    track_color,
    ui::{self, App},
};
use crate::appearance::{IconButton, Role};
use rune::{col, el, icon, row, text, Cursor, El, Icon, Live, TextStyle};
use rune_kit::IconButtonVariant;
use std::collections::HashSet;

const CONNECTOR: Icon = Icon::svg(
    "broadcast-graph-connector",
    r#"<svg viewBox="0 0 24 24"><path d="M12 0v19m-4-4 4 5 4-5" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/></svg>"#,
);
const SAVE_TANDA: Icon = Icon::svg(
    "broadcast-save-tanda-icon",
    r#"<svg viewBox="0 0 24 24"><path d="M5 3h12l4 4v12a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2Zm2 0v6h9V3M7 21v-8h10v8" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"/></svg>"#,
);
const MOVE_UP: Icon = Icon::svg(
    "broadcast-tanda-up-icon",
    r#"<svg viewBox="0 0 24 24"><path d="M12 19V5m-5 5 5-5 5 5" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"/></svg>"#,
);
const MOVE_DOWN: Icon = Icon::svg(
    "broadcast-tanda-down-icon",
    r#"<svg viewBox="0 0 24 24"><path d="M12 5v14m-5-5 5 5 5-5" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"/></svg>"#,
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
    can_move_tanda(queue, drag.source, anchor, after)
}

fn can_move_tanda(queue: &Broadcast, source: i64, anchor: i64, after: bool) -> bool {
    let active = queue.current().and_then(|current| {
        graph_groups(&queue.entries).find(|group| group.iter().any(|entry| entry.id == current))
    });
    let Some(active) = active else { return true };
    // Keep the entire on-air group together and in place.
    let position = |id| queue.entries.iter().position(|entry| entry.id == id);
    let first = position(active[0].id).unwrap();
    let last = first + active.len() - 1;
    let (Some(source), Some(anchor)) = (position(source), position(anchor)) else { return false };
    (source < first && (anchor < first || (anchor == first && !after)))
        || (source > last && (anchor > last || (anchor == last && after)))
}

pub(super) fn view(
    app: &App,
    keys: &[TitleKey],
    compact: bool,
    render_track: impl Fn(&Entry, &TitleKey) -> El,
) -> El {
    let queue = &app.audio.broadcast;
    let graph = queue.graph_view;
    let groups: Vec<_> = graph_groups(&queue.entries).collect();
    let mut offset = 0;
    col()
        .key(if graph { "broadcast-graph" } else { "broadcast-queue-groups" })
        .w_full()
        .items_center()
        .gap(if graph { 0.0 } else { 4.0 })
        .children(
            groups.iter().enumerate().flat_map(|(index, group)| {
                let connector = (graph && offset != 0).then(|| {
                    row().w_full().justify_center().child(
                        icon(&CONNECTOR, 24.0)
                            .color(app.kit.c.text_muted)
                            .a11y_hidden(),
                    )
                });
                let group_keys = &keys[offset..offset + group.len()];
                offset += group.len();
                let neighbors = [
                    index.checked_sub(1).map(|previous| groups[previous][0].id),
                    groups.get(index + 1).and_then(|group| group.last()).map(|entry| entry.id),
                ];
                let card = card(app, group, group_keys, neighbors, compact, &render_track);
                [connector, Some(card)]
                    .into_iter()
                    .flatten()
            }),
        )
}

fn card(
    app: &App,
    entries: &[Entry],
    keys: &[TitleKey],
    neighbors: [Option<i64>; 2],
    compact: bool,
    render_track: &impl Fn(&Entry, &TitleKey) -> El,
) -> El {
    let queue = &app.audio.broadcast;
    let graph = queue.graph_view;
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
    let heading = col()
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
        .children(tanda.then(|| {
            let duration = sum_durations(entries.iter().map(|entry| app.audio.broadcast_duration(entry)));
            let estimated = entries.iter().any(|entry| app.audio.broadcast_duration_estimated(entry));
            text(queue_duration_label(duration, estimated))
                .key("broadcast-tanda-duration")
                .font(kit.ty.ui)
                .color(kit.c.text_muted)
        }))
        .children(playing.filter(|_| collapsed).map(|entry| {
            let label = lang.tr("On air", "En cours de diffusion", "En reproducción");
            ui::copy(format!("{label} : {}", entry.title(lang)), kit)
                .color(kit.c.text_accent)
        }));
    let heading = if tanda && playing.is_none() {
        let moving = queue
            .drag
            .as_ref()
            .is_some_and(|drag| drag.whole_tanda && drag.source == first);
        heading
            .key("broadcast-drag-tanda")
            .help(lang.tr(
                "Drag to move the tanda",
                "Faire glisser pour déplacer la tanda",
                "Arrastra para mover la tanda",
            ))
            .cursor(if moving {
                Cursor::Grabbing
            } else {
                Cursor::Grab
            })
            .on_drag(move |app: &mut App, drag, tx| drag_entries(app, first, true, drag, tx))
    } else {
        heading
    };
    let header = row()
        .w_full()
        .center_y()
        .gap(6.0)
        .child(heading)
        .children(neighbors.into_iter().zip([false, true]).map(|(anchor, down)| {
            let (glyph, label, key) = match (cortina, down) {
                (true, false) => (&MOVE_UP, lang.tr("Move cortina up", "Monter la cortina", "Subir la cortina"), "broadcast-cortina-up"),
                (true, true) => (&MOVE_DOWN, lang.tr("Move cortina down", "Descendre la cortina", "Bajar la cortina"), "broadcast-cortina-down"),
                (false, false) => (&MOVE_UP, lang.tr("Move tanda up", "Monter la tanda", "Subir la tanda"), "broadcast-tanda-up"),
                (false, true) => (&MOVE_DOWN, lang.tr("Move tanda down", "Descendre la tanda", "Bajar la tanda"), "broadcast-tanda-down"),
            };
            let anchor = anchor.filter(|&anchor| can_move_tanda(queue, first, anchor, down));
            IconButton::new(glyph)
                .variant(IconButtonVariant::Ghost)
                .label(label)
                .help(label)
                .disabled(anchor.is_none())
                .on_press(move |app: &mut App| {
                    let Some(anchor) = anchor else { return };
                    let queue = &app.audio.broadcast;
                    if !can_move_tanda(queue, first, anchor, down) {
                        return;
                    }
                    let Some(group) = graph_groups(&queue.entries).find(|group| group[0].id == first) else {
                        return;
                    };
                    let ids: HashSet<_> = group.iter().map(|entry| entry.id).collect();
                    edit_queue(app, Edit::Move { ids: &ids, anchor, after: down, whole_tanda: true });
                })
                .build(kit)
                .key(key)
        }))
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
            if graph {
                format!("broadcast-tanda-{first}")
            } else {
                format!("broadcast-list-tanda-{first}")
            }
        } else {
            format!("broadcast-card-{first}")
        })
        .hit()
        .drawn_rect_into(&rect)
        .data(CardDrop { first, last, rect })
        .w_frac(if graph && !compact { 0.8 } else { 1.0 })
        .child(line(first, false))
        .child(
            col()
                .w_full()
                .padding(6.0)
                .gap(4.0)
                .radius(8.0)
                .border(if graph { 1.0 } else { 0.0 }, border)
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
