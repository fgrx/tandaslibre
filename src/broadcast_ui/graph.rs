use super::{drag_entries, edit_queue, TitleKey};
use crate::appearance::{readable_ink, IconButton, Role};
use crate::{
    audio_ui::{queue_duration_label, sum_durations},
    broadcast::{
        graph_groups, graph_tandas, Broadcast, BroadcastTanda, Edit, Entry, QueueDrag, QueueTarget,
        Removal,
    },
    i18n::Language,
    music_ui::{ADD_ICON, TRASH_ICON},
    tandas, track_color,
    ui::{self, App},
};
use rune::{col, el, icon, row, text, Color, Cursor, El, Icon, Live, TextStyle};
use rune_kit::{ButtonVariant, Dialog, IconButtonVariant, Menu, MenuItem};
use std::collections::HashSet;

const SCHEDULED: Icon = Icon::svg(
    "broadcast-scheduled",
    r#"<svg viewBox="0 0 24 24"><g fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="10"/><path d="m7.5 12 3 3 6-6"/></g></svg>"#,
);
const CONNECTOR: Icon = Icon::svg(
    "broadcast-graph-connector",
    r#"<svg viewBox="0 0 24 24"><path d="M12 0v19m-4-4 4 5 4-5" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/></svg>"#,
);
pub(crate) const SAVE_TANDA: Icon = Icon::svg(
    "broadcast-save-tanda-icon",
    r#"<svg viewBox="0 0 24 24"><path d="M5 3h12l4 4v12a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2Zm2 0v6h9V3M7 21v-8h10v8" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"/></svg>"#,
);
pub(crate) const MOVE_UP: Icon = Icon::svg(
    "broadcast-tanda-up-icon",
    r#"<svg viewBox="0 0 24 24"><path d="M12 19V5m-5 5 5-5 5 5" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"/></svg>"#,
);
pub(crate) const MOVE_DOWN: Icon = Icon::svg(
    "broadcast-tanda-down-icon",
    r#"<svg viewBox="0 0 24 24"><path d="M12 5v14m-5-5 5 5 5-5" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"/></svg>"#,
);

pub(super) struct CardDrop {
    first: i64,
    last: i64,
    rect: Live<[f32; 4]>,
}

pub(super) struct AlternativeDrop(pub i64);

pub(super) struct SavedTandaDrop {
    before: i64,
    after: QueueTarget,
    rect: Live<[f32; 4]>,
}

impl SavedTandaDrop {
    pub(super) fn target(&self, y: f32) -> QueueTarget {
        let [_, top, _, height] = self.rect.get();
        if y < top + height / 2.0 {
            QueueTarget::Before(self.before)
        } else {
            self.after
        }
    }
}

fn insertion_line(app: &App) -> El {
    el().key("broadcast-tanda-insertion")
        .pin(Some(0.0), Some(0.0), Some(0.0), None)
        .h(3.0).fill(app.kit.c.text_accent).inert().a11y_hidden()
}

pub(super) struct SlotDrop {
    target: i64,
    rect: Live<[f32; 4]>,
}

impl SlotDrop {
    pub fn side_target(&self, x: f32, y: f32) -> Option<i64> {
        let [left, top, width, height] = self.rect.get();
        (x >= left + width * 0.72 && (top..=top + height).contains(&y)).then_some(self.target)
    }
}

fn add_label(lang: Language, cortina: bool) -> &'static str {
    if cortina {
        return lang.tr(
            "Add a parallel cortina",
            "Ajouter une cortina en parallèle",
            "Añadir una cortina en paralelo",
        );
    }
    lang.tr(
        "Add a parallel tanda",
        "Ajouter une tanda en parallèle",
        "Añadir una tanda en paralelo",
    )
}

fn cortina_choices(app: &App) -> Vec<(i64, String)> {
    let Ok((catalog, _)) = &app.catalog else {
        return Vec::new();
    };
    let mut choices: Vec<_> = catalog
        .music_tracks
        .iter()
        .filter(|t| t.is_cortina && t.playback_path().is_some())
        .map(|t| {
            let mut title = t.display_title(app.language());
            if let Some(artist) = t.artist.as_deref().filter(|s| !s.is_empty()) {
                title.push_str(" · ");
                title.push_str(artist);
            }
            (t.id, title)
        })
        .collect();
    choices.sort_by(|a, b| a.1.cmp(&b.1));
    choices
}

