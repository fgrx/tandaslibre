use super::*;
use crate::audio_ui::duration_label;

const CLOCK: Icon = Icon::svg(
    "command-clock",
    r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8"><circle cx="12" cy="12" r="9"/><path d="M12 6v6l4 2"/></svg>"#,
);
const STAR: Icon = Icon::svg(
    "command-star",
    r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linejoin="round"><path d="m12 2 3 6 7 1-5 5 1 7-6-3-6 3 1-7-5-5 7-1z"/></svg>"#,
);
const CUT: Icon = Icon::svg(
    "command-cut",
    r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8"><circle cx="6" cy="6" r="3"/><circle cx="6" cy="18" r="3"/><path d="m8 8 13 12M8 16 21 4"/></svg>"#,
);

fn small(label: impl Into<String>) -> Button {
    Button::new(label)
        .variant(ButtonVariant::Ghost)
        .control_size(ControlSize::Small)
}
fn caption(label: impl Into<String>, k: &Kit) -> El {
    text(label.into()).font(k.ty.ui).color(k.c.text_muted)
}

fn keycap(label: &str, k: &Kit) -> El {
    row()
        .px(5.)
        .py(2.)
        .radius(4.)
        .border(1., k.c.border_hover)
        .child(text(label).font(k.ty.ui).color(k.c.text_base))
}

fn heading(choice: Choice, l: Language, empty: bool) -> &'static str {
    match choice {
        Choice::Recall(_) => l.tr(
            "Recent searches",
            "Recherches récentes",
            "Búsquedas recientes",
        ),
        Choice::Complete(_) => l.tr("Filters", "Filtres", "Filtros"),
        Choice::Result(_) if empty => l.tr("Pinned", "Épinglés", "Fijados"),
        Choice::Result(Item::Track(_, tab)) | Choice::More(tab) => tab_label(tab, l),
        Choice::Result(Item::Tanda(_)) => tab_label(Tab::Tandas, l),
        Choice::AddFrom(_) => l.tr("Broadcast", "Diffusion", "Difusión"),
        _ => l.tr("Commands", "Commandes", "Comandos"),
    }
}

fn name(p: &Popup, app: &App, item: Item) -> String {
    match item {
        Item::Track(id, tab) => app
            .catalog
            .as_ref()
            .ok()
            .and_then(|(db, _)| p.track(db, id, tab))
            .map(|t| t.title.clone()),
        Item::Tanda(id) => p.tandas.iter().find(|t| t.0 == id).map(|t| t.1.clone()),
    }
    .unwrap_or_default()
}

fn header(app: &App, p: &Popup, k: &Kit, compact: bool) -> El {
    let l = app.language();
    let mut bar = row().center_y().gap(6.).w_full().key("command-header");
    if let Some(item) = p.item {
        bar = bar
            .child(
                small("←")
                    .help(l.tr("Back", "Retour", "Volver"))
                    .on_press_tx(|app: &mut App, tx| {
                        popup_key(
                            app,
                            &KeyEvent {
                                key: Key::Escape,
                                mods: Mods::default(),
                            },
                            tx,
                        );
                    })
                    .build(k)
                    .key("command-back"),
            )
            .child(
                text(name(p, app, item))
                    .font(TextStyle::new(17., 620.))
                    .color(k.c.text_base)
                    .grow(1.)
                    .min_w(0.)
                    .shrink()
                    .truncate_fade(),
            );
    } else {
        bar = bar.child(
            search_bar(
                app,
                "command-search",
                &p.query,
                Palette.name(l),
                l.tr(
                    "Track, orchestra, tanda or command",
                    "Morceau, orchestre, tanda ou commande",
                    "Tema, orquesta, tanda o comando",
                ),
                |app| &mut app.commands.popup.as_mut().unwrap().query,
            )
            .grow(1.)
            .min_w(0.)
            .shrink(),
        );
    }
    bar = bar.child(
        IconButton::new(k.glyph.close)
            .label(l.close())
            .help(l.close())
            .variant(IconButtonVariant::Ghost)
            .on_press(|app: &mut App| app.commands.popup = None)
            .build(k)
            .key("command-close"),
    );
    let mut head = col().gap(6.).child(bar);
    if p.append.is_some() {
        head = head.child(search_bar(
            app,
            "command-search",
            &p.query,
            Append.name(l),
            l.tr("Search for a tanda", "Rechercher une tanda", "Buscar una tanda"),
            |app| &mut app.commands.popup.as_mut().unwrap().query,
        ));
    }
    if p.item.is_none() {
        let current = split(&p.query.text).0;
        let mut tabs = row().gap(3.).center_y().flex_wrap().key("command-categories");
        for tab in CATEGORIES {
            let label = match tab {
                None => l.tr("All", "Tous", "Todos"),
                Some(Tab::Broadcast) => l.tr("Commands", "Commandes", "Comandos"),
                Some(t) => tab_label(t, l),
            };
            let code = tab.map(prefix).unwrap_or("");
            tabs = tabs.child(
                small(if compact && tab.is_some() {
                    code
                } else {
                    label
                })
                .help(format!("{label} {code}"))
                .variant(if current == tab {
                    ButtonVariant::Neutral
                } else {
                    ButtonVariant::Ghost
                })
                .on_press_tx(move |app, tx| select_category(app, tab, tx))
                .build(k)
                .key(format!("command-filter-{code}")),
            );
        }
        head = head.child(tabs);
    }
    head
}

fn metadata(t: &Track, l: Language) -> String {
    let singer = t.singer_credit(l);
    [
        t.artist
            .as_deref()
            .filter(|v| !v.is_empty())
            .unwrap_or(&t.primary),
        &singer,
        &t.date,
        &t.track_type,
    ]
    .into_iter()
    .filter(|s| !s.is_empty())
    .collect::<Vec<_>>()
    .join(" · ")
}

// Estimate the start of an active entry only while the queue is advancing.
// A programmed pause or an unknown duration invalidates all later estimates.
fn scheduled_time(app: &App, p: &Popup, target: i64) -> Option<String> {
    let q = &app.audio.broadcast;
    let (at, clock) = p.clock?;
    let Transport::Playing {
        id,
        paused_at: None,
        ..
    } = q.transport
    else {
        return None;
    };
    let current = q.entries.iter().find(|e| e.id == id)?;
    let mut remaining = q.current_remaining(
        current,
        app.audio.broadcast_duration(current),
        Instant::now(),
    )?;
    let mut previous = current;
    for entry in q
        .entries
        .iter()
        .filter(|e| e.active && !e.played && e.id != id)
    {
        if q.pause_after == Some(previous.id) {
            return None;
        }
        if !previous.cortina && !entry.cortina {
            remaining += Duration::from_secs(u64::from(q.seconds[1]));
        }
        if entry.id == target {
            let seconds = clock + at.elapsed().as_secs() + remaining.as_secs();
            return Some(format!(
                "≈{:02}:{:02}",
                seconds / 3600 % 24,
                seconds / 60 % 60
            ));
        }
        remaining += app.audio.broadcast_duration(entry)?;
        previous = entry;
    }
    None
}

fn status(app: &App, p: &Popup, t: &Track, tab: Tab) -> String {
    let q = &app.audio.broadcast;
    let l = app.language();
    let mut notes = Vec::new();
    if app
        .audio
        .active_preview()
        .is_some_and(|(v, _)| v.id == t.id)
    {
        notes.push(l.tr("Preview", "Préécoute", "Preescucha"));
    }
    let mut played = None;
    let mut next = None;
    let mut count = 0;
    let mut scheduled = 0;
    let mut current = false;
    for e in q.entries.iter().filter(|e| {
        e.active
            && (e.track == t.id
                || e.path
                    .as_deref()
                    .is_some_and(|path| Some(path) == t.playback_path())
                || app
                    .discovery_files
                    .as_ref()
                    .and_then(|f| f.get(&t.id))
                    .is_some_and(|f| f.tracks.contains(&e.track)))
    }) {
        count += 1;
        if q.current() == Some(e.id) {
            current = true
        } else if e.played {
            played = Some(e.track)
        } else {
            scheduled += 1;
            next.get_or_insert(e.id);
        }
    }
    if current {
        notes.push(l.tr("On air", "En diffusion", "En emisión"));
    }
    let played_at = played
        .and_then(|id| p.played.get(&id))
        .and_then(|(_, date)| date.get(11..16));
    if played.is_some() {
        notes.push(l.tr("Played", "Déjà joué", "Ya sonó"));
        if !current {
            notes.extend(played_at);
        }
    }
    let time = next.and_then(|id| scheduled_time(app, p, id));
    if scheduled > 0 {
        notes.push(l.tr("Scheduled", "Programmé", "Programado"));
    }
    notes.extend(time.as_deref());
    if count > 1 {
        notes.push(l.tr("Repeated", "Doublon", "Repetido"));
    }
    if !p.past_titles.is_empty() && p.past_titles.contains(&catalog::key(&t.title)) {
        notes.push(l.tr(
            "Title in past set",
            "Titre en soirée passée",
            "Título en sesión anterior",
        ));
    }
    if tab == Tab::Database {
        notes.push(availability(app, t.id));
    } else if p.unavailable.contains(&t.id) {
        notes.push(l.tr("Unavailable", "Indisponible", "No disponible"));
    }
    notes.join(" · ")
}