fn enqueue_cortina(app: &mut App, id: i64, target: QueueTarget) {
    let Ok((catalog, settings)) = &app.catalog else {
        return;
    };
    let Some(path) = catalog
        .music_tracks
        .iter()
        .find(|t| t.id == id && t.is_cortina)
        .and_then(|t| t.playback_path())
        .filter(|p| p.is_file())
    else {
        app.audio.broadcast.error = Some(ui::missing_file_label(app.language()).into());
        return;
    };
    match app.audio.broadcast.enqueue_tracks(
        settings,
        &[(id, path)],
        false,
        None,
        target,
    ) {
        Ok(duplicates) => app.audio.notify_broadcast_added(settings, 1, &duplicates),
        Err(error) => app.audio.broadcast.error = Some(error),
    }
}

pub(crate) fn insertion_label(lang: Language, before: bool) -> &'static str {
    if before {
        lang.tr(
            "Insert a tanda here",
            "Insérer une tanda ici",
            "Insertar una tanda aquí",
        )
    } else {
        lang.tr(
            "Add a tanda at the end",
            "Ajouter une tanda à la fin",
            "Añadir una tanda al final",
        )
    }
}

fn add_cortina_label(lang: Language) -> &'static str {
    lang.tr("Add a cortina", "Ajouter une cortina", "Añadir una cortina")
}

pub(super) fn add_menu(app: &App, target: QueueTarget) -> Menu {
    let lang = app.language();
    let key = match target {
        QueueTarget::Before(id) => format!("broadcast-add-before-{id}"),
        QueueTarget::End => "broadcast-add-end".into(),
        QueueTarget::Parallel(_) | QueueTarget::Track { .. } => unreachable!("no add menu here"),
    };
    Menu::new(key)
        .label("Tanda / Cortina")
        .open(app.audio.broadcast.add_menu == Some(target))
        .on_close(|app: &mut App| app.audio.broadcast.add_menu = None)
        .item(MenuItem::new(lang.tr("Add a tanda", "Ajouter une tanda", "Añadir una tanda"))
            .key("broadcast-add-tanda")
            .on_select_tx(move |app: &mut App, tx| {
                app.audio.broadcast.add_menu = None;
                let title = insertion_label(lang, matches!(target, QueueTarget::Before(_)));
                tandas::pick_for_broadcast(app, target, title, tx);
            }))
        .item(MenuItem::new(add_cortina_label(lang))
            .key("broadcast-add-cortina")
            .on_select(move |app: &mut App| {
                app.audio.broadcast.add_menu = None;
                crate::ball::suggestion::reset(app);
                app.audio.broadcast.cortina_picker = Some(target);
            }))
}

pub(super) fn add_button(app: &App, before: Option<i64>) -> El {
    let label = app.language().tr(
        "Insert a tanda or cortina here",
        "Insérer une tanda ou une cortina ici",
        "Insertar una tanda o una cortina aquí",
    );
    let ink = app.kit.c.text_muted;
    let target = before.map_or(QueueTarget::End, QueueTarget::Before);
    let open = move |app: &mut App| {
        app.audio.broadcast.add_menu = Some(target);
    };
    let button = if let Some(id) = before {
        let mut kit = app.kit.clone();
        kit.c.text_base = ink;
        IconButton::new(&ADD_ICON)
            .variant(IconButtonVariant::Ghost)
            .label(label)
            .help(label)
            .on_press(open)
            .build(&kit)
            .key(format!("broadcast-before-{id}"))
    } else {
        ui::action("Tanda / Cortina")
            .icon(&ADD_ICON)
            .variant(ButtonVariant::Submit)
            .on_press(open)
            .build(&app.kit)
            .key("broadcast-append")
    };
    col()
        .w_full()
        .items_center()
        .pb(if before.is_none() { 8.0 } else { 0.0 })
        .data(target)
        .children((before.is_none() && app.music.broadcast_insertion() == Some(target))
            .then(|| insertion_line(app)))
        .child(el().w(1.5).h(8.0).fill(ink))
        .child(add_menu(app, target).trigger(button).build_trigger(&app.kit))
        .children(before.map(|_| icon(&CONNECTOR, 16.0).color(ink).a11y_hidden()))
}