fn emphasized(label: &str, words: &[String]) -> Vec<Span> {
    if words.is_empty() {
        return vec![];
    }
    let mut spans = Vec::new();
    let mut start = None;
    for (i, c) in label.char_indices().chain([(label.len(), ' ')]) {
        if c.is_alphanumeric() || matches!(c, '\'' | '’') {
            start.get_or_insert(i);
        } else if let Some(a) = start.take() {
            let token = catalog::key(&label[a..i]);
            if words.iter().any(|w| token.contains(w)) {
                spans.push(Span::new(a, i).bold());
            }
        }
    }
    spans
}

fn command_icon(action: Action, k: &Kit) -> &'static Icon {
    use crate::{audio_ui, broadcast_ui};
    const TABS: Icon = Icon::svg(
        "command-tabs",
        r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linejoin="round"><rect x="2" y="4" width="20" height="16" rx="2"/><path d="M2 10h20M10 4v6"/></svg>"#,
    );
    match action {
        Add | Append | Insert | Playlist | SelectionPlaylist | Create | NewTangoPlaylist
        | NewCortinaPlaylist | AutoTanda | AutoCortina => &music_ui::ADD_ICON,
        GenerateTanda | GenerateFromTrack | GenerateAtEnd => &TANDAS_TAB_ICON,
        DeleteTrack | DeleteSelection => &WARNING_ICON,
        DeleteTanda => &music_ui::TRASH_ICON,
        RemoveTanda | RemoveTrack => &music_ui::REMOVE_FROM_LIST_ICON,
        BroadcastStart | Resume | Current => &BROADCAST_TAB_ICON,
        BroadcastStop => &broadcast_ui::STOP_ICON,
        BroadcastFade => &broadcast_ui::FADE_ICON,
        Previous | BroadcastPrevious | Back | Start => &audio_ui::PREVIOUS_ICON,
        Next | BroadcastNext | Forward | Ending => &audio_ui::NEXT_ICON,
        Pause => &audio_ui::PAUSE_ICON,
        After | TandaEnd => &CLOCK,
        Cancel | Clear => k.glyph.close,
        Preview | Listen => &HEADPHONES_ICON,
        Louder | Quieter => &audio_ui::VOLUME_ICON,
        Settings => &SETTINGS_ICON,
        Find => k.glyph.search,
        Info => &music_ui::INFO_ICON,
        Edit => &music_ui::EDIT_ICON,
        Duplicate => &music_ui::DUPLICATE_ICON,
        Reveal | MoveTanda | ManageFolders => &audio_ui::FOLDER_ICON,
        RateTanda => &STAR,
        TandaDetails => k.glyph.eye,
        SaveTanda => &broadcast_ui::graph::SAVE_TANDA,
        Screen => &crate::secondary_display::ICON,
        Karaoke => &music_ui::MICROPHONE_ICON,
        Mark | SelectAll => k.glyph.check,
        Open | Tab1 | Tab2 | Tab3 | Tab4 | Tab5 | NextTab | PrevTab | Sidebar => &TABS,
        Palette => &ICON,
    }
}

fn line(app: &App, p: &Popup, k: &Kit, i: usize, r: &Row, words: &[String], compact: bool) -> El {
    let l = app.language();
    let choice = r.choice;
    let active = p.index == Some(i);
    let pinned = app.commands.prefs.pinned(choice);
    let mut symbol = match choice {
        Choice::Result(Item::Track(_, Tab::Cortinas)) => &CUT,
        Choice::Result(Item::Track(_, tab)) => tab_icon(tab),
        Choice::AddFrom(_) => &music_ui::ADD_ICON,
        Choice::Result(Item::Tanda(_)) => &TANDAS_TAB_ICON,
        Choice::Recall(_) => &CLOCK,
        Choice::Complete(_) | Choice::More(_) => k.glyph.search,
        Choice::Command(action) => command_icon(action, k),
    };
    let mut title = r.label.clone();
    let mut sub = String::new();
    let mut right = r.detail.clone();
    let mut note = String::new();
    let mut tint = None;
    let selected = local_id(app, choice).and_then(|id| p.basket.iter().position(|v| *v == id));
    if let Ok((db, _)) = &app.catalog {
        match choice {
            Choice::Result(Item::Track(id, tab)) => {
                if let Some(t) = p.track(db, id, tab) {
                    sub = metadata(t, l);
                    note = status(app, p, t, tab);
                    right = app
                        .audio
                        .track_duration(t)
                        .map_or_else(String::new, |d| duration_label(Some(d)));
                    tint = app.track_color(t.color, &t.track_type, t.is_cortina);
                    if app.audio.active_preview().is_some_and(|(v, _)| v.id == id) {
                        symbol = &HEADPHONES_ICON;
                    }
                }
            }
            Choice::Result(Item::Tanda(id)) => {
                if let Some(tracks) = tandas::track_order(app, Some(id)) {
                    let (label, meta) = r.label.split_once(" · ").unwrap_or((&r.label, ""));
                    title = label.into();
                    sub = format!(
                        "{} · {} {}",
                        meta,
                        tracks.len(),
                        l.tr("tracks", "morceaux", "temas")
                    );
                    right = duration_label(
                        app.audio
                            .tanda_duration(tracks.iter().map(|&id| p.track(db, id, Tab::Music))),
                    );
                }
            }
            _ => {}
        }
    }
    let deletes_files = matches!(choice, Choice::Command(DeleteTrack | DeleteSelection));
    let color = if choice.needs_confirmation() || deletes_files {
        k.c.danger.fg
    } else {
        k.c.text_base
    };
    let secondary = if active {
        k.c.text_base
    } else {
        k.c.text_muted
    };
    let mut line = row()
        .key(format!("command-{i}"))
        .role("button")
        .label(format!("{title} {sub} {note} {right}"))
        .h(if sub.is_empty() { 36. } else { 54. })
        .center_y()
        .gap(9.)
        .px(8.)
        .radius(7.)
        .cursor(Cursor::Pointer);
    if let Some(tint) = tint {
        line = line.child(el().size(4., 30.).radius(2.).fill(tint));
    }
    if let Some(n) = selected {
        line = line.child(keycap(&(n + 1).to_string(), k));
    } else {
        let icon_color = if deletes_files { color } else { k.c.text_muted };
        line = line.child(icon(symbol, 17.).color(icon_color).a11y_hidden());
    }
    let mut labels = col().gap(2.).grow(1.).min_w(0.).shrink().child(
        text(&title)
            .font(k.ty.body_medium)
            .spans(emphasized(&title, words))
            .color(color)
            .truncate_fade(),
    );
    if !sub.is_empty() {
        if compact && !note.is_empty() {
            sub = format!("{note} · {sub}");
            note.clear();
        }
        labels = labels.child(
            text(&sub)
                .font(k.ty.ui)
                .color(secondary)
                .spans(emphasized(&sub, words))
                .truncate_fade(),
        );
    }
    line = line.child(labels);
    if matches!(choice, Choice::Command(_)) && !right.is_empty() {
        line = line.child(keycap(&right, k));
    } else {
        let mut end = col()
            .gap(2.)
            .items_end()
            .max_w(if compact { 90. } else { 174. });
        if !right.is_empty() {
            end = end.child(
                text(right)
                    .font(k.ty.ui_medium)
                    .color(k.c.text_base)
                    .truncate(),
            );
        }
        if !note.is_empty() {
            end = end.child(
                text(&note)
                    .font(k.ty.ui)
                    .color(secondary)
                    .truncate_fade()
                    .help(note),
            );
        }
        line = line.child(end);
    }
    line = line
        .on_hover_change(move |app: &mut App, over, _| {
            if let Some(p) = &mut app.commands.popup {
                if over {
                    p.hover = Some(i)
                } else if p.hover == Some(i) {
                    p.hover = None;
                }
            }
        })
        .on_press(move |app: &mut App, tx: &mut Tx| {
            let mods = tx.mods();
            if (mods.cmd || mods.ctrl || mods.shift) && local_id(app, choice).is_some() {
                select_track(app, i, mods.shift, tx);
                return;
            }
            if let Some(p) = &mut app.commands.popup {
                p.index = Some(i);
            }
            if !choice.needs_confirmation() {
                activate(app, choice, tx);
            }
        });
    if active {
        line = line
            .fill(k.c.layer_01.mix(k.c.border_focus, 0.12))
            .border(1., k.c.border_focus);
    } else if selected.is_some() || p.hover == Some(i) {
        line = line.fill(k.c.layer_01.mix(k.c.border_focus, 0.065));
    }
    let mut outer = row()
        .center_y()
        .w_full()
        .child(line.grow(1.).shrink().min_w(0.));
    if let Choice::Result(Item::Track(id, Tab::Database)) = choice {
        if let Ok((db, _)) = &app.catalog {
            outer = outer.child(likes::toggle(app, k, id, db.liked_tracks.contains(&id)));
        }
    }
    if p.item.is_none()
        && matches!(choice, Choice::Command(_))
        && !choice.needs_confirmation()
    {
        let help = if pinned {
            l.tr("Unpin", "Désépingler", "Desfijar")
        } else {
            l.tr("Pin", "Épingler", "Fijar")
        };
        outer = outer.child(
            IconButton::new(&STAR)
                .label(help)
                .help(help)
                .control_size(ControlSize::Small)
                .variant(if pinned {
                    IconButtonVariant::Neutral
                } else {
                    IconButtonVariant::Ghost
                })
                .on_press_tx(move |app: &mut App, tx| {
                    pin(app, choice);
                    tx.focus("command-search", true);
                })
                .build(k)
                .key(format!("command-pin-{i}")),
        );
    }
    outer
}