pub(super) fn cortina_picker(app: &App, target: QueueTarget, layers: &mut Vec<El>) {
    if crate::ball::suggestion::dialog(app, layers) { return; }
    let lang = app.language();
    let kit = &crate::ball::suggestion::dialog_kit(app);
    let choices = cortina_choices(app);
    let empty = choices.is_empty();
    let mut popup = Vec::new();
    let close = |app: &mut App| {
        app.open_select = None;
        app.audio.broadcast.cortina_picker = None;
    };
    let select = ui::search_select(
        app,
        "broadcast-alternative-choice",
        "Cortina",
        choices.iter().map(|(_, label)| label.clone()).collect(),
        None,
        lang.tr("Choose a cortina", "Choisir une cortina", "Elegir una cortina"),
        move |app, index| {
            if let Some(&(id, _)) = choices.get(index) {
                close(app);
                enqueue_cortina(app, id, target);
            }
        },
    )
    .fill()
    .build(kit, &mut popup);
    let parallel = matches!(target, QueueTarget::Parallel(_));
    let title = if parallel { add_label(lang, true) } else { add_cortina_label(lang) };
    Dialog::new("broadcast-alternative-picker", title)
        .open(true).width(460.0).fit()
        .description(if empty {
            lang.tr(
                "No cortinas with audio in the library.",
                "Aucune cortina avec fichier audio dans la bibliothèque.",
                "No hay cortinas con audio en la biblioteca.",
            )
        } else if parallel {
            lang.tr(
                "Choose a cortina from the library or drag a cortina to the right of another in the graph.",
                "Choisis une cortina dans la bibliothèque ou glisse une cortina à droite d’une autre dans le graphe.",
                "Elige una cortina de la biblioteca o arrastra una cortina a la derecha de otra en el gráfico.",
            )
        } else {
            lang.tr(
                "Choose a cortina from the library.",
                "Choisis une cortina dans la bibliothèque.",
                "Elige una cortina de la biblioteca.",
            )
        })
        .close_label(lang.close()).on_close(close)
        .child(col().padding(12.0).gap(12.0)
            .children((!empty).then_some(select))
            .child(row().justify_end().flex_wrap().gap(8.)
                .children((!parallel && !empty).then(|| ui::action(lang.tr(
                    "Automatic cortina", "Cortina automatique", "Cortina automática"))
                    .icon(&ui::BRAIN_ICON)
                    .on_press(move |app: &mut App| crate::ball::suggestion::Kind::Cortina.start(app, target))
                    .build(kit).key("suggest-cortina")))
                .child(el().grow(1.0))
                .child(ui::action(lang.close()).on_press(close).build(kit))))
        .build(kit, layers);
    layers.extend(popup);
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

pub(super) fn can_move_tanda(queue: &Broadcast, source: i64, anchor: i64, after: bool) -> bool {
    if queue.entries.iter().any(|e| e.id == source && !e.active) {
        return true;
    }
    let active = queue.current().and_then(|current| {
        graph_groups(&queue.entries).find(|group| group.iter().any(|entry| entry.id == current))
    });
    let Some(active) = active else { return true };
    // Keep the entire on-air group together and in place.
    let position = |id| queue.entries.iter().position(|entry| entry.id == id);
    let first = position(active[0].id).unwrap();
    let last = first + active.len() - 1;
    let (Some(source), Some(anchor)) = (position(source), position(anchor)) else {
        return false;
    };
    (source < first && (anchor < first || (anchor == first && !after)))
        || (source > last && (anchor > last || (anchor == last && after)))
}

// Arm the exit while confirmation is open. Cancelling leaves the keyed row
// mounted; a successful edit can remove it immediately, even during playback.
fn tanda_exit(view: El) -> El {
    use rune::{Curve, Easing, Edge, Transition};
    let exit = Transition::reveal(Edge::Top)
        .combined(Transition::offset(0., -12.))
        .combined(Transition::scale(0.96))
        .fade_last(0.65);
    view.transition(Transition::asymmetric(Transition::opacity(), exit))
        .transition_motion(crate::motion::ease(0.18), Curve::tween(0.32, Easing::EASE_IN_OUT))
}

pub(super) fn row_ranges(entries: &[Entry]) -> Vec<std::ops::Range<usize>> {
    let groups: Vec<_> = graph_groups(entries).collect();
    // Keep parallel alternatives together: their tallest card sets the row height.
    let mut offset = 0;
    groups
        .chunk_by(|a, b| a[0].slot.is_some() && a[0].slot == b[0].slot)
        .map(|slot| {
            let start = offset;
            offset += slot.iter().map(|group| group.len()).sum::<usize>();
            start..offset
        })
        .collect()
}

pub(super) fn view(
    app: &App,
    keys: Vec<TitleKey>,
    compact: bool,
    render_track: impl Fn(&App, &Entry, &TitleKey) -> El + 'static,
) -> El {
    let queue = &app.audio.broadcast;
    let slots = row_ranges(&queue.entries);
    let heads: Vec<_> = slots
        .iter()
        .map(|range| queue.entries[range.start].id)
        .collect();
    let build = move |app: &App, index: usize| {
        let queue = &app.audio.broadcast;
        let entries = &queue.entries;
        let range = slots[index].clone();
        let mut offset = range.start;
        let groups: Vec<_> = graph_groups(&entries[range]).collect();
        let slot = groups.as_slice();
        let finish = |row: El| {
            if slot.len() == 1 && queue.pending_removal == Some(Removal::Tanda(slot[0][0].id)) {
                tanda_exit(row)
            } else {
                row.transition(rune::Transition::opacity())
                    .transition_motion(crate::motion::ease(0.18), crate::motion::ease(0.14))
            }
        };
        let parallel_drag = queue.drag.as_ref().filter(|drag| {
            drag.whole_tanda && !entries.iter().any(|e| drag.ids.contains(&e.id) && e.played)
        });
        let mut graph = col().w_full().items_center();
        let before = slot[0][0].id;
        if app.music.tanda_folders.dragging_card() || app.music.dragging_tracks() {
            let rect = Live::new([0.0; 4]);
            let after = slots.get(index + 1)
                .map_or(QueueTarget::End, |next| QueueTarget::Before(entries[next.start].id));
            graph = graph.hit().drawn_rect_into(&rect)
                .data(SavedTandaDrop { before, after, rect });
        }
        let neighbors = [
            index.checked_sub(1).map(|i| entries[slots[i].start].id),
            slots.get(index + 1).map(|next| entries[next.end - 1].id),
        ];
        if index != 0 {
            graph = graph.child(add_button(app, Some(slot[0][0].id)));
        }
        if app.music.broadcast_insertion() == Some(QueueTarget::Before(before)) {
            graph = graph.child(insertion_line(app));
        }
        let mut cards = Vec::new();
        let locked = slot
            .iter()
            .flat_map(|group| group.iter())
            .any(|e| e.played || Some(e.id) == queue.current());
        for group in slot {
            let group_keys = &keys[offset..offset + group.len()];
            offset += group.len();
            let card = card(
                app,
                group,
                group_keys,
                neighbors,
                compact,
                slot,
                locked,
                &|entry, key| render_track(app, entry, key),
            );
            let removing_branch = slot.len() > 1
                && queue.pending_removal == Some(Removal::Tanda(group[0].id));
            cards.push(if removing_branch { tanda_exit(card) } else { card });
        }
        let content = if cards.len() == 1 {
            cards.pop().unwrap()
        } else {
            let path = app.kit.c.text_base;
            let muted = path.alpha(0.32);
            let rail = || {
                row()
                    .w_frac(1.0 - 1.0 / slot.len() as f32)
                    .center_y()
                    .children([slot.first(), slot.last()].into_iter().flatten().map(|g| {
                        el().w_frac(0.5)
                            .h(if g[0].active { 4.0 } else { 1.0 })
                            .fill(if g[0].active { path } else { muted })
                    }))
            };
            let legs = || {
                row().w_full().children(slot.iter().map(|g| {
                    let active = g[0].active;
                    row()
                        .w_frac(1.0 / slot.len() as f32)
                        .justify_center()
                        .child(
                            el().w(if active { 4.0 } else { 1.0 })
                                .h(14.0)
                                .fill(if active { path } else { muted }),
                        )
                }))
            };
            col()
                .w_full()
                .items_center()
                .child(rail())
                .child(legs())
                .child(row().w_full().items_stretch().children(cards))
                .child(legs())
                .child(rail())
        };
        let append = (index + 1 == slots.len()).then(|| add_button(app, None));
        if locked || slot.len() >= 3 {
            return finish(graph.child(content).children(append));
        }
        // Include the margin outside a centered card. The overlay never
        // changes card positions while the pointer is moving.
        let target = slot.iter().find(|g| g[0].active).unwrap_or(&slot[0])[0].id;
        let rect = Live::new([0.0; 4]);
        let dragging = parallel_drag.filter(|drag| {
            !slot.iter().any(|g| drag.ids.contains(&g[0].id))
                && queue
                    .entries
                    .iter()
                    .any(|e| e.id == drag.source && e.cortina == slot[0][0].cortina)
        });
        let graph = graph
            .child(
                col()
                    .key(format!("broadcast-slot-{}", slot[0][0].id))
                    .w_full()
                    .items_center()
                    .hit()
                    .drawn_rect_into(&rect)
                    .data(SlotDrop { target, rect })
                    .child(content)
                    .children(dragging.map(|drag| {
                        let over = drag.alternative == Some(target);
                        let ink = app.kit.c.text_base;
                        let paper = readable_ink(Color::WHITE, ink);
                        let lang = app.language();
                        let label = if over {
                            lang.tr("Drop here", "Déposer ici", "Soltar aquí")
                        } else {
                            lang.tr("In parallel", "En parallèle", "En paralelo")
                        };
                        row()
                            .absolute(0.0, 0.0)
                            .w_full()
                            .h_full()
                            .justify_end()
                            .child(
                                col()
                                    .key("broadcast-parallel-drop")
                                    .w_frac(0.28)
                                    .h_full()
                                    .hit()
                                    .data(AlternativeDrop(target))
                                    .items_center()
                                    .justify_center()
                                    .gap(4.0)
                                    .padding(6.0)
                                    .radius(8.0)
                                    .border(if over { 4.0 } else { 2.0 }, ink)
                                    .fill(if over { ink } else { paper.alpha(0.94) })
                                    .children(["+", label].into_iter().map(|s| {
                                        text(s)
                                            .font(TextStyle::new(
                                                if s == "+" { 26.0 } else { 15.0 },
                                                700.0,
                                            ))
                                            .color(if over { paper } else { ink })
                                            .wrap()
                                    })),
                            )
                    })),
            )
            .children(append);
        finish(graph)
    };
    let graph = col().key("broadcast-graph").w_full();
    // Short lists don't benefit from windowing.
    if heads.len() <= 10 {
        return graph.children(
            heads
                .iter()
                .enumerate()
                .map(|(index, id)| build(app, index).key(format!("broadcast-row-{id}"))
                    .animate_layout().frame_motion(rune::Curve::tween(0.30, rune::Easing::EASE_IN_OUT))),
        );
    }
    graph
        .growth(crate::motion::growth())
        .virtual_rows(
            heads.len(),
            if compact { 320.0 } else { 240.0 },
            move |_: &App, index| format!("broadcast-row-{}", heads[index]).into(),
            build,
        )
        .virtual_overscan(0.75, 0.5)
}

pub(super) fn card_color(app: &App, entries: &[Entry]) -> Option<Color> {
    if entries[0].cortina {
        app.track_color(None, &entries[0].musical_type, true)
    } else {
        track_color::most_common(entries.iter()
            .filter_map(|entry| app.track_color(entry.color, &entry.musical_type, false)))
    }
}

fn card(
    app: &App,
    entries: &[Entry],
    keys: &[TitleKey],
    neighbors: [Option<i64>; 2],
    compact: bool,
    slot: &[&[Entry]],
    locked: bool,
    render_track: &impl Fn(&Entry, &TitleKey) -> El,
) -> El {
    let queue = &app.audio.broadcast;
    let count = slot.len();
    let branched = count > 1;
    let active = entries[0].active;
    let lang = app.language();
    let first = entries[0].id;
    let last = entries[entries.len() - 1].id;
    let cortina = entries[0].cortina;
    let tanda = !cortina;
    let collapsed = tanda
        && slot
            .iter()
            .all(|group| queue.collapsed_tandas.contains(&group[0].id));
    let playing = entries
        .iter()
        .find(|entry| Some(entry.id) == queue.current());
    let title = if tanda {
        tanda_title(entries, lang).0
    } else {
        "Cortina".to_owned()
    };
    let card_color = card_color(app, entries);
    let background = card_color.unwrap_or_else(|| {
        app.palette()
            .color(Role::Cards)
            .unwrap_or(app.kit.c.layer_01)
    });
    let kit = &app.surface_kit(background);
    let border = if cortina && card_color.is_some() {
        app.broadcast_colors.cortina_border
    } else {
        kit.c.text_accent
    };
    let insertion = queue
        .drag
        .as_ref()
        .filter(|drag| drag.whole_tanda || collapsed)
        .and_then(|drag| drag.target);
    let line = |anchor, after| crate::motion::insertion(insertion == Some((anchor, after)), kit);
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
            let duration = sum_durations(
                entries
                    .iter()
                    .map(|entry| app.audio.broadcast_duration(entry)),
            );
            let estimated = entries
                .iter()
                .any(|entry| app.audio.broadcast_duration_estimated(entry));
            text(queue_duration_label(duration, estimated))
                .key("broadcast-tanda-duration")
                .font(kit.ty.ui)
                .color(kit.c.text_muted)
        }))
        .children(playing.filter(|_| collapsed).map(|entry| {
            let label = lang.tr("On air", "En cours de diffusion", "En reproducción");
            ui::copy(format!("{label} : {}", entry.title(lang)), kit).color(kit.c.text_accent)
        }));
    let draggable = |element: El| {
        if playing.is_some() {
            return element;
        }
        let moving = queue
            .drag
            .as_ref()
            .is_some_and(|drag| drag.whole_tanda && drag.source == first);
        element
            .help(if cortina { lang.tr(
                "Drag to reorder or drop to the right of another cortina to add it in parallel",
                "Glisser pour déplacer la cortina, ou la déposer à droite d’une autre pour la mettre en parallèle",
                "Arrastra para mover la cortina o suéltala a la derecha de otra para ponerla en paralelo",
            ) } else { lang.tr(
                "Drag up or down to reorder, or to the right of another tanda to add it in parallel",
                "Glisser vers le haut ou le bas pour déplacer la tanda, ou à droite d’une autre pour la mettre en parallèle",
                "Arrastra hacia arriba o abajo para mover la tanda, o a la derecha de otra para ponerla en paralelo",
            ) })
            .cursor(if moving {
                Cursor::Grabbing
            } else {
                Cursor::Grab
            })
            .on_drag(move |app: &mut App, drag, tx| {
                let whole_card = tanda || !app.audio.broadcast.selected.contains(&first);
                drag_entries(app, first, whole_card, drag, tx)
            })
    };
    let heading = if cortina {
        heading.key("broadcast-drag-cortina")
    } else {
        draggable(heading.key("broadcast-drag-tanda"))
    };
    let header = if branched { col() } else { row().center_y() }
        .w_full()
        .gap(6.0)
        .child(heading)
        .child(
            if branched { row().w_full() } else { row() }
                .center_y()
                .justify_end()
                .gap(4.0)
                .flex_wrap()
                .children(
                    neighbors
                        .into_iter()
                        .zip([false, true])
                        .map(|(anchor, down)| {
                            let (glyph, label, key) = match (cortina, down) {
                                (true, false) => (
                                    &MOVE_UP,
                                    lang.tr(
                                        "Move cortina up",
                                        "Monter la cortina",
                                        "Subir la cortina",
                                    ),
                                    "broadcast-cortina-up",
                                ),
                                (true, true) => (
                                    &MOVE_DOWN,
                                    lang.tr(
                                        "Move cortina down",
                                        "Descendre la cortina",
                                        "Bajar la cortina",
                                    ),
                                    "broadcast-cortina-down",
                                ),
                                (false, false) => (
                                    &MOVE_UP,
                                    lang.tr("Move tanda up", "Monter la tanda", "Subir la tanda"),
                                    "broadcast-tanda-up",
                                ),
                                (false, true) => (
                                    &MOVE_DOWN,
                                    lang.tr(
                                        "Move tanda down",
                                        "Descendre la tanda",
                                        "Bajar la tanda",
                                    ),
                                    "broadcast-tanda-down",
                                ),
                            };
                            let anchor =
                                anchor.filter(|&anchor| can_move_tanda(queue, first, anchor, down));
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
                                    let Some(group) = graph_groups(&queue.entries)
                                        .find(|group| group[0].id == first)
                                    else {
                                        return;
                                    };
                                    let ids: HashSet<_> =
                                        group.iter().map(|entry| entry.id).collect();
                                    edit_queue(
                                        app,
                                        Edit::Move {
                                            ids: &ids,
                                            anchor,
                                            after: down,
                                            whole_tanda: true,
                                        },
                                    );
                                })
                                .build(kit)
                                .key(key)
                        }),
                )
                .children(tanda.then(|| {
                    let label = lang.tr("Save tanda", "Enregistrer la tanda", "Guardar la tanda");
                    IconButton::new(&SAVE_TANDA)
                        .variant(IconButtonVariant::Ghost)
                        .label(label)
                        .help(label)
                        .on_press(move |app| save_tanda(app, first))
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
                        .disabled(playing.is_some() || (branched && locked && active))
                        .on_press(move |app: &mut App| {
                            app.audio.broadcast.pending_removal = Some(removal);
                        })
                        .build(kit)
                        .key(key)
                })
                .children(tanda.then(|| {
                    let heads: Vec<_> = slot.iter().map(|group| group[0].id).collect();
                    let label = match (branched, collapsed) {
                        (true, true) => lang.tr(
                            "Expand all tandas in this row",
                            "Déplier toutes les tandas de la ligne",
                            "Expandir todas las tandas de la fila",
                        ),
                        (true, false) => lang.tr(
                            "Collapse all tandas in this row",
                            "Replier toutes les tandas de la ligne",
                            "Plegar todas las tandas de la fila",
                        ),
                        (false, true) => {
                            lang.tr("Expand tanda", "Déplier la tanda", "Expandir la tanda")
                        }
                        (false, false) => {
                            lang.tr("Collapse tanda", "Replier la tanda", "Plegar la tanda")
                        }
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
                        let folded = &mut app.audio.broadcast.collapsed_tandas;
                        if collapsed {
                            for head in &heads {
                                folded.remove(head);
                            }
                        } else {
                            folded.extend(heads.iter().copied());
                        }
                    })
                    .build(kit)
                    .expanded(!collapsed)
                    .key("broadcast-collapse-tanda")
                })),
        );
    let path = app.kit.c.text_base;
    let choice = branched.then(|| {
        if active || locked {
            let label = match (active, locked) {
                (false, _) => lang.tr("Not played", "Non jouée", "No reproducida"),
                (true, true) if playing.is_none() && entries.iter().all(|e| e.played) => {
                    lang.tr("Played", "Jouée", "Reproducida")
                }
                (true, true) if playing.is_some() => {
                    lang.tr("On air", "En diffusion", "En reproducción")
                }
                (true, true) => lang.tr("Selected", "Retenue", "Elegida"),
                _ => lang.tr("Will play", "Sera diffusée", "Se reproducirá"),
            };
            let ink = if active {
                readable_ink(Color::WHITE, path)
            } else {
                kit.c.text_base
            };
            row()
                .key(if active {
                    "broadcast-scheduled"
                } else {
                    "broadcast-skipped"
                })
                .w_full()
                .min_h(34.0)
                .center_y()
                .justify_center()
                .gap(7.0)
                .radius(5.0)
                .fill(if active { path } else { ink.alpha(0.08) })
                .children(active.then(|| icon(&SCHEDULED, 20.0).color(ink).a11y_hidden()))
                .child(
                    text(label)
                        .font(TextStyle::new(15.0, 720.0))
                        .color(ink)
                        .wrap(),
                )
        } else {
            ui::action(if cortina {
                lang.tr(
                    "Choose this cortina",
                    "Choisir cette cortina",
                    "Elegir esta cortina",
                )
            } else {
                lang.tr(
                    "Choose this tanda",
                    "Choisir cette tanda",
                    "Elegir esta tanda",
                )
            })
            .variant(ButtonVariant::Outline)
            .on_press(move |app: &mut App| edit_queue(app, Edit::Choose(first)))
            .build(kit)
            .min_h(34.0)
            .key("broadcast-choose")
        }
    });
    let accepts_alternative = !locked && count < 3 && active;
    let mut add = accepts_alternative.then(|| {
        let hovered = queue.drag.as_ref().and_then(|d| d.alternative) == Some(first);
        ui::action(&format!("+ {}", add_label(lang, cortina)))
            .variant(if hovered {
                ButtonVariant::Submit
            } else {
                ButtonVariant::Ghost
            })
            .on_press_tx(move |app: &mut App, tx| {
                if tanda {
                    tandas::pick_for_broadcast(app, QueueTarget::Parallel(first), add_label(lang, false), tx);
                } else {
                    app.audio.broadcast.cortina_picker = Some(QueueTarget::Parallel(first));
                }
            })
            .build(kit)
            .key("broadcast-add-alternative")
            .data(AlternativeDrop(first))
    });
    let header = if cortina && !branched && !compact {
        header.children(add.take())
    } else {
        header
    };
    let moving = queue.drag.as_ref().is_some_and(|drag| {
        drag.whole_tanda && drag.preview_at.is_some() && drag.ids.contains(&first)
    });
    let selected = app.commands.queue_card == Some(first) && app.commands.queue_track.is_none();
    let card = crate::motion::lift(col(), moving)
        .key(if tanda {
            format!("broadcast-tanda-{first}")
        } else {
            format!("broadcast-card-{first}")
        })
        .hit()
        .drawn_rect_into(&rect)
        .data(CardDrop { first, last, rect })
        .w_frac(if branched {
            1.0 / count as f32
        } else if !compact {
            0.8
        } else {
            1.0
        })
        .min_w(0.0)
        .px(if branched { 3.0 } else { 0.0 })
        .opacity(if locked && !active { 0.68 } else { 1.0 })
        .child(line(first, false))
        .child(
            col()
                .w_full()
                .grow(1.0)
                .padding(6.0)
                .gap(4.0)
                .radius(8.0)
                .border(
                    if selected { 3.0 } else if branched && active { 4.0 } else { 1.0 },
                    if selected {
                        kit.c.border_focus
                    } else if branched && active {
                        path
                    } else if active {
                        border
                    } else {
                        kit.c.text_muted
                    },
                )
                .fill(background)
                .children(choice)
                .child(header)
                .children((!collapsed).then(|| col().w_full().gap(4.)
                    .growth(crate::motion::growth()).children(
                    entries
                        .iter()
                        .zip(keys)
                        .map(|(entry, key)| render_track(entry, key)),
                )))
                .children(add),
        )
        .child(line(last, true));
    if cortina {
        draggable(card)
    } else {
        card
    }
}

pub(crate) fn save_tanda(app: &mut App, first: i64) {
    let lang = app.language();
    let draft = graph_tandas(&app.audio.broadcast.entries)
        .find(|group| group[0].id == first)
        .map(|group| draft(group, lang));
    if let Some(draft) = draft {
        tandas::open_broadcast(app, draft);
    }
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