fn details(app: &App, p: &Popup, k: &Kit, item: Item, width: f32) -> El {
    let l = app.language();
    let mut panel = col()
        .w(width)
        .padding(12.)
        .gap(8.)
        .key("command-inspector")
        .scroll(ScrollSpec::default());
    let Ok((db, settings)) = &app.catalog else {
        return panel;
    };
    if let Item::Track(id, tab) = item {
        if let Some(t) = p.track(db, id, tab).filter(|t| !t.is_cortina) {
            panel = panel.children(
                app.player_artwork(t.primary_orchestra_id, false)
                    .map(|el| el.size(90., 90.).radius(8.)),
            );
        }
    }
    let allowed = actions(app, Some(item));
    match item {
        Item::Track(id, tab) => {
            panel = panel.child(
                text(name(p, app, item))
                    .font(TextStyle::new(17., 620.))
                    .color(k.c.text_base)
                    .wrap(),
            );
            if p.append.is_none() && (allowed.contains(&Append) || tab.is_music_library()) {
                let mut buttons = row().gap(6.).flex_wrap();
                if allowed.contains(&Append) {
                    buttons = buttons.child(
                        small(Append.name(l))
                            .on_press_tx(|app, tx| activate(app, Choice::Command(Append), tx))
                            .build(k)
                            .key("command-append"),
                    );
                }
                if tab.is_music_library() {
                    let available = allowed.contains(&DeleteTrack);
                    buttons = buttons.child(
                        small(l.tr("Delete", "Supprimer", "Eliminar"))
                            .variant(ButtonVariant::Danger)
                            .help(if available {
                                DeleteTrack.name(l)
                            } else {
                                l.tr("File path unknown", "Chemin du fichier inconnu", "Ruta del archivo desconocida")
                            })
                            .disabled(!available)
                            .on_press_tx(|app, tx| activate(app, Choice::Command(DeleteTrack), tx))
                            .build(k)
                            .key("command-delete-track"),
                    );
                }
                panel = panel.child(buttons);
            }
            if let Some(t) = p.track(db, id, tab) {
                let duration = app
                    .audio
                    .track_duration(t)
                    .map_or_else(String::new, |d| duration_label(Some(d)));
                for value in [
                    t.artist
                        .clone()
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| t.primary.clone()),
                    t.singer_credit(l),
                    [&t.track_type, &t.date, &duration]
                        .into_iter()
                        .filter(|s| !s.is_empty())
                        .map(String::as_str)
                        .collect::<Vec<_>>()
                        .join(" · "),
                    t.bpm.map(|v| format!("{v:.1} BPM")).unwrap_or_default(),
                    t.tags.join(" · "),
                    status(app, p, t, tab),
                ] {
                    if !value.is_empty() {
                        panel = panel.child(copy(value, k).wrap());
                    }
                }
                let local = if tab == Tab::Database {
                    app.discovery_has_file(id)
                } else {
                    t.is_local
                };
                if local {
                    panel = panel.child(music_ui::rating_stars(
                        app,
                        k,
                        t.rating,
                        move |app, rating| music_ui::rate_track(app, id, rating),
                    ));
                }
                if tab == Tab::Database {
                    let mut links = (!local)
                        .then(|| settings.listening_links(t))
                        .into_iter()
                        .flatten()
                        .peekable();
                    if p.item.is_some() || links.peek().is_some() {
                        let mut controls = row().w_full().center_y().gap(4.).flex_wrap();
                        if p.item.is_some() {
                            controls = controls.child(likes::toggle(
                                app,
                                k,
                                id,
                                db.liked_tracks.contains(&id),
                            ));
                        }
                        panel =
                            panel.child(controls.children(links.map(|(service, url)| {
                                music_ui::listening_button(k, l, service, url)
                            })));
                    }
                }
                if let Some((_, date)) = p.played.get(&id) {
                    panel = panel
                        .child(copy(
                            l.tr("Last played", "Dernière diffusion", "Última reproducción"),
                            k,
                        ))
                        .child(copy(date, k));
                }
            }
        }
        Item::Tanda(tanda) => {
            if let Some(entry) = app.music.tandas.iter().find(|t| t.id() == tanda) {
                panel = entry.palette_details(app, db, k, panel);
                for (i, &id) in entry.tracks().iter().enumerate() {
                    let track = p
                        .track(db, id, Tab::Music)
                        .or_else(|| p.track(db, id, Tab::Database));
                    let title = track.map(|t| t.title.as_str()).unwrap_or_else(|| {
                        l.tr(
                            "Unavailable track",
                            "Morceau indisponible",
                            "Tema no disponible",
                        )
                    });
                    panel = panel.child(
                        row()
                            .w_full()
                            .center_y()
                            .gap(6.)
                            .key(format!("command-tanda-{tanda}-track-{i}"))
                            .child(
                                text(format!("{}. {title}", i + 1))
                                    .font(k.ty.body.lh(20.))
                                    .color(k.c.text_muted)
                                    .grow(1.)
                                    .min_w(0.)
                                    .shrink()
                                    .wrap(),
                            )
                            .child(tandas::palette_track_preview(app, k, tanda, id, track)),
                    );
                }
            }
        }
    }
    if allowed.contains(&Listen) {
        panel = panel.child(
            small(if matches!(item, Item::Tanda(_)) {
                l.tr(
                    "Preview tanda",
                    "Préécouter la tanda",
                    "Preescuchar la tanda",
                )
            } else {
                Listen.name(l)
            })
            .icon(&HEADPHONES_ICON)
            .on_press_tx(|app, tx| activate(app, Choice::Command(Listen), tx))
            .build(k)
            .key("command-listen"),
        );
    }
    panel
}

fn player(app: &App, p: &Popup, k: &Kit, compact: bool) -> Option<El> {
    let (db, s) = app.catalog.as_ref().ok()?;
    let l = app.language();
    let (track, _) = app.audio.preview_track()?;
    let crate::audio_ui::PalettePreview {
        waveform,
        time,
        paused,
        fallback,
    } = app.audio.palette_preview(k, l)?;
    let title = p
        .track(db, track.id, Tab::Music)
        .or_else(|| p.track(db, track.id, Tab::Database))
        .map(|t| t.title.as_str())
        .unwrap_or("");
    let output = if fallback {
        l.tr(
            "Disconnected · system output",
            "Déconnectée · sortie système",
            "Desconectada · salida del sistema",
        )
    } else {
        s.audio_output(PlaybackMode::Preview).unwrap_or(l.tr(
            "System output",
            "Sortie système",
            "Salida del sistema",
        ))
    };
    let mut controls = row().center_y().gap(3.);
    if p.item.is_none() && p.rows.iter().any(|r| matches!(r.choice, Choice::Result(_))) {
        for (next, label) in [(false, "↑"), (true, "↓")] {
            controls = controls.child(
                small(label)
                    .help(if next { Next } else { Previous }.name(l))
                    .on_press_tx(move |app, tx| preview_step(app, next, tx))
                    .build(k)
                    .key(format!("command-step-{next}")),
            );
        }
    }
    controls = controls.child(
        small(if paused { "▶" } else { "Ⅱ" })
            .help(Preview.name(l))
            .on_press(|app: &mut App| {
                if let Ok((_, s)) = &app.catalog {
                    app.audio.toggle_preview(s);
                }
            })
            .build(k)
            .key("command-transport"),
    );
    for (a, label) in [
        (Start, "|←"),
        (Back, "−10 s"),
        (Forward, "+10 s"),
        (Ending, "−30 s |"),
        (Quieter, "−"),
        (Louder, "+"),
    ] {
        if a == Louder {
            controls = controls.child(caption(
                format!("{}%", s.audio_volume(PlaybackMode::Preview)),
                k,
            ));
        }
        controls = controls.child(
            small(label)
                .help(a.name(l))
                .on_press(move |app| AudioUi::command(app, a))
                .build(k)
                .key(format!("command-audio-{a:?}")),
        );
    }
    let mut top = row()
        .center_y()
        .gap(8.)
        .child(icon(&HEADPHONES_ICON, 16.).color(k.c.text_base))
        .child(
            text(format!("{output} · {title}"))
                .font(k.ty.ui_medium)
                .color(if fallback {
                    k.c.danger.fg
                } else {
                    k.c.text_base
                })
                .grow(1.)
                .shrink()
                .min_w(0.)
                .truncate_fade()
                .help(output),
        )
        .child(caption(time, k));
    if compact {
        Some(
            col()
                .gap(3.)
                .child(top)
                .children(waveform)
                .child(controls.flex_wrap()),
        )
    } else {
        top = top.child(controls);
        Some(col().gap(3.).child(top).children(waveform))
    }
}

fn basket(app: &App, p: &Popup, k: &Kit) -> El {
    let l = app.language();
    let time = app.catalog.as_ref().ok().and_then(|(db, _)| {
        app.audio
            .tanda_duration(p.basket.iter().map(|&id| p.track(db, id, Tab::Music)))
    });
    let mut bar = row().center_y().gap(4.).flex_wrap().child(caption(
        format!(
            "{} {} · {}",
            p.basket.len(),
            l.tr("selected", "sélectionnés", "seleccionados"),
            duration_label(time)
        ),
        k,
    ));
    for (a, label) in [
        (
            Create,
            l.tr("Create tanda", "Créer une tanda", "Crear tanda"),
        ),
        (Add, tab_label(Tab::Broadcast, l)),
        (
            Playlist,
            l.tr(
                "Add to playlist",
                "Ajouter à une playlist",
                "Añadir a una lista",
            ),
        ),
        (
            SelectionPlaylist,
            l.tr("New playlist", "Nouvelle playlist", "Nueva lista"),
        ),
        (DeleteSelection, l.tr("Delete files", "Supprimer les fichiers", "Eliminar archivos")),
        (Clear, l.tr("Clear", "Vider", "Vaciar")),
    ] {
        bar = bar.child(
            small(label)
                .variant(if a == DeleteSelection { ButtonVariant::Danger } else { ButtonVariant::Ghost })
                .help(a.name(l))
                .disabled(a != Clear && !batch_allowed(app, p, a))
                .on_press_tx(move |app, tx| batch(app, a, tx))
                .build(k)
                .key(format!("command-batch-{a:?}")),
        );
    }
    bar
}

pub(super) fn render(
    app: &App,
    p: &Popup,
    size: Option<[f32; 2]>,
    layers: &mut Vec<El>,
    l: Language,
) {
    let [width, height] = size.unwrap_or([640., 480.]);
    let inspected = p.item.or_else(|| match p.selected() {
        Some(Choice::Result(item)) => Some(item),
        _ => None,
    });
    let compact = width < 690.;
    let k = &app.dialog_kit();
    let audio = player(app, p, k, compact);
    let bulk = !p.basket.is_empty() && p.item.is_none();
    let reserve =
        195. + if audio.is_some() {
            if compact {
                115.
            } else {
                79.
            }
        } else {
            0.
        } + if bulk {
            if compact {
                68.
            } else {
                38.
            }
        } else {
            0.
        };
    let natural = if inspected.is_some() {
        465.
    } else if p.rows.is_empty() {
        80.
    } else {
        let mut last = "";
        p.rows
            .iter()
            .map(|r| {
                let group = heading(r.choice, l, p.query.text.trim().is_empty());
                let extra = if p.item.is_none() && last != group {
                    32.
                } else {
                    0.
                };
                last = group;
                extra
                    + if matches!(r.choice, Choice::Result(_)) {
                        56.
                    } else {
                        38.
                    }
            })
            .sum::<f32>()
            + 4.
    };
    let list_height = (height - reserve).min(natural).clamp(72., 465.);
    let mut body = col()
        .padding(14.)
        .gap(7.)
        .child(header(app, p, k, compact))
        .child(app.divider(k, Divider::horizontal()));
    let mut list = col()
        .gap(2.)
        .pr(5.)
        .grow(1.)
        .shrink()
        .min_w(0.)
        .key(format!("command-results-{}", p.scroll_id))
        .scroll(ScrollSpec::default());
    if p.rows.is_empty() {
        list = list.child(
            copy(
                if p.append.is_some() && p.query.text.trim().is_empty() {
                    l.tr(
                        "No tandas available. Tandas already containing this track are hidden.",
                        "Aucune tanda disponible. Les tandas contenant déjà ce morceau sont masquées.",
                        "No hay tandas disponibles. Se ocultan las que ya contienen este tema.",
                    )
                } else { l.tr(
                    "No results. Try fewer filters.",
                    "Aucun résultat. Essaie avec moins de filtres.",
                    "Sin resultados. Prueba con menos filtros.",
                ) },
                k,
            )
            .padding(10.),
        );
    }
    let mut last = "";
    let words = Query::parse(split(&p.query.text).1).words;
    for (i, r) in p.rows.iter().enumerate() {
        let group = heading(r.choice, l, p.query.text.trim().is_empty());
        if group != last && p.item.is_none() {
            let mut section = row().center_y().px(8.).pt(6.).child(
                text(group)
                    .font(k.ty.ui_medium)
                    .color(k.c.text_muted)
                    .grow(1.),
            );
            if matches!(r.choice, Choice::Recall(_)) {
                section = section.child(
                    small(l.tr("Clear history", "Effacer l’historique", "Borrar historial"))
                        .on_press(|app: &mut App| {
                            app.commands.prefs.recent.clear();
                            save(app);
                            if let Some(p) = &mut app.commands.popup {
                                p.last = None;
                            }
                            refresh(app);
                        })
                        .build(k)
                        .key("command-forget"),
                );
            }
            list = list.child(section);
            last = group;
        }
        list = list.child(line(
            app,
            p,
            k,
            i,
            r,
            &words,
            compact || (inspected.is_some() && width < 870.),
        ));
    }
    let mut content = row()
        .w_full()
        .h(list_height)
        .child(k.scroll_bar(list).grow(1.).shrink().min_w(0.));
    if let Some(item) = inspected {
        content = content
            .child(app.divider(k, Divider::vertical()))
            .child(details(app, p, k, item, (width * 0.30).clamp(145., 225.)));
    }
    body = body.child(content);
    if bulk {
        body = body.child(basket(app, p, k));
    }
    if let Some(player) = audio {
        body = body
            .child(app.divider(k, Divider::horizontal()))
            .child(player);
    }
    let mut footer = row().gap(6.).center_y().w_full().flex_wrap();
    if p.selected().is_some_and(Choice::needs_confirmation) {
        footer = footer.child(
            text(if p.selected() == Some(Choice::Command(Pause)) {
                l.tr(
                    "Enter to pause Broadcast now",
                    "Entrée pour mettre la diffusion en pause maintenant",
                    "Intro para pausar la difusión ahora",
                )
            } else {
                l.tr("Enter to confirm", "Entrée pour confirmer", "Intro para confirmar")
            })
            .font(k.ty.ui_medium)
            .color(k.c.danger.fg)
            .wrap(),
        );
    } else {
        if p.index.is_some() {
            footer = footer.child(keycap("↵", k)).child(caption(
                if p.append.is_some() && matches!(p.selected(), Some(Choice::Result(_))) {
                    Append.name(l)
                } else if matches!(p.selected(), Some(Choice::Result(_))) {
                    l.tr("Actions", "Actions", "Acciones")
                } else {
                    l.tr("Select", "Valider", "Elegir")
                },
                k,
            ));
        }
        if p.append.is_some() {
            footer = footer.child(keycap("Esc", k)).child(caption(l.tr("Back", "Retour", "Volver"), k));
        } else if let Some(Choice::Result(item)) = p.selected() {
            let allowed = actions(app, Some(item));
            for a in [Listen, Info, Add] {
                let key = app.commands.localized(a, l);
                if key.is_empty()
                    || !allowed.contains(&a)
                    || (compact && a != Listen)
                    || (bulk && a == Add)
                {
                    continue;
                }
                let label = match a {
                    Listen => l.tr("Preview", "Préécouter", "Escuchar"),
                    Info => "Info",
                    _ => l.tr("Add", "Ajouter", "Añadir"),
                };
                footer = footer.child(keycap(&key, k)).child(caption(label, k));
            }
            let mark = app.commands.localized(Mark, l);
            if !mark.is_empty() && local_id(app, Choice::Result(item)).is_some() {
                footer = footer
                    .child(keycap(&mark, k))
                    .child(caption(l.tr("Select", "Sélectionner", "Seleccionar"), k));
            }
        } else if !compact {
            footer = footer
                .child(keycap("↑ ↓", k))
                .child(caption(l.tr("Navigate", "Naviguer", "Navegar"), k));
            if p.item.is_none() {
                footer = footer
                    .child(keycap("← →", k))
                    .child(caption(l.tr("Categories", "Catégories", "Categorías"), k));
            }
        }
        if !compact && p.append.is_none() {
            footer = footer
                .child(keycap(if p.item.is_some() { "⌫" } else { "Esc" }, k))
                .child(caption(
                    if p.item.is_some() {
                        l.tr("Back", "Retour", "Volver")
                    } else {
                        l.close()
                    },
                    k,
                ));
        }
    }
    footer = footer.child(el().grow(1.)).child(caption(
        format!("{} / {}", p.index.map_or(0, |i| i + 1), p.rows.len()),
        k,
    ));
    body = body
        .child(app.divider(k, Divider::horizontal()))
        .child(footer);
    Dialog::new("commands", Palette.name(l))
        .open(true)
        .header(false)
        .fit()
        .width((width - 36.).min(if inspected.is_some() { 1000. } else { 800. }))
        .close_label(l.close())
        .child(crate::motion::fade(body.key("command-body"), 0.12))
        .on_close(|app: &mut App| app.commands.popup = None)
        .build(k, layers);
}
