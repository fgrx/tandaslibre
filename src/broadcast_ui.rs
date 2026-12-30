use crate::{
    audio_ui::{
        broadcast_equalizer_button, broadcast_slider_kit, player_background, queue_duration_label,
        timestamp, volume_control, waveform,
        PreviewSource, PreviewTrack, NEXT_ICON, PAUSE_ICON, PLAY_ICON, PREVIOUS_ICON,
    },
    broadcast::{
        graph_tandas, Edit, Entry, PlaylistPicker, QueueDrag, Removal, Transport, MAX_SECONDS,
    },
    catalog::{self, PlaybackMode},
    music_ui::{self, TRASH_ICON},
    playlist_import::{self, PastOrchestras, PastSet, PastTrack},
    track_audio_ui::{modified_label, track_button},
    ui::{self, App, BROADCAST_TAB_ICON},
};
use rune::{
    col, el, icon, row, text, Cursor, Cx, Drag, El, FileDialogOptions,
    Icon, Live, Phase, Pick, ScrollSpec, TextStyle, Tx,
};
use rune_kit::{
    ButtonVariant, Checkbox, ControlSize, Dialog, Divider, IconButtonVariant,
    Menu, MenuItem, NumberField, Placement, Slider, Switch,
};
use crate::appearance::{contrasting_tint, readable_tint, Button, IconButton, Role};
use std::{
    collections::{HashMap, HashSet},
    time::{Duration, Instant},
};

pub(crate) mod graph;
mod monitor;

pub(crate) const LIST: &str = "broadcast-list";
const PLAYER: &str = "broadcast-player";
const PLAYER_ROW: &str = "broadcast-player-row";
pub(crate) const TRANSPORT_CONTROLS: &str = "broadcast-transport-controls";
const PLAYER_HORIZONTAL_INSET: f32 = 10.0;
const PLAYER_RADIUS: f32 = 16.0;
const PLAYER_ARTWORK_WIDTH: f32 = 104.0;
const PLAYER_MIN_BODY_WIDTH: f32 = 260.0;
const RESET_ICON: Icon = Icon::svg(
    "broadcast-reset-icon",
    r#"<svg viewBox="0 0 24 24"><path d="M3 4v6h6M3.3 10a9 9 0 1 1 2 8" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/></svg>"#,
);
pub(crate) const STOP_ICON: Icon = Icon::svg(
    "broadcast-stop-icon",
    r#"<svg viewBox="0 0 24 24"><rect x="5" y="5" width="14" height="14" rx="2" fill="currentColor"/></svg>"#,
);
pub(crate) const FADE_ICON: Icon = Icon::svg(
    "broadcast-fade-icon",
    r#"<svg viewBox="0 0 24 24"><path d="M4 5v14m4-11v11m4-8v8m4-5v5m4-2v2" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"/></svg>"#,
);
pub(crate) fn view(app: &App, cx: &Cx<App>, layers: &mut Vec<El>) -> El {
    let queue = &app.audio.broadcast;
    let kit = &app.kit;
    let lang = app.language();
    let compact = cx.layout_size(LIST).map_or_else(
        || cx.layout_size("app-page").is_some_and(|[width, _]| width < 820.0),
        |[width, _]| width < 570.0,
    );
    let mut titles = HashMap::new();
    let mut past_titles = Vec::new();
    for (set_index, (_, set)) in queue.history.sets.iter().enumerate() {
        for (track_index, track) in set.tracks.iter().enumerate() {
            past_titles.push((
                TitleKey::new(&track.title),
                track.unsplit_title.as_deref().map(TitleKey::new),
                set_index,
                track_index,
            ));
        }
    }
    let keys: Vec<_> = queue
        .entries
        .iter()
        .map(|entry| TitleKey::new(&entry.title))
        .collect();
    for key in &keys {
        if !key.full.is_empty() {
            *titles.entry(key.full.clone()).or_insert(0) += 1;
        }
    }
    if let Some(step) = queue.monitor.dialog {
        monitor::dialog(app, step, layers);
    }
    if let Some(removal) = queue.pending_removal {
        removal_dialog(app, removal, layers);
    }
    if let Some(path) = &queue.history.preview_path {
        if let Some((_, set)) = queue.history.sets.iter().find(|(file, _)| file == path) {
            history_dialog(app, set, layers);
        }
    }
    let render_track = move |app: &App, entry: &Entry, key: &TitleKey| {
        let mut matches: Vec<PastMatch<'_>> = Vec::new();
        for (candidate, unsplit, set_index, track_index) in &past_titles {
            if !key.similar(candidate) && !unsplit.as_ref().is_some_and(|other| key.similar(other)) {
                continue;
            }
            let set = &app.audio.broadcast.history.sets[*set_index].1;
            let track = &set.tracks[*track_index];
            if !matches.iter().any(|seen| {
                seen.set == set.name
                    && seen.track.title == track.title
                    && seen.track.artist == track.artist
                    && seen.track.orchestra_id == track.orchestra_id
            }) {
                matches.push(PastMatch {
                    set: &set.name,
                    track,
                    same_title_and_orchestra: track.orchestra_id == Some(entry.orchestra_id)
                        && key.same_title(candidate),
                });
            }
        }
        track_row(
            app,
            entry,
            compact || entry.slot.is_some(),
            titles.get(&key.full).is_some_and(|&count| count > 1),
            &matches,
        )
    };
    if let Some(picker) = &queue.playlist_picker {
        load_playlist_dialog(app, picker, layers);
    }
    if let Some(target) = queue.add_menu {
        graph::add_menu(app, target).build_overlay(&app.menu_kit(), layers);
    }
    if let Some(target) = queue.cortina_picker {
        graph::cortina_picker(app, target, layers);
    }
    let content = if queue.entries.is_empty() {
        col().key("broadcast-graph").w_full().child(ui::copy(
            lang.tr(
                "Load a playlist or use Add to Broadcast in Tangos or Discover.",
                "Chargez une playlist ou utilisez Ajouter à la diffusion dans Tangos ou Découverte.",
                "Carga una lista o usa Añadir a la difusión en Tangos o Descubrir.",
            ),
            kit,
        )).child(graph::add_button(app, None))
    } else {
        graph::view(app, keys, compact, render_track)
    };
    let viewport = queue.viewport.bind(
        col()
            .grow(1.0)
            .min_h(0.0)
            .child(content),
    );
    // Continue a drag when its source leaves the mounted window.
    let viewport = viewport.on_drag(|app: &mut App, drag, tx| {
        if let Some(state) = &app.audio.broadcast.drag {
            drag_entries(app, state.source, state.whole_tanda, drag, tx);
        }
    });
    let viewport = app.tab_scroll(LIST, viewport);
    row()
        .key("broadcast-tab-content")
        .grow(1.0)
        .min_h(0.0)
        .padding(ui::TAB_CONTENT_INSET)
        .gap(12.0)
        .items_stretch()
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .min_h(0.0)
                .gap(10.0)
                .child(player(app, cx, layers))
                .children(
                    queue
                        .error
                        .as_ref()
                        .map(|error| ui::copy(error, kit).color(kit.c.danger.fg)),
                )
                .child(app.divider(kit, Divider::horizontal()))
                .child(kit.scroll_bar(viewport).grow(1.0).min_h(0.0)),
        )
        .child(sidebar(app)
            .transition(rune::Transition::offset(12., 0.).combined(rune::Transition::opacity()))
            .transition_motion(crate::motion::ease(0.2), crate::motion::ease(0.14)))
}

fn sidebar(app: &App) -> El {
    let queue = &app.audio.broadcast;
    let history = &queue.history;
    let kit = &app.panel_kit(Role::Sidebars);
    let mut button_kit = kit.clone();
    let background = kit.c.layer_01;
    button_kit.c.border_muted = contrasting_tint(background, background, 3.0);
    let lang = app.language();
    let close_icon = kit.glyph.close;
    let view_icon = kit.glyph.eye;
    let view_label = lang.tr("View playlist", "Voir la playlist", "Ver la lista");
    let can_load = matches!(queue.transport, Transport::Idle);
    let has_playlists = app
        .music
        .playlists()
        .any(|playlist| !playlist.tracks.is_empty());
    let entries = history.sets.iter().enumerate().map(|(index, (path, set))| {
        let help = path.display().to_string();
        let path = path.clone();
        let preview_path = path.clone();
        row()
            .key(format!("broadcast-history-{index}"))
            .w_full()
            .center_y()
            .gap(4.0)
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .child(
                        text(&set.name)
                            .font(kit.ty.body_medium)
                            .color(kit.c.text_base)
                            .wrap()
                            .help(help),
                    )
                    .child(ui::copy(
                        format!(
                            "{} {}",
                            set.tracks.len(),
                            ui::recording_unit(lang, set.tracks.len())
                        ),
                        kit,
                    )),
            )
            .child(
                Button::new(view_label)
                    .label_with(move |_, ink| icon(view_icon, 16.0).color(ink))
                    .variant(ButtonVariant::Outline)
                    .on_press(move |app: &mut App| {
                        app.audio.broadcast.history.preview_path = Some(preview_path.clone());
                    })
                    .build(&button_kit)
                    .help(view_label)
                    .w(24.0)
                    .px(0.0)
                    .key("view-playlist"),
            )
            .child(
                Button::new(lang.tr(
                    "Unload playlist",
                    "Décharger la playlist",
                    "Quitar la lista",
                ))
                .label_with(move |_, ink| icon(close_icon, 16.0).color(ink))
                .variant(ButtonVariant::Outline)
                .on_press(move |app: &mut App| {
                    app.audio
                        .broadcast
                        .history
                        .sets
                        .retain(|(file, _)| *file != path);
                })
                .build(&button_kit)
                .w(24.0)
                .px(0.0),
            )
    });
    let content = col()
        .w_full()
        .padding(10.0)
        .gap(8.0)
        .child(monitor::panel(app))
        .child(app.divider(kit, Divider::horizontal()))
        .child(
            col()
                .w_full()
                .gap(8.0)
                .pb(12.0)
                .child(crate::ball::button(app, &button_kit))
                .children(crate::ball::report_button(app, &button_kit))
                .child(
                    Button::new(load_playlist_label(app))
                        .icon(&music_ui::IMPORT_ICON)
                        .help(if !can_load {
                            lang.tr(
                                "Stop playback before loading a playlist",
                                "Arrêtez la lecture pour charger une playlist",
                                "Detén la reproducción para cargar una lista",
                            )
                        } else if !has_playlists {
                            lang.tr(
                                "No playlists with tracks in the library",
                                "Aucune playlist avec des morceaux dans la bibliothèque",
                                "No hay listas con temas en la biblioteca",
                            )
                        } else {
                            lang.tr(
                                "Load a library playlist as a full set",
                                "Charger une playlist de la bibliothèque comme bal complet",
                                "Cargar una lista de la biblioteca como sesión completa",
                            )
                        })
                        .disabled(!can_load || !has_playlists)
                        .variant(ButtonVariant::Outline)
                        .on_press(|app: &mut App| {
                            app.audio.broadcast.playlist_picker = Some(PlaylistPicker::default());
                        })
                        .build(&button_kit)
                        .w_full()
                        .key("broadcast-load-playlist"),
                )
                .child(music_ui::save_broadcast_button(app, &button_kit).w_full())
                .child(music_ui::export_broadcast_button(app, &button_kit).w_full())
                .child(
                    Button::new(lang.tr(
                        "Reset playback",
                        "Réinitialiser la lecture",
                        "Restablecer la reproducción",
                    ))
                    .icon(&RESET_ICON)
                    .help(lang.tr(
                        "Stop playback and mark all tracks as unplayed",
                        "Arrêter la lecture et marquer tous les morceaux comme non lus",
                        "Detener la reproducción y marcar todos los temas como no reproducidos",
                    ))
                    .variant(ButtonVariant::Outline)
                    .disabled(queue.entries.is_empty() && matches!(queue.transport, Transport::Idle))
                    .on_press(|app: &mut App| {
                        if let Ok((_, settings)) = &app.catalog {
                            if app.audio.broadcast.reset_playback(settings) {
                                app.notify(app.language().tr(
                                    "Playback reset",
                                    "Lecture réinitialisée",
                                    "Reproducción restablecida",
                                ));
                            }
                        }
                    })
                    .build(&button_kit)
                    .w_full()
                    .key("broadcast-reset-playback"),
                )
                .child(
                    Button::new(lang.tr(
                        "Clear broadcast list",
                        "Vider la liste de diffusion",
                        "Vaciar la lista de difusión",
                    ))
                    .icon(&TRASH_ICON)
                    .variant(ButtonVariant::Outline)
                    .disabled(!can_load || queue.entries.is_empty())
                    .on_press(|app: &mut App| {
                        app.audio.broadcast.pending_removal = Some(Removal::All);
                    })
                    .build(&button_kit)
                    .w_full()
                    .no_press_on_return()
                    .key("broadcast-clear-list"),
                ),
        )
        .child(seconds_field(
            app,
            0,
            lang.tr("Fade", "Fondu", "Fundido"),
            "broadcast-fade-seconds",
        ))
        .child(seconds_field(
            app,
            1,
            lang.tr(
                "Gap between tracks",
                "Pause entre morceaux",
                "Pausa entre temas",
            ),
            "broadcast-gap-seconds",
        ))
        .child(
            sidebar_switch(
                app,
                Switch::new(queue.auto_cortina).on_toggle(|app: &mut App| {
                    if let Ok((_, settings)) = &app.catalog {
                        app.audio.broadcast.toggle_auto_cortina(settings);
                    }
                }),
                lang.tr(
                    "Auto-fade cortinas",
                    "Fondu auto des cortinas",
                    "Fundido auto de cortinas",
                ),
            )
            .key("broadcast-auto-cortina"),
        )
        .child(seconds_field(
            app,
            2,
            lang.tr("Fade after", "Fondu après", "Fundido tras"),
            "broadcast-cortina-seconds",
        ))
        .child(
            sidebar_switch(
                app,
                Switch::new(queue.trim_silence).on_toggle(|app: &mut App| {
                    if let Ok((_, settings)) = &app.catalog {
                        app.audio.broadcast.toggle_trim_silence(settings);
                    }
                }),
                lang.tr(
                    "Trim silence",
                    "Couper les blancs",
                    "Recortar silencios",
                ),
            )
            .key("broadcast-trim-silence")
            .help(lang.tr(
                "Skip silence at the start and end of each track. Applies from the next track.",
                "Ignore les blancs en début et fin de morceau. S’applique dès le prochain morceau.",
                "Omite el silencio al inicio y al final de cada tema. Se aplica desde el siguiente tema.",
            )),
        )
        .child(app.divider(kit, Divider::horizontal()))
        .child(
            text(lang.tr("Previous sets", "Sets précédents", "Sets anteriores"))
                .font(TextStyle::new(17.0, 700.0))
                .color(kit.c.text_base),
        )
        .child(ui::copy(
            lang.tr(
                "Load playlists from previous sets to flag possible duplicates in your queue.",
                "Chargez les playlists des sets précédents pour repérer les doublons possibles dans la file.",
                "Carga listas de sets anteriores para detectar posibles duplicados en la cola.",
            ),
            kit,
        ))
        .child(
            row().w_full().center_y().gap(8.)
            .children(history.is_loading().then(|| crate::loading::dancers(kit)))
            .child(Button::new(if history.is_loading() {
                lang.tr("Loading", "Chargement", "Cargando")
            } else {
                lang.tr(
                    "Load playlists",
                    "Charger des playlists",
                    "Cargar listas",
                )
            })
            .icon(&music_ui::IMPORT_ICON)
            .variant(ButtonVariant::Outline)
            .disabled(history.is_loading())
            .on_press_tx(pick_history)
            .build(&button_kit)
            .grow(1.)
            .key("broadcast-load-history")),
        )
        .child(ui::copy(
            lang.tr(
                "Playlists loaded here are kept only for this session.",
                "Les playlists chargées ici ne sont conservées que pour cette session.",
                "Las listas que cargues aquí solo se conservan durante esta sesión.",
            ),
            kit,
        ))
        .children(entries)
        .children(
            history
                .errors
                .iter()
                .map(|error| ui::copy(error, kit).color(kit.c.danger.fg)),
        );
    let viewport = app.tab_scroll(
        "broadcast-sidebar",
        col().grow(1.0).min_h(0.0).child(content),
    );
    col()
        .w(210.0)
        .min_h(0.0)
        .fill(kit.c.layer_01)
        .child(kit.scroll_bar(viewport).grow(1.0).min_h(0.0))
}

fn load_playlist_label(app: &App) -> &'static str {
    app.language()
        .tr("Load a playlist", "Charger une playlist", "Cargar una lista")
}

fn load_playlist_dialog(app: &App, picker: &PlaylistPicker, layers: &mut Vec<El>) {
    let lang = app.language();
    let kit = &app.dialog_kit();
    let playlists: Vec<_> = app
        .music
        .playlists()
        .filter(|playlist| !playlist.tracks.is_empty())
        .collect();
    let selected = playlists.iter().position(|p| Some(p.id) == picker.selected);
    let ids: Vec<_> = playlists.iter().map(|p| p.id).collect();
    let label = lang.tr("Playlist", "Playlist", "Lista");
    let mut popup_layers = Vec::new();
    let select = ui::search_select(
        app,
        "broadcast-playlist-choice",
        label,
        playlists
            .iter()
            .map(|playlist| {
                let count = playlist.tracks.len();
                format!(
                    "{} · {count} {}",
                    playlist.name,
                    ui::recording_unit(lang, count)
                )
            })
            .collect(),
        selected,
        lang.tr("Choose a playlist", "Choisir une playlist", "Elegir una lista"),
        move |app, index| {
            if let Some(picker) = &mut app.audio.broadcast.playlist_picker {
                picker.selected = ids.get(index).copied();
                picker.error = None;
            }
        },
    )
    .fill()
    .build(kit, &mut popup_layers);
    let replacing = !app.audio.broadcast.entries.is_empty();
    let close = |app: &mut App| {
        app.open_select = None;
        app.audio.broadcast.playlist_picker = None;
    };
    Dialog::new("broadcast-playlist-picker", load_playlist_label(app))
        .open(true)
        .width(440.0)
        .fit()
        .description(if replacing {
            lang.tr(
                "The selected playlist will replace the current Broadcast queue.",
                "La playlist choisie remplacera la file de diffusion actuelle.",
                "La lista elegida sustituirá la cola de difusión actual.",
            )
        } else {
            lang.tr(
                "Choose a playlist from your library to prepare a full set.",
                "Choisissez une playlist de la bibliothèque pour préparer un bal complet.",
                "Elige una lista de tu biblioteca para preparar una sesión completa.",
            )
        })
        .close_label(lang.close())
        .on_close(close)
        .child(
            col()
                .padding(12.0)
                .gap(12.0)
                .child(select)
                .children(
                    picker
                        .error
                        .as_ref()
                        .map(|error| ui::copy(error, kit).color(kit.c.danger.fg)),
                )
                .child(
                    row()
                        .gap(8.0)
                        .justify_end()
                        .child(ui::action(lang.cancel()).on_press(close).build(kit))
                        .child({
                            let load = ui::action(if replacing {
                                lang.tr("Replace queue", "Remplacer la file", "Sustituir la cola")
                            } else {
                                lang.tr("Load", "Charger", "Cargar")
                            })
                            .variant(if replacing {
                                ButtonVariant::Danger
                            } else {
                                ButtonVariant::Submit
                            })
                            .disabled(selected.is_none())
                            .on_press_tx(load_playlist)
                            .build(kit)
                            .key("broadcast-confirm-load-playlist");
                            if replacing { load.no_press_on_return() } else { load.default_button() }
                        }),
                ),
        )
        .build(kit, layers);
    layers.extend(popup_layers);
}

fn load_playlist(app: &mut App, tx: &mut Tx) {
    let lang = app.language();
    let queue = &mut app.audio.broadcast;
    let Some(playlist) = queue
        .playlist_picker
        .as_ref()
        .and_then(|picker| picker.selected)
    else {
        return;
    };
    let Ok((_, settings)) = &mut app.catalog else {
        return;
    };
    match queue.load_playlist(settings, playlist) {
        Ok(duplicates) => {
            app.open_select = None;
            app.audio.clear_broadcast_preview();
            app.audio.warn_broadcast_duplicates(settings, &duplicates);
            tx.scroll_to_instant(LIST, 0.0, 0.0);
            app.notify(lang.tr("Playlist loaded", "Playlist chargée", "Lista cargada"));
        }
        Err(error) => {
            if let Some(picker) = &mut queue.playlist_picker {
                picker.error = Some(error.to_string());
            }
        }
    }
}

fn history_dialog(app: &App, set: &PastSet, layers: &mut Vec<El>) {
    let kit = &app.dialog_kit();
    let lang = app.language();
    let count = set.tracks.len();
    let settings = app.catalog.as_ref().ok().map(|(_, settings)| settings);
    let tracks = set.tracks.iter().enumerate().map(|(index, track)| {
        row()
            .key(format!("broadcast-history-track-{index}"))
            .w_full()
            .center_y()
            .gap(8.0)
            .padding(8.0)
            .radius(6.0)
            .fill(if index % 2 == 0 { kit.c.layer_02 } else { kit.c.layer_01 })
            .child(ui::copy((index + 1).to_string(), kit).w(34.0))
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(3.0)
                    .child(
                        text(&track.title)
                            .font(kit.ty.body_medium)
                            .color(kit.c.text_base)
                            .wrap(),
                    )
                    .children(track.artist.as_deref().map(|artist| ui::copy(artist, kit))),
            )
            .children(
                settings
                    .into_iter()
                    .flat_map(|settings| {
                        settings.listening_links_for(&track.title, track.artist.as_deref())
                    })
                    .map(|(service, url)| music_ui::listening_button(kit, lang, service, url)),
            )
    });
    let viewport = col()
        .key("broadcast-history-tracks")
        .w_full()
        .grow(1.0)
        .shrink()
        .min_h(0.0)
        .scroll(ScrollSpec::default())
        .child(col().w_full().children(tracks));
    Dialog::new("broadcast-history-preview", &set.name)
        .open(true)
        .width(880.0)
        .fit()
        .description(format!("{count} {}", ui::recording_unit(lang, count)))
        .close_label(lang.close())
        .on_close(|app: &mut App| app.audio.broadcast.history.preview_path = None)
        .child(
            col()
                .h(560.0)
                .shrink()
                .min_h(0.0)
                .padding(12.0)
                .child(kit.scroll_bar(viewport).grow(1.0).shrink().min_h(0.0)),
        )
        .build(kit, layers);
}

fn sidebar_switch(app: &App, switch: Switch, label: &str) -> El {
    let kit = &app.panel_kit(Role::Sidebars);
    switch.label(label).hide_label().build(kit).child(
        text(label)
            .font(kit.ty.ui_medium)
            .color(kit.c.text_base)
            .min_w(0.0)
            .wrap()
            .a11y_hidden(),
    )
}

fn pick_history(app: &mut App, tx: &mut Tx) {
    let lang = app.language();
    tx.open_files(
        FileDialogOptions {
            title: lang
                .tr(
                    "Load previous sets",
                    "Charger les sets précédents",
                    "Cargar sets anteriores",
                )
                .into(),
            ..Default::default()
        }
        .filter(
            lang.tr(
                "Playlist files",
                "Fichiers de playlist",
                "Archivos de lista",
            ),
            playlist_import::EXTENSIONS,
        ),
        |app: &mut App, result, _| match result {
            Ok(Some(paths)) => {
                let orchestras = PastOrchestras::new(
                    app.catalog
                        .as_ref()
                        .ok()
                        .into_iter()
                        .flat_map(|(catalog, _)| &catalog.orchestras)
                        .map(|orchestra| (orchestra.id, orchestra.name.as_str()))
                        .chain(app.audio.broadcast.entries.iter().map(|entry| {
                            (entry.orchestra_id, entry.orchestra_name.as_str())
                        })),
                );
                app.audio
                    .broadcast
                    .history
                    .load(paths, app.language(), orchestras, app.audio.waker.clone())
            }
            Ok(None) => {}
            Err(error) => app.audio.broadcast.history.errors = vec![error.to_string()],
        },
    );
}

fn timing_labels(
    queue: &crate::broadcast::Broadcast,
    duration: impl Fn(&Entry) -> Option<Duration>,
    pending: impl Fn(&Entry) -> bool,
    awaiting_trim: impl Fn(&Entry) -> bool,
) -> (String, String) {
    let mut known = Duration::ZERO;
    let mut count = 0u32;
    let mut missing = HashSet::new();
    let mut total_estimated = false;
    let mut remaining_estimated = false;
    for entry in queue.entries.iter().filter(|e| e.active && !e.cortina) {
        let estimated = match duration(entry) {
            Some(time) => {
                known += time;
                count += 1;
                awaiting_trim(entry)
            }
            None if pending(entry) => missing.insert(entry.id),
            // Unavailable files and invalid playback bounds have no reliable estimate.
            None => false,
        };
        total_estimated |= estimated;
        remaining_estimated |= estimated && (!entry.played || Some(entry.id) == queue.current());
    }
    let mean = known.checked_div(count);
    let (total, remaining) = queue.timing(Instant::now(), |entry| {
        if missing.contains(&entry.id) { mean } else { duration(entry) }
    });
    (queue_duration_label(total, total_estimated), queue_duration_label(remaining, remaining_estimated))
}

fn player(app: &App, cx: &Cx<App>, layers: &mut Vec<El>) -> El {
    let queue = &app.audio.broadcast;
    let kit = &app.panel_kit(Role::Surface);
    let lang = app.language();
    let current = queue
        .current()
        .and_then(|id| queue.entries.iter().find(|entry| entry.id == id));
    let title = match queue.transport {
        Transport::Preparing(_) => current.map_or("", |entry| entry.title(lang)),
        Transport::Playing { .. } => queue
            .playback
            .playing
            .as_ref()
            .map_or("", |track| track.title.as_str()),
        Transport::Waiting(_) | Transport::PausedGap(_) => lang.tr(
            "Pause between tracks",
            "Pause entre les morceaux",
            "Pausa entre temas",
        ),
        Transport::Idle => lang.tr(
            "Broadcast player",
            "Lecteur de diffusion",
            "Reproductor de difusión",
        ),
    };
    let status = match queue.transport {
        _ if queue.is_paused() => lang.tr("Paused", "En pause", "En pausa"),
        Transport::Playing { id, .. } if queue.pause_after == Some(id) => lang.tr(
            "Pausing at the end of this track",
            "Pause prévue à la fin du morceau",
            "Pausa programada al final del tema",
        ),
        Transport::Playing { .. } if queue.pause_after.is_some() => lang.tr(
            "Pausing at the end of this tanda",
            "Pause prévue à la fin de la tanda",
            "Pausa programada al final de la tanda",
        ),
        Transport::Playing { .. } if queue.playback.is_normalizing() => {
            lang.tr("Analyzing volume", "Analyse du volume", "Analizando volumen")
        }
        Transport::Playing { fade: Some(_), .. } => {
            lang.tr("Fading out", "Fondu en cours", "Fundido en curso")
        }
        Transport::Playing { .. } => {
            lang.tr("Now playing", "En cours de lecture", "En reproducción")
        }
        Transport::Waiting(_) => queue.next().map_or("", |entry| entry.title(lang)),
        Transport::Preparing(_) => lang.tr(
            "Analyzing audio…",
            "Analyse du morceau…",
            "Analizando el audio…",
        ),
        Transport::Idle | Transport::PausedGap(_) => "",
    };
    let playing = queue.playback.playing.as_ref();
    let width = cx.layout_size(PLAYER_ROW).map_or(386.0, |size| size[0]);
    let artwork = current
        .filter(|_| width >= PLAYER_MIN_BODY_WIDTH + PLAYER_ARTWORK_WIDTH)
        .and_then(|entry| {
            playing.and_then(|player| app.audio.broadcast_video.as_ref()?.thumbnail(player))
                .or_else(|| app.player_artwork(entry.orchestra_id, entry.cortina))
                .or_else(|| app.player_artwork(0, true))
        });
    let body_width = width - artwork.as_ref().map_or(0.0, |_| PLAYER_ARTWORK_WIDTH);
    let mut body = col()
        .key(PLAYER)
        .w(0.0)
        .grow(1.0)
        .min_w(0.0)
        .px(PLAYER_HORIZONTAL_INSET)
        .py(3.0)
        .gap(3.0)
        .child(
            row()
                .center_y()
                .gap(10.0)
                .child(icon(&BROADCAST_TAB_ICON, 20.0).color(kit.c.text_accent))
                .children(current.and_then(|entry| {
                    track_button(
                        app,
                        entry.track,
                        "broadcast-player-track-audio",
                        ControlSize::Regular,
                    )
                }))
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(2.0)
                        .child(
                            crate::motion::fade(text(title).key(format!("on-air-title-{:?}", queue.current())), 0.24)
                                .font(TextStyle::new(17.0, 700.0))
                                .color(kit.c.text_base)
                                .truncate(),
                        )
                        .children((!status.is_empty()).then(|| {
                            text(status)
                                .font(kit.ty.ui_compact)
                                .color(kit.c.text_muted)
                                .truncate()
                        })),
                ),
        );
    if let (Some(id), Some(playing)) = (queue.current(), playing) {
        let position = queue.scrub_position.unwrap_or_else(|| playing.position());
        let clock = timestamp(position);
        let duration = playing.duration.filter(|duration| !duration.is_zero());
        let progress = duration.map_or(0.0, |duration| {
            (position.as_secs_f64() / duration.as_secs_f64()).clamp(0.0, 1.0) as f32
        });
        let clock = match duration {
            Some(duration) => format!("{clock} / {}", timestamp(duration)),
            None => clock,
        };
        // Keep the clock beside the timeline so the transport fits without an extra row.
        const CLOCK_WIDTH: f32 = 88.0;
        const TIMELINE_GAP: f32 = 8.0;
        let mut timeline = col()
            .w(0.0)
            .grow(1.0)
            .min_w(0.0)
            .gap(2.0)
            .child(broadcast_waveform(app, Some(progress)));
        if let Some(duration) = duration {
            let seek_width =
                body_width - 2.0 * PLAYER_HORIZONTAL_INSET - CLOCK_WIDTH - TIMELINE_GAP;
            timeline = timeline.child(
                Slider::new("broadcast-seek", progress)
                    .width(seek_width.max(1.0))
                    .control_size(ControlSize::Mini)
                    .label(lang.tr(
                        "Playback position",
                        "Position de lecture",
                        "Posición de reproducción",
                    ))
                    .hide_label()
                    .value_text(&clock)
                    .disabled(queue.playback.output_failed())
                    .on_change_tx(move |app: &mut App, fraction, done, tx| {
                        app.audio.broadcast.scrub(
                            id,
                            duration.mul_f64(fraction.into()),
                            done,
                            lang,
                            tx,
                        );
                    })
                    .build(&broadcast_slider_kit(kit.clone())),
            );
        }
        body = body.child(
            row().center_y().gap(TIMELINE_GAP).child(timeline).child(
                text(clock)
                    .font(kit.ty.ui)
                    .color(kit.c.text_muted)
                    .align(rune::Align::End)
                    .w(CLOCK_WIDTH)
                    .truncate(),
            ),
        );
    } else {
        body = body.child(broadcast_waveform(app, None));
    }
    let output_controls = row()
        .center_y()
        .gap(8.0)
        .child(volume_control(app, PlaybackMode::Broadcast))
        .child(broadcast_equalizer_button(app, layers));
    // Reserve room for both groups even when the player's artwork is visible.
    let controls = controls(app, layers);
    let toolbar = if body_width >= 460.0 {
        row()
            .w_full()
            .center_y()
            .gap(12.0)
            .justify_between()
            .child(controls)
            .child(output_controls)
    } else {
        col()
            .w_full()
            .gap(3.0)
            .child(controls)
            .child(row().w_full().justify_end().child(output_controls))
    };
    let (total, remaining) = timing_labels(
        queue,
        |entry| app.audio.broadcast_duration(entry),
        |entry| app.audio.broadcast_duration_pending(entry),
        |entry| app.audio.broadcast_duration_estimated(entry),
    );
    let timing = format!(
        "{} : {}  ·  {} : {}",
        lang.tr("Total time without cortinas", "Temps total sans cortinas", "Tiempo total sin cortinas"),
        total,
        lang.tr("Remaining", "Restant", "Restante"), remaining,
    );
    player_background(row(), kit)
        .key(PLAYER_ROW)
        .w_full()
        .radius(PLAYER_RADIUS)
        .clip_rounded(PLAYER_RADIUS)
        .children(artwork.map(|artwork| {
            // Stretch the slot to the controls; the portrait's intrinsic size must not set the row height.
            crate::motion::fade(el().key(format!("on-air-art-{:?}", queue.current())), 0.25)
                .w(PLAYER_ARTWORK_WIDTH)
                .self_stretch()
                .child(
                    artwork
                        .key("broadcast-player-artwork")
                        .absolute(0.0, 0.0)
                        .w_full()
                        .h_full(),
                )
        }))
        .child(body.child(toolbar).child(
            text(timing)
                .key("broadcast-queue-timing")
                .w_full()
                .align(rune::Align::Center)
                .font(kit.ty.ui)
                .color(kit.c.text_muted)
                .max_lines(1),
        ))
}

fn broadcast_waveform(app: &App, progress: Option<f32>) -> El {
    let kit = &app.panel_kit(Role::Surface);
    let lang = app.language();
    let queue = &app.audio.broadcast;
    let Some(progress) = progress else {
        return el()
            .key("broadcast-waveform")
            .w_full()
            .h(2.0)
            .fill(kit.c.border_muted)
            .a11y_hidden();
    };
    let Some(samples) = queue.waveform().cloned() else {
        return waveform::pending(kit, lang, queue.waveform_loading()).key("broadcast-waveform");
    };
    let peak_scale = waveform::peak_scale(&samples);
    waveform::view(
        kit,
        lang,
        samples,
        progress,
        waveform::PLAYER_HEIGHT,
        waveform::MINI_INSET,
        peak_scale,
    )
    .key("broadcast-waveform")
}

fn controls(app: &App, layers: &mut Vec<El>) -> El {
    let queue = &app.audio.broadcast;
    let kit = &app.kit;
    let lang = app.language();
    let running = !matches!(queue.transport, Transport::Idle);
    let paused = queue.is_paused();
    let skip_button = |icon, label, fade, key| {
        IconButton::new(icon)
            .label(label)
            .help(label)
            .disabled(!queue.can_skip(fade))
            .on_press_tx(move |app: &mut App, tx| {
                if let Ok((_, settings)) = &app.catalog {
                    app.audio.broadcast.skip(settings, fade, Instant::now(), tx);
                }
            })
            .build(kit)
            .key(key)
    };
    let (icon, label, key) = if !running {
        let label = if queue.entries.is_empty() || queue.next().is_some() {
            lang.tr(
                "Start broadcast",
                "Lancer la diffusion",
                "Iniciar la difusión",
            )
        } else {
            lang.tr(
                "Play the list again",
                "Rejouer la liste",
                "Volver a reproducir la lista",
            )
        };
        (&PLAY_ICON, label, "broadcast-start")
    } else if paused {
        (
            &PLAY_ICON,
            lang.tr("Resume", "Reprendre", "Reanudar"),
            "broadcast-resume",
        )
    } else {
        (
            &PAUSE_ICON,
            lang.tr("Pause", "Mettre en pause", "Pausar"),
            "broadcast-pause",
        )
    };
    let show_pause_menu = matches!(queue.transport, Transport::Playing { paused_at: None, .. });
    let toggle = IconButton::new(icon)
        .label(label)
        .help(label)
        .variant(IconButtonVariant::Submit)
        .disabled(
            (queue.entries.is_empty() && !running)
                || matches!(queue.transport, Transport::Preparing(_)),
        )
        .on_press_tx(move |app: &mut App, tx| {
            if let Ok((_, settings)) = &app.catalog {
                if show_pause_menu {
                    app.audio.broadcast.pause_menu_open = !app.audio.broadcast.pause_menu_open;
                } else if running {
                    app.audio.broadcast.toggle_pause(Instant::now(), tx);
                } else {
                    app.audio.broadcast.start(settings, tx);
                }
            }
        })
        .build(kit)
        .key(key);
    let toggle = if show_pause_menu {
        let pending = queue.pause_after.is_some();
        let after = if pending {
            lang.tr("Cancel scheduled pause", "Annuler la pause programmée", "Cancelar la pausa programada")
        } else {
            lang.tr("Pause at end of track", "À la fin du morceau", "Al final del tema")
        };
        Menu::new("broadcast-pause-options")
            .label(label)
            .trigger(toggle)
            .open(queue.pause_menu_open)
            .placement(Placement::TopStart)
            .on_close(|app: &mut App| app.audio.broadcast.pause_menu_open = false)
            .item(MenuItem::new(lang.tr("Pause now", "Mettre en pause maintenant", "Pausar ahora"))
                .key("broadcast-pause-now")
                .shortcut(app.commands.label(ui::commands::Action::Pause))
                .on_select_tx(|app: &mut App, tx| app.audio.broadcast.toggle_pause(Instant::now(), tx)))
            .item(MenuItem::new(after)
                .key("broadcast-pause-after-track")
                .shortcut(app.commands.label(if pending {ui::commands::Action::Cancel} else {ui::commands::Action::After}))
                .on_select(move |app: &mut App| {
                    let queue = &mut app.audio.broadcast;
                    queue.pause_menu_open = false;
                    queue.pause_after = if pending { None } else { queue.current() };
                }))
            .build(&app.menu_kit(), layers)
    } else {
        toggle
    };
    row()
        .key(TRANSPORT_CONTROLS)
        .gap(8.0)
        .child(
            IconButton::new(&PREVIOUS_ICON)
                .label(lang.tr("Previous track", "Piste précédente", "Tema anterior"))
                .disabled(queue.previous().is_none())
                .on_press_tx(|app: &mut App, tx| {
                    if let Ok((_, settings)) = &app.catalog {
                        app.audio.broadcast.play_previous(settings, tx);
                    }
                })
                .build(kit)
                .key("broadcast-previous"),
        )
        .child(
            IconButton::new(&STOP_ICON)
                .label(lang.tr("Stop", "Arrêter", "Detener"))
                .disabled(!running)
                .on_press(|app: &mut App| app.audio.broadcast.stop())
                .build(kit)
                .key("broadcast-stop"),
        )
        .child(toggle)
        .child(skip_button(
            &NEXT_ICON,
            lang.tr("Next track", "Piste suivante", "Tema siguiente"),
            false,
            "broadcast-next",
        ))
        .child(skip_button(
            &FADE_ICON,
            lang.tr(
                "Fade to next",
                "Suivante avec fondu",
                "Siguiente con fundido",
            ),
            true,
            "broadcast-fade-next",
        ))
}

fn seconds_field(app: &App, index: usize, label: &str, key: &'static str) -> El {
    let kit = &app.panel_kit(Role::Sidebars);
    let field = NumberField::new(&app.audio.broadcast.fields[index])
        .integer()
        .stepper(true)
        .range(0.0..=f64::from(MAX_SECONDS))
        .label(label)
        .width(Some(90.0))
        .on_edit(move |app: &mut App| &mut app.audio.broadcast.fields[index])
        .on_commit(move |app: &mut App, value| {
            if let Ok((_, settings)) = &app.catalog {
                app.audio.broadcast.set_seconds(settings, index, value);
            }
        })
        .build(&app.field_kit(kit, Role::Form))
        .key(key);
    row()
        .w_full()
        .center_y()
        .gap(4.0)
        .child(
            text(label)
                .font(kit.ty.ui_medium)
                .color(kit.c.text_base)
                .grow(1.0)
                .min_w(0.0)
                .wrap(),
        )
        .child(field)
        .child(text("(secs)").font(kit.ty.ui_medium).color(kit.c.text_base))
}

struct TitleKey {
    full: String,
    base: String,
    undated: String,
}

impl TitleKey {
    fn new(title: &str) -> Self {
        let unnumbered = playlist_import::without_track_number(title);
        let base = unnumbered.split(['(', '[']).next().unwrap_or(unnumbered);
        let base = base
            .split(['–', '—', '−'])
            .next()
            .unwrap_or(base);
        let base = base.split(" - ").next().unwrap_or(base);
        let base = base
            .rsplit_once('-')
            .filter(|(_, suffix)| suffix.trim().eq_ignore_ascii_case("instrumental"))
            .map_or(base, |(title, _)| title);
        Self {
            full: catalog::key(title),
            base: catalog::key(base),
            undated: catalog::key(without_year(title)),
        }
    }

    fn similar(&self, other: &Self) -> bool {
        if self.full.is_empty() || other.full.is_empty() {
            return false;
        }
        self.same_title(other)
            || (self.base.len() >= 3 && self.base == other.base)
            || catalog::one_edit_apart(&self.base, &other.base)
    }

    fn same_title(&self, other: &Self) -> bool {
        !self.full.is_empty()
            && (self.full == other.full
                || (!self.undated.is_empty() && self.undated == other.undated))
    }
}

fn without_year(title: &str) -> &str {
    let end = title.trim_end().trim_end_matches([')', ']']).trim_end();
    let Some((prefix, year)) = end.split_at_checked(end.len().saturating_sub(4)) else {
        return title;
    };
    let separators = [' ', '\t', '-', '–', '—', '_', '(', '['];
    if prefix.ends_with(separators)
        && year.parse::<u16>().is_ok_and(|year| (1900..=2099).contains(&year))
    {
        prefix.trim_end_matches(separators)
    } else {
        title
    }
}

struct PastMatch<'a> {
    set: &'a str,
    track: &'a PastTrack,
    same_title_and_orchestra: bool,
}

struct TrackDrop {
    id: i64,
    rect: Live<[f32; 4]>,
}

pub(crate) fn drag_from_library(app: &mut App, [x, y]: [f32; 2], dropping: bool, tx: &mut Tx) {
    use crate::{broadcast::QueueTarget, music_ui::broadcast_target};
    let viewport = &app.audio.broadcast.viewport;
    let [left, top, width, height] = viewport.rect.get();
    if !(left..left + width).contains(&x) || !(top..top + height).contains(&y) {
        broadcast_target(app, None, dropping);
        return;
    }
    if !dropping {
        viewport.scroll_near_edge(LIST, [x, y], tx);
    }
    tx.element_at_in_with(LIST, x, y, Pick::new().interactive(true), move |app: &mut App, hit, _| {
        let target = hit.and_then(|hit| {
            if app.music.dragging_tracks() {
                if let Some(track) = hit.data::<TrackDrop>() {
                    let [_, top, _, height] = track.rect.get();
                    let after = y >= top + height / 2.0;
                    let entry = app.audio.broadcast.entries.iter().find(|e| e.id == track.id)?;
                    if entry.slot.is_none() || (app.music.library_tab() != catalog::Tab::Cortinas && !entry.cortina) {
                        return Some(QueueTarget::Track { anchor: track.id, after });
                    }
                }
            }
            hit.data::<QueueTarget>().copied()
                .or_else(|| Some(hit.data::<graph::SavedTandaDrop>()?.target(y)))
        }).unwrap_or(QueueTarget::End);
        broadcast_target(app, Some(target), dropping);
    });
}

pub(crate) fn drag_preview(app: &App, size: [f32; 2]) -> Option<El> {
    use ui::drag_cards::{preview, Hand};
    let queue = &app.audio.broadcast;
    let drag = queue.drag.as_ref()?;
    let point = drag.preview_at?;
    let lang = app.language();
    let entry = queue.entries.iter().find(|e| e.id == drag.source)?;
    if drag.whole_tanda && !entry.cortina {
        let group = crate::broadcast::graph_groups(&queue.entries).find(|g| g[0].id == drag.source)?;
        let titles = group.iter().take(4).map(|e| e.title(lang)).collect();
        let title = graph::tanda_title(group, lang).0;
        Some(preview(app, size, point, Hand::Tanda(group.len(), titles), graph::card_color(app, group),
            &title, &entry.orchestra_name))
    } else {
        let color = app.track_color(entry.color, &entry.musical_type, entry.cortina);
        Some(preview(app, size, point, Hand::Tracks(drag.ids.len()), color,
            entry.title(lang), &entry.orchestra_name))
    }
}

pub(crate) fn preview_entry(app: &mut App, id: i64) {
    let Ok((_, settings)) = &app.catalog else { return };
    let Some(entry) = app.audio.broadcast.entries.iter().find(|entry| entry.id == id)
    else { return };
    let Some(path) = &entry.path else { return };
    app.audio.play_preview(
        PreviewSource::Broadcast(id),
        PreviewTrack { id: entry.track, playlist_entry: None, as_cortina: entry.cortina },
        entry.label(settings.language()),
        path.clone(),
        settings,
    );
}

pub(crate) fn shift_tracks(app: &mut App, down: bool, tx: &mut Tx) -> bool {
    use crate::broadcast::graph_groups;
    let queue = &app.audio.broadcast;
    if queue.drag.is_some() || queue.pending_removal.is_some() {
        return false;
    }
    let track = app.commands.queue_track;
    let Some(group) = graph_groups(&queue.entries).find(|group| {
        if let Some(id) = track {
            group.iter().any(|e| e.id == id)
        } else if !queue.selected.is_empty() {
            group.iter().any(|e| queue.selected.contains(&e.id))
        } else {
            Some(group[0].id) == app.commands.queue_card
        }
    }) else { return false };
    let first = group[0].id;
    let whole_tanda = track.is_none() && queue.selected.is_empty();
    let (ids, anchor, focus) = if whole_tanda {
        let rows = graph::row_ranges(&queue.entries);
        let row = rows.iter().position(|r| queue.entries[r.clone()].iter().any(|e| e.id == first)).unwrap();
        let Some(neighbor) = row.checked_add_signed(if down { 1 } else { -1 })
            .and_then(|i| rows.get(i)) else { return true };
        let anchor = queue.entries[if down { neighbor.end - 1 } else { neighbor.start }].id;
        if !graph::can_move_tanda(queue, first, anchor, down) {
            return true;
        }
        (group.iter().map(|e| e.id).collect(), anchor, None)
    } else {
        let ids = match track {
            Some(id) if !queue.selected.contains(&id) => HashSet::from([id]),
            _ => queue.selected.clone(),
        };
        let indices: Vec<_> = group.iter().enumerate()
            .filter_map(|(i, e)| ids.contains(&e.id).then_some(i)).collect();
        if indices.len() != ids.len() { return true; }
        let edge = if down { *indices.last().unwrap() } else { indices[0] };
        let Some(next) = edge.checked_add_signed(if down { 1 } else { -1 })
            .and_then(|i| group.get(i)) else { return true };
        (ids, next.id, Some(track.unwrap_or(group[edge].id)))
    };
    edit_queue(app, Edit::Move { ids: &ids, anchor, after: down, whole_tanda });
    let queue = &mut app.audio.broadcast;
    if let Some(id) = focus {
        if let Some(group) = graph_groups(&queue.entries).find(|g| g.iter().any(|e| e.id == id)) {
            app.commands.queue_card = Some(group[0].id);
            app.commands.queue_track = Some(id);
            queue.collapsed_tandas.remove(&group[0].id);
            tx.scroll_into_view(format!("broadcast-track-{id}"));
        }
    } else {
        tx.scroll_into_view(format!("broadcast-row-{first}"));
    }
    true
}

fn drag_entries(app: &mut App, id: i64, whole_tanda: bool, drag: &Drag, tx: &mut Tx) {
    let queue = &mut app.audio.broadcast;
    if queue.current() == Some(id) || drag.cancelled() {
        queue.drag = None;
        return;
    }
    let dropping = drag.phase == Phase::Up;
    if drag.phase == Phase::Down {
        let ids = if whole_tanda {
            let Some(group) =
                crate::broadcast::graph_groups(&queue.entries).find(|group| group[0].id == id)
            else {
                return;
            };
            if group.iter().any(|entry| Some(entry.id) == queue.current()) {
                return;
            }
            group.iter().map(|entry| entry.id).collect()
        } else if queue.selected.contains(&id) {
            queue.selected.clone()
        } else {
            HashSet::from([id])
        };
        queue.drag = Some(QueueDrag {
            preview_at: None,
            alternative: None,
            source: id,
            ids,
            target: None,
            whole_tanda,
        });
        return;
    }
    let Some(state) = &mut queue.drag else {
        return;
    };
    if drag.dx.hypot(drag.dy) <= 4.0 {
        if dropping {
            queue.drag = None;
        } else {
            state.preview_at = None;
            state.target = None;
            state.alternative = None;
        }
        return;
    }
    let [x, y] = drag.window_point();
    state.preview_at = Some([x, y]);
    if !dropping {
        queue.viewport.scroll_near_edge(LIST, [x, y], tx);
    }
    tx.element_at_in_with(
        LIST,
        x,
        y,
        Pick::new().interactive(true),
        move |app: &mut App, hit, _| {
            let queue = &mut app.audio.broadcast;
            let Some(state) = queue.drag.as_ref().filter(|drag| drag.source == id) else {
                return;
            };
            let alternative = hit.as_ref().and_then(|hit| {
                let target = hit.data::<graph::AlternativeDrop>().map(|drop| drop.0)
                    .or_else(|| {
                        if !state.whole_tanda { return None; }
                        hit.data::<graph::SlotDrop>()?.side_target(x, y)
                    })?;
                let destination = queue.entries.iter().find(|e| e.id == target)?;
                (!state.ids.contains(&target)
                    && (!destination.cortina || state.ids.len() == 1)
                    && queue.entries.iter().filter(|e| state.ids.contains(&e.id)).all(|e| {
                        e.cortina == destination.cortina && !e.played
                            && (e.slot.is_none() || e.slot != destination.slot)
                    })).then_some(target)
            });
            let target = hit.filter(|_| alternative.is_none()).and_then(|hit| {
                let track = hit.data::<TrackDrop>();
                let (anchor, after) = match hit.data::<graph::CardDrop>() {
                    Some(card) if state.whole_tanda || track.is_none() => card.anchor(y),
                    _ => {
                        let track = track?;
                        let [_, top, _, height] = track.rect.get();
                        (track.id, y >= top + height / 2.0)
                    }
                };
                (!state.ids.contains(&anchor)
                    && queue.current() != Some(anchor)
                    && (!state.whole_tanda || graph::can_drop_tanda(queue, state, anchor, after)))
                    .then_some((anchor, after))
            });
            if dropping {
                if let Some(target) = alternative {
                    if let Some(state) = queue.drag.take() {
                        edit_queue(app, Edit::Alternative { ids: &state.ids, target });
                    }
                    return;
                }
                if let (Some(state), Some((anchor, after))) = (queue.drag.take(), target) {
                    edit_queue(
                        app,
                        Edit::Move {
                            ids: &state.ids,
                            anchor,
                            after,
                            whole_tanda: state.whole_tanda,
                        },
                    );
                }
            } else if let Some(drag) = &mut queue.drag {
                drag.target = target;
                drag.alternative = alternative;
            }
        },
    );
}

fn track_row(app: &App, entry: &Entry, compact: bool, duplicate: bool, past: &[PastMatch<'_>]) -> El {
    let queue = &app.audio.broadcast;
    let lang = app.language();
    let id = entry.id;
    let current = queue.current() == Some(id);
    let cortina = entry.cortina;
    let colors = app.broadcast_colors;
    let track_color = app.track_color(entry.color, &entry.musical_type, cortina);
    let played = entry.played && !current;
    let background = if played {
        colors.played
    } else {
        track_color.unwrap_or_else(|| {
            app.palette().color(Role::Cards).unwrap_or(app.kit.c.layer_01)
        })
    };
    let played_border = track_color
        .filter(|_| played)
        .map(|color| readable_tint(color, background));
    let kit = &app.surface_kit(background);
    let previous_set_ink = readable_tint(colors.previous_set, background);
    let duplicate_ink = readable_tint(colors.duplicate, background);
    let missing = !entry.path.as_deref().is_some_and(crate::audio::local_file_available);
    let title_color = if missing {
        kit.c.danger.fg
    } else if !past.is_empty() {
        previous_set_ink
    } else if duplicate {
        duplicate_ink
    } else if played {
        kit.c.text_muted
    } else {
        kit.c.text_base
    };
    let repeated_orchestra = past.iter().any(|item| item.same_title_and_orchestra);
    let past_warning = if repeated_orchestra {
        Some(lang.tr(
            "Same title and orchestra in a previous set",
            "Même titre et même orchestre dans un set précédent",
            "Mismo título y orquesta en un set anterior",
        ))
    } else {
        (!past.is_empty()).then(|| {
            lang.tr(
                "Similar title in a previous set",
                "Titre similaire dans un set précédent",
                "Título parecido en un set anterior",
            )
        })
    };
    let detail = [
        missing.then(|| ui::missing_file_label(lang)),
        past_warning,
        Some(entry.credit()).filter(|credit| !credit.is_empty()),
        current.then(|| lang.tr("On air", "En cours de diffusion", "En reproducción")),
        played.then(|| lang.tr("Played", "Joué", "Reproducido")),
        duplicate.then(|| lang.tr("Duplicate title", "Titre en double", "Título duplicado")),
        entry.cortina.then_some("Cortina"),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" · ");
    let mut detail_help = detail.clone();
    for item in past
        .iter()
        .filter(|item| item.same_title_and_orchestra)
        .chain(past.iter().filter(|item| !item.same_title_and_orchestra))
    {
        let PastMatch { set, track, .. } = item;
        let artist = track.artist.as_deref().unwrap_or_else(|| {
            lang.tr("Unknown artist", "Artiste inconnu", "Artista desconocido")
        });
        detail_help.push_str(&format!("\n{set} : {artist} — {}", track.title));
    }
    let moving = queue
        .drag
        .as_ref()
        .is_some_and(|drag| drag.preview_at.is_some() && !drag.whole_tanda && drag.ids.contains(&id));
    let insertion = queue
        .drag
        .as_ref()
        .filter(|drag| !drag.whole_tanda)
        .and_then(|drag| drag.target)
        .filter(|(anchor, _)| *anchor == id && !current)
        .or_else(|| match app.music.broadcast_insertion() {
            Some(crate::broadcast::QueueTarget::Track { anchor, after }) if anchor == id => Some((id, after)),
            _ => None,
        });
    let line = |after| crate::motion::insertion(insertion == Some((id, after)), kit);
    let title = entry.title(lang);
    let track = app.catalog.as_ref().ok()
        .filter(|_| !cortina)
        .and_then(|(catalog, _)| catalog.find_track(entry.track));
    let display_title = match track {
        Some(track) => format!("{title} · {}", track.singer_credit(lang)),
        None => title.to_owned(),
    };
    let description = row()
        .key("broadcast-drag-track")
        .hit()
        .grow(1.0)
        .center_y()
        .min_w(0.0)
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(music_ui::broadcast_track_context(
                    row().center_y().gap(6.0).min_w(0.0)
                        .child(text(display_title.clone())
                            .font(if current {
                                TextStyle::new(21.0, 750.0)
                            } else {
                                kit.ty.body_medium
                            })
                            .color(title_color)
                            .help(display_title)
                            .min_w(0.0)
                            .shrink()
                            .max_lines(1))
                        .children(modified_label(app, kit, entry.audio_modified)),
                    id,
                ))
                .child(
                    row().center_y().gap(8.0)
                    .child(text(detail)
                        .font(if repeated_orchestra { kit.ty.ui_medium } else { kit.ty.ui })
                        .color(if missing {
                            kit.c.danger.fg
                        } else if past_warning.is_some() {
                             previous_set_ink
                        } else if duplicate {
                             duplicate_ink
                        } else {
                            kit.c.text_muted
                        })
                        .key(if past_warning.is_some() {
                            "broadcast-past-matches"
                        } else {
                            "broadcast-track-description"
                        })
                        .help(detail_help)
                        .min_w(0.0)
                        .shrink()
                        .max_lines(1))
                    .children(track.and_then(|track| track.year).map(|year| {
                        text(year.to_string()).font(kit.ty.ui).color(kit.c.text_muted)
                    }))
                    .children(ui::playback_bpm_label(entry.bpm, entry.speed).map(|bpm| {
                        text(bpm).font(kit.ty.ui).color(kit.c.text_muted)
                    }))
                    .child(text(queue_duration_label(
                        app.audio.broadcast_duration(entry),
                        app.audio.broadcast_duration_estimated(entry),
                    ))
                        .key("broadcast-track-duration")
                        .font(kit.ty.ui)
                        .color(kit.c.text_muted)),
                ),
        );
    let description = if current {
        description
    } else {
        description
            .cursor(if moving {
                Cursor::Grabbing
            } else {
                Cursor::Grab
            })
            .help(lang.tr(
                "Drag to reorder. Check tracks to move them together.",
                "Fais glisser pour réordonner. Coche les morceaux pour les déplacer ensemble.",
                "Arrastra para reordenar. Marca los temas para moverlos juntos.",
            ))
            .on_drag(move |app: &mut App, drag, tx| {
                let whole_card = cortina && !app.audio.broadcast.selected.contains(&id);
                drag_entries(app, id, whole_card, drag, tx)
            })
    };
    let summary = row()
        .grow(1.0)
        .min_w(0.0)
        .center_y()
        .gap(8.0)
        .child(
            Checkbox::new(!current && queue.selected.contains(&id))
                .disabled(current)
                .on_toggle(move |app: &mut App| {
                    app.commands.track_range = None;
                    let queue = &mut app.audio.broadcast;
                    if queue.current() != Some(id) && !queue.selected.remove(&id) {
                        queue.selected.insert(id);
                        if !cortina {
                            app.commands.queue_track = Some(id);
                            app.commands.queue_card = crate::broadcast::graph_groups(&queue.entries)
                                .find(|g| g.iter().any(|e| e.id == id)).map(|g| g[0].id);
                        }
                    }
                })
                .build(kit)
                .label(format!(
                    "{} : {}",
                    lang.tr("Select to move", "Sélectionner pour déplacer", "Seleccionar para mover"),
                    entry.title(lang),
                ))
                .key("broadcast-select-track"),
        )
        .child(description);
    let actions = row()
        .center_y()
        .gap(if compact { 6.0 } else { 8.0 })
        .child(music_ui::rating_summary(app, kit, entry.rating))
        .children(crate::karaoke::broadcast_control(app, entry, kit))
        .child(music_ui::track_details_button(
            app, kit, format!("broadcast-track-details-{id}"), entry.track,
        ))
        .child(
            Switch::new(cortina)
                .disabled(entry.slot.is_some())
                .label("Cortina")
                .on_toggle(move |app: &mut App| edit_queue(app, Edit::Cortina(id, !cortina)))
                .build(kit)
                .key("broadcast-cortina-toggle"),
        )
        .children(track_button(
            app, entry.track, "track-audio-settings-button", ControlSize::Large,
        ))
        .child({
            let source = PreviewSource::Broadcast(id);
            let (glyph, label, help) = app.audio.preview_action(
                source,
                lang,
                lang.tr("Preview", "Préécouter", "Escuchar"),
                lang.tr(
                    "Play on the preview output",
                    "Lire sur la sortie d’écoute",
                    "Reproducir en la salida de escucha",
                ),
            );
            IconButton::new(glyph)
                .control_size(ControlSize::Large)
                .label(label)
                .help(help)
                .disabled(missing)
                .on_press(move |app: &mut App| preview_entry(app, id))
                .build(kit)
                .key("broadcast-preview")
        })
        .children((!cortina).then(|| {
            let label = lang.tr("Remove track", "Retirer le morceau", "Quitar el tema");
            IconButton::new(&TRASH_ICON)
                .variant(IconButtonVariant::Ghost)
                .label(label)
                .help(label)
                .disabled(current || (entry.slot.is_some() && entry.played))
                .on_press(move |app: &mut App| {
                    app.audio.broadcast.pending_removal = Some(Removal::Track(id));
                })
                .build(kit)
                .no_press_on_return()
                .key("broadcast-remove-track")
        }));
    let content = if compact {
        col().w_full().gap(2.0).child(summary).child(actions.flex_wrap().w_full())
    } else {
        row().w_full().center_y().gap(8.0).child(summary).child(actions)
    };
    let voice_slider = entry.path.as_deref().and_then(|path| {
        crate::karaoke::voice_slider(app, path, format!("broadcast-voice-{id}"), kit)
    });
    // Keep the switch in the same widget tree when the vocal slider appears.
    let content = col().w_full().gap(4.).child(content).children(voice_slider);
    let rect = Live::new([0.0; 4]);
    col()
        .key(format!("broadcast-track-{id}"))
        .reflow_motion(crate::motion::ease(0.18))
        .transition(rune::Transition::opacity())
        .transition_motion(crate::motion::ease(0.15), crate::motion::ease(0.17))
        .hit()
        .drawn_rect_into(&rect)
        .data(TrackDrop { id, rect })
        .w_full()
        .child(line(false))
        .child(
            crate::motion::lift(content, moving)
                .px(10.0)
                .py(if current { 10.0 } else { 5.0 })
                .fill(background)
                .motion(kit.motion.control)
                .border(
                    if app.commands.queue_track == Some(id) { 2.0 }
                    else if played_border.is_some() { 1.0 } else { 0.0 },
                    if app.commands.queue_track == Some(id) { kit.c.border_focus }
                    else { played_border.unwrap_or(background) },
                )
                .opacity(if moving { 0.82 } else { 1.0 })
                .children(current.then(|| {
                    el().pin(Some(0.), Some(3.), None, Some(3.)).w(3.).radius(1.5)
                        .fill(kit.c.text_accent).inert().a11y_hidden()
                        .matched("on-air-marker").matched_motion(crate::motion::ease(0.22))
                })),
        )
        .child(line(true))
}

fn removal_dialog(app: &App, removal: Removal, layers: &mut Vec<El>) {
    let kit = &app.dialog_kit();
    let lang = app.language();
    let queue = &app.audio.broadcast;
    let remove = lang.tr("Remove", "Retirer", "Quitar");
    let (title, description, confirm, disabled) = match removal {
        Removal::All => (
            lang.tr(
                "Clear broadcast list?",
                "Vider la liste de diffusion ?",
                "¿Vaciar la lista de difusión?",
            ),
            lang.tr(
                "All tracks will be removed from the list and kept in the library.",
                "Tous les morceaux seront retirés de la liste et conservés dans la bibliothèque.",
                "Se quitarán todos los temas de la lista y se conservarán en la biblioteca.",
            ).to_owned(),
            lang.tr("Clear", "Vider", "Vaciar"),
            !matches!(queue.transport, Transport::Idle) || queue.entries.is_empty(),
        ),
        Removal::Track(id) => {
            let Some(entry) = queue.entries.iter().find(|entry| entry.id == id) else {
                return;
            };
            (
                lang.tr(
                    "Remove from Broadcast?",
                    "Retirer de la diffusion ?",
                    "¿Quitar de la difusión?",
                ),
                entry.label(lang),
                remove,
                queue.current() == Some(id),
            )
        }
        Removal::Tanda(first) => {
            let Some(entries) = graph_tandas(&queue.entries).find(|group| group[0].id == first)
            else {
                return;
            };
            (
                lang.tr(
                    "Remove this tanda from Broadcast?",
                    "Retirer cette tanda de la diffusion ?",
                    "¿Quitar esta tanda de la difusión?",
                ),
                graph::tanda_title(entries, lang).0,
                remove,
                entries.iter().any(|entry| Some(entry.id) == queue.current()),
            )
        }
    };
    let close = |app: &mut App| app.audio.broadcast.pending_removal = None;
    Dialog::new("broadcast-confirm-remove", title)
        .open(true)
        .fit()
        .description(description)
        .close_label(lang.close())
        .on_close(close)
        .child(
            row()
                .padding(12.0)
                .justify_end()
                .gap(8.0)
                .child(ui::action(lang.cancel()).on_press(close).build(kit))
                .child(
                    ui::action(confirm)
                        .variant(ButtonVariant::Danger)
                        .disabled(disabled)
                        .on_press_tx(move |app: &mut App, tx| {
                            close(app);
                            edit_queue(app, Edit::Remove(removal));
                            if matches!(removal, Removal::Tanda(_))
                                && crate::motion::mode(app) != crate::motion::Mode::Off
                            {
                                tx.animated();
                            }
                        })
                        .build(kit)
                        .no_press_on_return()
                        .key("broadcast-remove-confirm"),
                ),
        )
        .build(kit, layers);
}

pub(crate) fn edit_queue(app: &mut App, edit: Edit<'_>) {
    let lang = app.language();
    let Ok((_, settings)) = &mut app.catalog else {
        return;
    };
    if !app.audio.broadcast.edit(settings, edit) {
        return;
    }
    if matches!(edit, Edit::Remove(_)) {
        let entries = &app.audio.broadcast.entries;
        if !entries.iter().any(|e| Some(e.id) == app.commands.queue_card) {
            app.commands.queue_card = None;
            app.commands.queue_track = None;
        } else if !entries.iter().any(|e| Some(e.id) == app.commands.queue_track) {
            app.commands.queue_track = None;
        }
    }
    let title = match edit {
        Edit::Remove(Removal::All) => {
            app.audio.clear_broadcast_preview();
            lang.tr("Broadcast list cleared", "Liste de diffusion vidée", "Lista de difusión vaciada")
        }
        Edit::Choose(_) => return,
        Edit::Alternative { .. } | Edit::Move { .. } | Edit::Cortina(..) => lang.tr(
            "Broadcast list updated",
            "Liste de diffusion modifiée",
            "Lista de difusión modificada",
        ),
        Edit::Remove(Removal::Track(_)) => lang.tr(
            "Track removed from Broadcast",
            "Morceau retiré de la diffusion",
            "Tema quitado de la difusión",
        ),
        Edit::Remove(Removal::Tanda(_)) => lang.tr(
            "Tanda removed from Broadcast",
            "Tanda retirée de la diffusion",
            "Tanda quitada de la difusión",
        ),
    };
    app.notify(title);
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Env, Key, KeyEvent, Mods, Runtime};
    use std::{
        fs,
        sync::{mpsc, Arc},
        time::Duration,
    };

    #[test]
    fn loading_a_library_playlist_replaces_the_broadcast_queue_after_confirmation() {
        let directory = tempfile::tempdir().unwrap();
        let db_path = directory.path().join("broadcast.sqlite");
        crate::catalog::seed_user_tracks(&db_path, &[]).unwrap();
        let (_, settings) = catalog::open(&db_path).unwrap();
        let db = &settings.db;
        let playlist: i64 = db
            .query_row(
                "INSERT INTO playlists (name) VALUES ('Bal de test') RETURNING id",
                [],
                |row| row.get(0),
            )
            .unwrap();
        db.execute(
            "INSERT INTO playlist_tracks
                 (playlist_id, position, track_id, is_cortina, broadcast_tanda_start, broadcast_played)
             VALUES (?1, 3, 1, 0, 0, 1), (?1, 1, 1, 0, 1, 0), (?1, 2, 2, 1, 0, 0)",
            [playlist],
        )
        .unwrap();
        db.execute(
            "DELETE FROM playlist_tracks WHERE playlist_id =
                 (SELECT id FROM playlists WHERE name = 'broadcast' AND is_system = 1)",
            [],
        )
        .unwrap();
        db.execute(
            "INSERT INTO playlist_tracks (playlist_id, position, track_id, is_system, broadcast_played)
             SELECT id, 1, 3, 1, 1 FROM playlists WHERE name = 'broadcast' AND is_system = 1",
            [],
        )
        .unwrap();

        let app_path = db_path.clone();
        let mut runtime = rune::App::new(ui::spec())
            .init(move || App::new(catalog::open(&app_path)))
            .headless_runtime((640.0, 600.0), Env::default());
        runtime.frame(0.0);
        let click = |runtime: &mut Runtime<App>, key: &str| {
            let (x, y) = runtime.find(key).unwrap_or_else(|| panic!("missing {key}"));
            runtime.pointer_down(x, y);
            runtime.pointer_up(x, y);
            runtime.frame(0.3);
        };
        click(&mut runtime, "t-broadcast");
        click(&mut runtime, "broadcast-load-playlist");
        click(&mut runtime, "broadcast-playlist-choice-value-trigger");
        runtime.key(KeyEvent {
            key: Key::Text("Bal de test".into()),
            mods: Mods::default(),
        });
        runtime.frame(0.3);
        let option = runtime
            .elements()
            .into_iter()
            .find_map(|el| el.key.filter(|key| key.starts_with("broadcast-playlist-choice-option-")))
            .unwrap();
        click(&mut runtime, &option);
        assert_eq!(runtime.state.audio.broadcast.entries[0].track, 3);
        click(&mut runtime, "broadcast-confirm-load-playlist");

        let queue = &runtime.state.audio.broadcast;
        assert!(queue.playlist_picker.is_none());
        assert!(matches!(queue.transport, Transport::Idle));
        let summarize = |entries: &[Entry]| {
            entries
                .iter()
                .map(|entry| (entry.track, entry.cortina, entry.played))
                .collect::<Vec<_>>()
        };
        let expected = vec![(1, false, false), (2, true, false), (1, false, false)];
        assert_eq!(summarize(&queue.entries), expected);
        assert_eq!(
            summarize(&crate::broadcast::read_entries(db).unwrap()),
            expected
        );
        assert!(
            db.query_row(
                "SELECT broadcast_tanda_start FROM playlist_tracks WHERE rowid = ?1",
                [queue.entries[0].id],
                |row| row.get::<_, bool>(0),
            )
            .unwrap()
        );
        assert_eq!(
            db.query_row(
                "SELECT count(*) FROM playlist_tracks WHERE playlist_id = ?1",
                [playlist],
                |row| row.get::<_, i64>(0),
            )
            .unwrap(),
            3,
        );
    }

    #[test]
    fn removing_a_tanda_animates_only_after_confirmation() {
        use crate::motion::Mode;
        for (count, mode) in [(1, Mode::Full), (3, Mode::Full), (11, Mode::Full),
                              (14, Mode::Full), (2, Mode::Off)] {
            let directory = tempfile::tempdir().unwrap();
            let path = directory.path().join("remove.sqlite");
            crate::catalog::seed_user_tracks(&path, &[]).unwrap();
            catalog::open(&path).unwrap().1.set_animations(mode).unwrap();
            let mut app = App::new(catalog::open(&path));
            let (_, settings) = app.catalog.as_ref().unwrap();
            let file = directory.path().join("track.flac");
            fs::write(&file, []).unwrap();
            for _ in 0..count {
                app.audio.broadcast.add_tanda(settings, &[(1, &file), (2, &file)], None).unwrap();
            }
            let first = app.audio.broadcast.entries[0].id;
            let card = format!("broadcast-tanda-{first}");
            app.active_tab = catalog::Tab::Broadcast;
            let mut rt = rune::App::new(ui::spec()).init(move || app)
                .headless_runtime((1120., 900.), Env::default());
            rt.frame(0.);
            rt.frame(0.5);
            rt.click(&format!("{card}/broadcast-remove-tanda"));
            rt.frame(0.4);
            assert!(rt.find(&card).is_some());
            rt.click("broadcast-remove-confirm");
            rt.frame(0.02);
            assert_eq!(rt.state.audio.broadcast.entries.len(), (count - 1) * 2);
            rt.frame(0.15);
            let exiting = rt.elements().iter().any(|e| e.key.as_deref() == Some(&card) && e.exiting);
            assert_eq!(exiting, mode != Mode::Off, "exit for {count} tandas in {mode:?}");
            rt.frame(0.4);
            assert!(!rt.elements().iter().any(|e| e.key.as_deref() == Some(&card)));
        }
    }

    #[test]
    fn broadcast_scroll_mounts_only_nearby_tandas() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("broadcast.sqlite");
        crate::catalog::seed_user_tracks(&path, &[]).unwrap();
        let mut app = App::new(catalog::open(&path));
        let (_, settings) = app.catalog.as_ref().unwrap();
        let queue = &mut app.audio.broadcast;
        let file = directory.path().join("track.flac");
        fs::write(&file, []).unwrap();
        queue.add(settings, 4660, &file).unwrap();
        let template = queue.entries[0].clone();
        let lang = app.language();
        let track = app.catalog.as_ref().unwrap().0.find_track(template.track).unwrap();
        let expected_title = format!("{} · {}", template.title(lang), track.singer_credit(lang));
        let expected_year = track.year.unwrap().to_string();
        let queue = &mut app.audio.broadcast;
        queue.entries = (1..=200)
            .map(|id| {
                let mut entry = template.clone();
                entry.id = id;
                entry.cortina = id % 5 == 0;
                entry
            })
            .collect();
        app.active_tab = catalog::Tab::Broadcast;
        let mut rt = rune::App::new(ui::spec())
            .init(move || app)
            .headless_runtime((1080.0, 740.0), Env::default());
        rt.frame(0.0);
        assert!(rt.find("broadcast-track-1").is_some());
        assert!(rt.elements().iter().any(|item| item.text.as_deref() == Some(expected_title.as_str())));
        assert!(rt.elements().iter().any(|item| item.text.as_deref() == Some(expected_year.as_str())));
        assert!(rt.find("broadcast-track-200").is_none());
        rt.update(|_, tx| tx.scroll_to_instant(LIST, 0.0, 100_000.0));
        for _ in 0..5 {
            rt.frame(0.1);
        }
        assert!(rt.find("broadcast-track-200").is_some());
        assert!(rt.find("broadcast-append").is_some());
        assert!(rt.find("broadcast-track-1").is_none());
    }

    #[test]
    fn broadcast_player_with_artwork_leaves_room_for_the_queue() {
        let directory = tempfile::tempdir().unwrap();
        let audio_file = directory.path().join("track.flac");
        fs::write(&audio_file, []).unwrap();

        for size in [(640.0, 480.0), (1080.0, 740.0)] {
            let path = directory.path().join(format!("broadcast-{}.sqlite", size.0));
            crate::catalog::seed_user_tracks(&path, &[]).unwrap();
            let mut app = App::new(catalog::open(&path));
            let (_, settings) = app.catalog.as_ref().unwrap();
            let queue = &mut app.audio.broadcast;
            // This track has a portrait taller than it is wide.
            queue.add(settings, 4660, &audio_file).unwrap();
            let id = queue.entries.last().unwrap().id;
            queue.transport = Transport::Playing {
                id,
                fade: None,
                paused_at: None,
            };
            app.active_tab = catalog::Tab::Broadcast;
            let mut runtime = rune::App::new(ui::spec())
                .init(move || app)
                .headless_runtime(size, Env::default());
            runtime.frame(0.0);
            for _ in 0..3 {
                runtime.update(|_, _| {});
                runtime.frame(0.3);
            }

            let ([_, artwork_top, artwork_width, artwork_height], _) =
                runtime.presented("broadcast-player-artwork").unwrap();
            let ([_, player_top, _, player_height], _) = runtime.presented(PLAYER_ROW).unwrap();
            assert!((artwork_width - PLAYER_ARTWORK_WIDTH).abs() <= 1.0);
            assert!((artwork_top - player_top).abs() <= 1.0);
            assert!((artwork_height - player_height).abs() <= 1.0);
            let ([player_x, _, player_width, _], _) = runtime.presented(PLAYER).unwrap();
            let ([controls_x, controls_y, controls_width, _], _) =
                runtime.presented(TRANSPORT_CONTROLS).unwrap();
            let ([volume_x, _, volume_width, _], _) = runtime.presented("broadcast-volume").unwrap();
            let ([eq_x, eq_y, eq_width, _], _) = runtime.presented("broadcast-eq-button").unwrap();
            assert!((controls_x - (player_x + PLAYER_HORIZONTAL_INSET)).abs() <= 1.0);
            assert!(volume_x + volume_width <= eq_x);
            let player_right = player_x + player_width - PLAYER_HORIZONTAL_INSET;
            assert!((eq_x + eq_width - player_right).abs() <= 1.0);
            if size.0 > 640.0 {
                assert!((controls_y - eq_y).abs() <= 1.0);
                assert!(controls_x + controls_width < volume_x);
            } else {
                assert!(controls_y < eq_y);
            }
            let ([_, _, _, queue_height], _) = runtime.presented(LIST).unwrap();
            assert!(player_height <= 128.0, "player height: {player_height}");
            assert!(queue_height > player_height, "queue height: {queue_height}");
            assert!(runtime.find(&format!("broadcast-track-{id}")).is_some());
        }
    }

    #[test]
    fn broadcast_estimates_only_pending_music_and_marks_each_clock_separately() {
        let directory = tempfile::tempdir().unwrap();
        let db_path = directory.path().join("timing.sqlite");
        catalog::seed_user_tracks(&db_path, &[]).unwrap();
        let (_, settings) = catalog::open(&db_path).unwrap();
        let mut queue = crate::broadcast::Broadcast::default();
        let file = directory.path().join("test.flac");
        fs::write(&file, []).unwrap();
        queue.add_tanda(&settings, &[(1, &file), (2, &file), (3, &file)], None).unwrap();
        queue.seconds[1] = 2;
        queue.entries[0].cortina = false;
        queue.entries[1].cortina = false;
        queue.entries[2].cortina = true;
        let known = |e: &Entry| (e.track == 2).then_some(Duration::from_secs(150));
        let labels = timing_labels(&queue, known, |_| true, |_| false);
        assert_eq!(labels, ("≈5:02".into(), "≈5:02".into()));
        queue.entries[0].played = true;
        let labels = timing_labels(&queue, known, |_| true, |_| false);
        assert_eq!(labels, ("≈5:02".into(), "2:30".into()));
        let labels = timing_labels(&queue, known, |_| false, |_| false);
        assert_eq!(labels, ("—".into(), "2:30".into()));
        let labels = timing_labels(&queue, |_| Some(Duration::from_secs(120)), |_| false, |_| false);
        assert_eq!(labels, ("4:02".into(), "2:00".into()));
    }

    #[test]
    fn broadcast_alternative_edits_preserve_boundaries_and_only_time_the_active_path() {
        let directory = tempfile::tempdir().unwrap();
        let db_path = directory.path().join("choices.sqlite");
        catalog::seed_user_tracks(&db_path, &[]).unwrap();
        let (_, mut settings) = catalog::open(&db_path).unwrap();
        settings.db.execute_batch("UPDATE builtin_tracks SET is_cortina=0 WHERE id BETWEEN 1 AND 5").unwrap();
        let mut queue = crate::broadcast::Broadcast::default();
        let file = directory.path().join("test.flac");
        fs::write(&file, []).unwrap();
        queue.add_tanda(&settings, &[(1, &file)], None).unwrap();
        queue.add_tanda(&settings, &[(2, &file), (3, &file)], None).unwrap();
        let [a, extra, tail] = std::array::from_fn(|i| queue.entries[i].id);
        queue.enqueue_tracks(&settings, &[(4, &file), (5, &file)], true, None, crate::broadcast::QueueTarget::Parallel(a)).unwrap();
        let b = queue.entries[1].id;
        assert_eq!(queue.next().unwrap().id, a);
        assert!(queue.edit(&mut settings, Edit::Move {
            ids: &HashSet::from([extra]), anchor: b, after: false, whole_tanda: false,
        }));
        let groups = graph_tandas(&queue.entries)
            .map(|g| g.iter().map(|e| e.track).collect::<Vec<_>>()).collect::<Vec<_>>();
        assert_eq!(groups, [vec![1], vec![2,4,5], vec![3]]);
        assert!(queue.edit(&mut settings, Edit::Choose(extra)));
        queue.seconds[1] = 0;
        let total = queue.timing(Instant::now(), |e| Some(Duration::from_secs(e.track as u64)));
        assert_eq!(total, (Some(Duration::from_secs(14)), Some(Duration::from_secs(14))));
        assert!(queue.edit(&mut settings, Edit::Remove(Removal::Track(extra))));
        assert_eq!(queue.next().unwrap().id, b);
        assert!(queue.edit(&mut settings, Edit::Remove(Removal::Tanda(b))));
        assert!(queue.entries.iter().all(|e| e.slot.is_none() && e.active));
        assert!(queue.entries.iter().map(|e| e.id).eq([a, tail]));
    }

    #[test]
    fn broadcast_parallel_cortinas_use_one_track_and_leave_the_tanda_choice_alone() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("cortinas.sqlite");
        catalog::seed_user_tracks(&path, &[3]).unwrap();
        let saved = directory.path().join("saved.flac");
        let file = directory.path().join("queue.flac");
        fs::write(&saved, []).unwrap();
        fs::write(&file, []).unwrap();
        {
            let (_, settings) = catalog::open(&path).unwrap();
            settings.db.execute(
                "UPDATE tracks SET is_local=1, is_cortina=1, file_path=?1 WHERE id=3",
                [saved.to_str().unwrap()],
            ).unwrap();
        }
        let mut app = App::new(catalog::open(&path));
        let (_, settings) = app.catalog.as_mut().unwrap();
        settings.db.execute_batch(
            "UPDATE builtin_tracks SET is_cortina=(id IN (1,2)) WHERE id BETWEEN 1 AND 5"
        ).unwrap();
        let queue = &mut app.audio.broadcast;
        for id in [1, 4, 5, 2] {
            queue.add_tanda(settings, &[(id, &file)], None).unwrap();
        }
        let [a, first, second, b] = std::array::from_fn(|i| queue.entries[i].id);
        assert!(!queue.edit(settings, Edit::Alternative { ids: &HashSet::from([first]), target: a }));
        assert!(queue.edit(settings, Edit::Alternative { ids: &HashSet::from([second]), target: first }));
        assert!(queue.edit(settings, Edit::Choose(second)));
        let mut rt = rune::App::new(ui::spec()).init(move || app)
            .headless_runtime((1260.0, 1400.0), Env::default());
        rt.frame(0.0);
        let click = |rt: &mut Runtime<App>, key: &str| {
            let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.3);
        };
        click(&mut rt, "t-broadcast");
        rt.frame(1.0);
        let ([left, top, _, height], _) = rt.presented(&format!("broadcast-track-{b}")).unwrap();
        for (x, y) in [
            rt.find(&format!("broadcast-card-{b}/broadcast-drag-cortina")).unwrap(),
            (left + 3.0, top + height / 2.0),
        ] {
            rt.pointer_move(x, y);
            rt.pointer_down(x, y);
            rt.frame(0.05);
            assert_eq!(rt.state.audio.broadcast.drag.as_ref().map(|d| d.source), Some(b));
            rt.pointer_up(x, y);
            rt.frame(0.05);
        }
        // Start in the card padding, outside both the heading and track title.
        let ([x, y, _, h], _) = rt.presented(&format!("broadcast-card-{b}")).unwrap();
        let (x, y) = (x + 4.0, y + h / 2.0);
        let ([left,top,width,height], _) = rt.presented(&format!("broadcast-card-{a}")).unwrap();
        let (dx,dy) = (left + width + 10.0, top + height / 2.0);
        rt.pointer_move(x,y);
        rt.pointer_down(x,y);
        rt.frame(0.05);
        rt.pointer_move(dx,dy);
        rt.frame(0.05);
        assert_eq!(rt.state.audio.broadcast.drag.as_ref().unwrap().alternative, Some(a));
        rt.pointer_up(dx,dy);
        rt.frame(0.3);
        rt.frame(1.0);
        click(&mut rt, &format!("broadcast-card-{a}/broadcast-add-alternative"));
        click(&mut rt, "broadcast-alternative-choice-value-trigger");
        let option = rt.elements().into_iter()
            .find_map(|el| el.key.filter(|k| k.starts_with("broadcast-alternative-choice-option-")))
            .unwrap();
        click(&mut rt, &option);
        rt.frame(1.0);
        let c = rt.state.audio.broadcast.entries.iter().find(|e| e.track == 3).unwrap().id;
        click(&mut rt, &format!("broadcast-card-{c}/broadcast-choose"));
        assert!(rt.find(&format!("broadcast-card-{c}/broadcast-scheduled")).is_some());
        let mut reopened = App::new(catalog::open(&path));
        let (_, settings) = reopened.catalog.as_mut().unwrap();
        let queue = &mut reopened.audio.broadcast;
        assert!(queue.entries.iter().filter(|e| e.active).map(|e| e.id).eq([c, second]));
        queue.transport = Transport::Preparing(c);
        assert!(!queue.edit(settings, Edit::Choose(b)));
        assert_eq!(queue.next().unwrap().id, second);
        assert!(queue.edit(settings, Edit::Choose(first)));
        assert_eq!(queue.next().unwrap().id, first);
        queue.transport = Transport::Idle;
        assert!(queue.edit(settings, Edit::Remove(Removal::Track(c))));
        assert_eq!(queue.next().unwrap().id, a);
        assert!(queue.edit(settings, Edit::Remove(Removal::Track(b))));
        assert!(queue.entries[0].slot.is_none());
    }

    #[test]
    fn broadcast_inserts_saved_tandas_and_cortinas_in_place_and_at_the_end() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("insert.sqlite");
        catalog::seed_user_tracks(&path, &[3, 4]).unwrap();
        let file = directory.path().join("saved.flac");
        fs::write(&file, []).unwrap();
        let cortina = directory.path().join("cortina.flac");
        fs::write(&cortina, []).unwrap();
        {
            let (_, settings) = catalog::open(&path).unwrap();
            settings.db.execute(
                "UPDATE tracks SET is_local=1, is_cortina=1, file_path=?1 WHERE id=4",
                [cortina.to_str().unwrap()],
            ).unwrap();
            settings.db.execute(
                "UPDATE tracks SET is_local=1, is_cortina=0, file_path=?1 WHERE id=3",
                [file.to_str().unwrap()],
            ).unwrap();
            settings.db.execute_batch(
                "UPDATE builtin_tracks SET is_cortina = (id = 6) WHERE id BETWEEN 1 AND 6;
                 BEGIN;
                 INSERT INTO tandas (id, title, musical_type_id) VALUES (41, 'Insertion', 1);
                 INSERT INTO tandas (id, title, musical_type_id) VALUES (42, 'Autre', 1);
                 INSERT INTO tanda_tracks (tanda_id, position, track_id) VALUES (41, 1, 3);
                 INSERT INTO tanda_tracks (tanda_id, position, track_id) VALUES (42, 1, 3);
                 COMMIT;"
            ).unwrap();
        }
        let mut app = App::new(catalog::open(&path));
        let (_, settings) = app.catalog.as_ref().unwrap();
        app.audio.broadcast.add_tracks(settings, &[(6, &file), (1, &file), (2, &file)]).unwrap();
        let head = app.audio.broadcast.entries[1].id;
        let mut rt = rune::App::new(ui::spec())
            .init(move || app)
            .headless_runtime((1260.0, 1800.0), Env::default());
        rt.frame(0.0);
        rt.click("t-broadcast");
        rt.frame(1.0);
        for key in [format!("broadcast-before-{head}"), "broadcast-append".into()] {
            let ([x, _, width, _], _) = rt.presented("broadcast-graph").unwrap();
            let ([left, _, w, _], _) = rt.presented(&key).unwrap();
            assert!((left + w / 2.0 - x - width / 2.0).abs() <= 1.0);
            rt.click(&key);
            rt.frame(0.3);
            assert!(rt.find("broadcast-add-cortina").is_some());
            rt.click("broadcast-add-tanda");
            rt.frame(0.3);
            assert!(rt.find("tanda-add-choice-41").is_some());
            assert!(rt.find("tanda-add-choice-42").is_some());
            rt.key(KeyEvent { key: Key::Text("Insertion".into()), mods: Mods::default() });
            rt.frame(0.3);
            assert!(rt.find("tanda-add-choice-42").is_none());
            rt.click("tanda-add-choice-41");
            rt.frame(0.3);
            rt.click("tanda-add-submit");
            rt.frame(1.0);
        }
        let groups = crate::broadcast::graph_groups(&rt.state.audio.broadcast.entries)
            .map(|g| g.iter().map(|e| e.track).collect::<Vec<_>>()).collect::<Vec<_>>();
        assert_eq!(groups, [vec![6], vec![3], vec![1, 2], vec![3]]);
        for key in [format!("broadcast-before-{head}"), "broadcast-append".into()] {
            rt.click(&key);
            rt.frame(0.3);
            rt.click("broadcast-add-cortina");
            rt.frame(0.3);
            rt.click("broadcast-alternative-choice-value-trigger");
            rt.frame(0.3);
            let option = rt.elements().into_iter()
                .find_map(|el| el.key.filter(|k| k.starts_with("broadcast-alternative-choice-option-")))
                .unwrap();
            rt.click(&option);
            rt.frame(1.0);
        }
        let entries = &rt.state.audio.broadcast.entries;
        assert_eq!(entries.iter().map(|e| e.track).collect::<Vec<_>>(), [6, 3, 4, 1, 2, 3, 4]);
        assert!(entries[2].cortina && entries[6].cortina);
        assert!(entries.iter().all(|e| e.slot.is_none()));
    }

    #[test]
    fn broadcast_alternatives_follow_the_live_choice_and_rejoin_the_cortina() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("alternatives.sqlite");
        catalog::seed_user_tracks(&path, &[3]).unwrap();
        let saved = directory.path().join("saved.flac");
        fs::write(&saved, []).unwrap();
        {
            let (_, settings) = catalog::open(&path).unwrap();
            settings.db.execute(
                "UPDATE tracks SET is_local=1, is_cortina=0, file_path=?1 WHERE id=3",
                [saved.to_str().unwrap()],
            ).unwrap();
            settings.db.execute_batch(
                "BEGIN;
                 INSERT INTO tandas (id, title, musical_type_id) VALUES (41, 'Tanda C', 1);
                 INSERT INTO tanda_tracks (tanda_id, position, track_id) VALUES (41, 1, 3);
                 COMMIT;"
            ).unwrap();
        }
        let mut app = App::new(catalog::open(&path));
        let (_, settings) = app.catalog.as_mut().unwrap();
        settings.db.execute_batch(
            "UPDATE builtin_tracks SET is_cortina = (id = 6) WHERE id BETWEEN 1 AND 6;"
        ).unwrap();
        let file = directory.path().join("test.flac");
        fs::write(&file, []).unwrap();
        let queue = &mut app.audio.broadcast;
        for id in [6, 1, 6, 2, 4] {
            queue.add_tanda(settings, &[(id, &file)], None).unwrap();
        }
        let [intro, a, end, b, d] = std::array::from_fn(|i| queue.entries[i].id);
        let mut rt = rune::App::new(ui::spec())
            .init(move || app)
            .headless_runtime((1260.0, 1800.0), Env::default());
        rt.frame(0.0);
        let click = |rt: &mut Runtime<App>, key: &str| {
            let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.3);
        };
        click(&mut rt, "t-broadcast");
        let add = format!("broadcast-tanda-{a}/broadcast-add-alternative");
        {
            rt.frame(1.0);
            let (x,y) = rt.find(&format!("broadcast-tanda-{b}/broadcast-drag-tanda")).unwrap();
            let ([left, top, width, height], _) = rt.presented(&format!("broadcast-tanda-{a}")).unwrap();
            let (dx, dy) = (left + width + 12.0, top + height / 2.0);
            rt.pointer_move(x,y);
            rt.pointer_down(x,y);
            rt.frame(0.05);
            assert!(rt.find("broadcast-parallel-drop").is_some());
            rt.pointer_move(dx,dy);
            rt.frame(0.05);
            assert_eq!(rt.state.audio.broadcast.drag.as_ref().unwrap().alternative, Some(a));
            rt.pointer_up(dx,dy);
            rt.frame(0.3);
        }
        rt.frame(1.0);
        click(&mut rt, &add);
        rt.key(KeyEvent { key: Key::Text("Tanda C".into()), mods: Mods::default() });
        rt.frame(0.3);
        click(&mut rt, "tanda-add-choice-41");
        click(&mut rt, "tanda-add-submit");
        let c = rt.state.audio.broadcast.entries.iter().find(|e| e.track == 3).unwrap().id;
        assert!(rt.find(&add).is_none());
        rt.frame(1.0);
        let cards = [a,b,c].map(|id| rt.presented(&format!("broadcast-tanda-{id}")).unwrap().0);
        for (id, [left, _, width, _]) in [a, b, c].into_iter().zip(cards) {
            let ([x, _, w, _], _) = rt.presented(&format!("broadcast-tanda-{id}/broadcast-collapse-tanda")).unwrap();
            assert!((left + width - x - w).abs() <= 16.0);
        }
        for pair in cards.windows(2) {
            assert!((pair[0][1] - pair[1][1]).abs() < 1.0);
            assert!(pair[0][0] + pair[0][2] <= pair[1][0] + 1.0, "{cards:?}");
        }
        assert!(rt.find(&format!("broadcast-tanda-{a}/broadcast-scheduled")).is_some());
        click(&mut rt, &format!("broadcast-tanda-{b}/broadcast-choose"));
        assert!(rt.find(&format!("broadcast-tanda-{b}/broadcast-scheduled")).is_some());
        assert!(rt.find(&format!("broadcast-tanda-{a}/broadcast-choose")).is_some());
        for (head, expanded) in [(c, false), (b, true)] {
            rt.frame(1.0);
            click(&mut rt, &format!("broadcast-tanda-{head}/broadcast-collapse-tanda"));
            for id in [a, b, c] {
                assert_eq!(rt.find(&format!("broadcast-tanda-{id}/broadcast-track-{id}")).is_some(), expanded);
            }
            assert!(rt.find(&format!("broadcast-tanda-{d}/broadcast-track-{d}")).is_some());
        }
        let mut reopened = App::new(catalog::open(&path));
        let (_, settings) = reopened.catalog.as_mut().unwrap();
        let queue = &mut reopened.audio.broadcast;
        assert!(queue.entries.iter().filter(|e| e.active).map(|e| e.id).eq([intro,b,end,d]));
        assert!(!queue.edit(settings, Edit::Alternative { ids: &HashSet::from([d]), target: a }));
        queue.transport = Transport::Preparing(intro);
        assert_eq!(queue.next().unwrap().id, b);
        assert!(queue.edit(settings, Edit::Choose(c)));
        assert_eq!(queue.next().unwrap().id, c);
        settings.db.execute("UPDATE playlist_tracks SET broadcast_played=1 WHERE rowid=?1", [intro]).unwrap();
        queue.refresh(settings);
        queue.transport = Transport::Preparing(c);
        assert!(!queue.edit(settings, Edit::Choose(a)));
        assert_eq!(queue.previous(), Some(intro));
        assert_eq!(queue.next().unwrap().id, end);
        assert!(queue.edit(settings, Edit::Move {
            ids: &HashSet::from([a]), anchor: d, after: true, whole_tanda: true,
        }));
        assert!(queue.entries.iter().filter(|e| e.active).map(|e| e.id).eq([intro,c,end,d,a]));
    }

    #[test]
    fn graph_groups_moves_and_saves_tandas_from_the_broadcast_queue() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("graph.sqlite");
        crate::catalog::seed_user_tracks(&path, &[]).unwrap();
        let mut app = App::new(catalog::open(&path));
        let (_, settings) = app.catalog.as_mut().unwrap();
        settings.set_language(crate::i18n::Language::French).unwrap();
        settings.db.execute_batch(
            "INSERT INTO orchestras (id, name) VALUES (9000, 'D’Arienzo'), (9001, 'Biagi');
             INSERT INTO track_orchestras (track_id, orchestra_id) VALUES (1, 9000), (2, 9000), (3, 9001);
             UPDATE builtin_tracks SET is_cortina = (id = 6) WHERE id BETWEEN 1 AND 7;
             UPDATE builtin_tracks SET musical_type_id = 1, primary_orchestra_id = 9000 WHERE id = 1;
             UPDATE builtin_tracks SET musical_type_id = 2, primary_orchestra_id = 9000 WHERE id = 2;
             UPDATE builtin_tracks SET musical_type_id = 2, primary_orchestra_id = 9001 WHERE id = 3;",
        ).unwrap();
        let source = [6, 1, 1, 2, 3, 3, 6, 6, 4, 5, 6, 7, 6];
        for track in source {
            let file = directory.path().join(format!("{track}.flac"));
            fs::write(&file, []).unwrap();
            app.audio.broadcast.add(settings, track, &file).unwrap();
        }
        let ids: Vec<_> = app.audio.broadcast.entries.iter().map(|entry| entry.id).collect();
        let first = format!("broadcast-tanda-{}", ids[1]);
        let second = format!("broadcast-tanda-{}", ids[8]);
        let baseline = tanda_count(&app);
        let mut rt = rune::App::new(ui::spec())
            .init(move || app)
            .headless_runtime((1050.0, 1800.0), Env::default());
        rt.frame(0.0);
        let click = |rt: &mut Runtime<App>, key: &str| {
            rt.click(key);
            rt.frame(0.3);
        };
        click(&mut rt, "t-broadcast");
        let ([_, top, _, height], _) = rt.presented("broadcast-tab-content").unwrap();
        let ([sidebar_x, sidebar_top, _, sidebar_height], _) =
            rt.presented("broadcast-sidebar").unwrap();
        let ([player_x, player_top, player_width, _], _) = rt.presented(PLAYER).unwrap();
        assert!((sidebar_top - player_top).abs() <= 1.0);
        assert!((sidebar_height - (height - 32.0)).abs() <= 1.0);
        assert!((sidebar_top - top - 16.0).abs() <= 1.0);
        assert!(player_x + player_width < sidebar_x);
        assert!(rt.find("broadcast-graph-view").is_none());
        let opening_cortina = format!("broadcast-card-{}", ids[0]);
        click(&mut rt, &format!("{opening_cortina}/broadcast-cortina-down"));
        assert_eq!(rt.state.audio.broadcast.entries[5].id, ids[0]);
        click(&mut rt, &format!("{opening_cortina}/broadcast-cortina-up"));
        assert!(rt.state.audio.broadcast.entries.iter().map(|entry| entry.id).eq(ids.iter().copied()));
        assert!(rt.find(&first).is_some());
        assert!(rt.find(&second).is_some());
        click(&mut rt, &format!("{first}/broadcast-tanda-down"));
        assert_eq!(rt.state.audio.broadcast.entries[1].id, ids[6]);
        click(&mut rt, &format!("{first}/broadcast-tanda-up"));
        assert!(rt.state.audio.broadcast.entries.iter().map(|entry| entry.id).eq(ids.iter().copied()));
        let ([tanda_x, _, tanda_width, _], _) = rt.presented(&first).unwrap();
        let cortina = format!("broadcast-card-{}", ids[6]);
        let ([cortina_x, _, cortina_width, _], _) = rt.presented(&cortina).unwrap();
        let ([graph_x, _, graph_width, _], _) = rt.presented("broadcast-graph").unwrap();
        assert!((cortina_width - graph_width * 0.8).abs() <= 1.0);
        assert!((cortina_x - graph_x - (graph_width - cortina_width) / 2.0).abs() <= 1.0);
        assert_eq!((tanda_x, tanda_width), (cortina_x, cortina_width));
        for index in [0, 6, 7, 10, 12] {
            let card = format!("broadcast-card-{}", ids[index]);
            assert!(rt.find(&card).is_some(), "missing {card}");
            assert!(rt.find(&format!("{card}/broadcast-save-tanda")).is_none());
        }
        let solo = format!("broadcast-tanda-{}", ids[11]);
        assert!(rt.find(&format!("{solo}/broadcast-save-tanda")).is_some());
        assert!(rt.find(&format!("{solo}/broadcast-collapse-tanda")).is_some());
        assert_eq!(tanda_count(&rt.state), baseline);

        let collapse = format!("{first}/broadcast-collapse-tanda");
        let first_track = format!("{first}/broadcast-track-{}", ids[1]);
        assert!(rt.find(&first_track).is_some());
        click(&mut rt, &collapse);
        assert!(rt.find(&first_track).is_none());
        // Let the cards finish moving before measuring the drop target.
        rt.frame(1.0);
        let (x, y) = rt.find(&format!("{first}/broadcast-drag-tanda")).unwrap();
        let (target_x, target_y) = rt.find(&cortina).unwrap();
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_move(target_x, target_y + 12.0);
        rt.frame(0.05);
        assert_eq!(rt.state.audio.broadcast.drag.as_ref().unwrap().target, Some((ids[6], true)));
        assert!(rt.presented("tanda-drag-preview").is_some());
        assert!(rt.presented("drag-card-right").is_none());
        rt.pointer_up(target_x, target_y + 12.0);
        rt.frame(0.3);
        let order = [0, 6, 1, 2, 3, 4, 5, 7, 8, 9, 10, 11, 12];
        assert!(rt.state.audio.broadcast.entries.iter().map(|entry| entry.id)
            .eq(order.map(|index| ids[index])));
        for (target, anchor, after, heads) in [
            (&second, ids[9], true, [ids[8], ids[1], ids[11]]),
            (&second, ids[8], false, [ids[1], ids[8], ids[11]]),
            (&cortina, ids[6], true, [ids[1], ids[8], ids[11]]),
        ] {
            rt.frame(1.0);
            let (x, y) = rt.find(&format!("{first}/broadcast-drag-tanda")).unwrap();
            let ([left, top, width, height], _) = rt.presented(target).unwrap();
            let target_x = left + width * 0.5;
            let target_y = top + height * if after { 0.75 } else { 0.25 };
            rt.pointer_move(x, y);
            rt.pointer_down(x, y);
            rt.pointer_move(target_x, target_y);
            rt.frame(0.05);
            assert_eq!(
                rt.state.audio.broadcast.drag.as_ref().unwrap().target,
                Some((anchor, after))
            );
            rt.pointer_up(target_x, target_y);
            rt.frame(0.3);
            assert!(rt.find(&first).is_some());
            assert!(rt.find(&second).is_some());
            let reopened = App::new(catalog::open(&path));
            let groups: Vec<_> = graph_tandas(&reopened.audio.broadcast.entries).collect();
            assert!(groups.iter().map(|group| group[0].id).eq(heads));
            for (head, len) in [(ids[1], 5), (ids[8], 2)] {
                assert_eq!(
                    groups.iter().find(|group| group[0].id == head).unwrap().len(),
                    len
                );
            }
        }
        click(&mut rt, &collapse);
        assert!(rt.find(&first_track).is_some());
        assert!(rt.find(&format!("{first_track}/track-audio-settings-button")).is_none());

        let last_track = format!("{second}/broadcast-track-{}", ids[9]);
        let second_track = format!("{second}/broadcast-track-{}", ids[8]);
        rt.frame(1.0);
        let (x, y) = rt.find(&format!("{last_track}/broadcast-drag-track")).unwrap();
        let (target_x, _) = rt.find(&format!("{second_track}/broadcast-drag-track")).unwrap();
        let ([_, top, _, height], _) = rt.presented(&second_track).unwrap();
        let target_y = top + height * 0.3;
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_move(target_x, target_y);
        rt.frame(0.05);
        assert_eq!(
            rt.state.audio.broadcast.drag.as_ref().unwrap().target,
            Some((ids[8], false))
        );
        rt.pointer_up(target_x, target_y);
        rt.frame(0.3);
        assert_eq!(rt.state.audio.broadcast.entries[8].id, ids[9]);
        assert_eq!(rt.state.audio.broadcast.entries[9].id, ids[8]);
        let reordered_tanda = graph_tandas(&rt.state.audio.broadcast.entries)
            .find(|group| group[0].id == ids[9])
            .unwrap();
        assert!(reordered_tanda.iter().map(|entry| entry.id).eq([ids[9], ids[8]]));

        click(&mut rt, &format!("{first}/broadcast-save-tanda"));
        assert!(rt.find("tanda-name").is_some());
        let ([_, _, width, height], _) = rt.presented("music-create-tanda-dialog").unwrap();
        assert!((width - 600.0).abs() <= 1.0);
        assert!(height > 500.0, "dialog height: {height}");
        assert_eq!(tanda_count(&rt.state), baseline);
        rt.set_viewport((640.0, 480.0), 1.0);
        rt.frame(0.3);
        click(&mut rt, "tanda-create");
        assert_eq!(tanda_count(&rt.state), baseline + 1);
        rt.set_viewport((1050.0, 1800.0), 1.0);
        rt.frame(0.3);
        let (_, settings) = rt.state.catalog.as_ref().unwrap();
        let (title, orchestra, musical_type): (String, i64, i64) = settings.db.query_row(
            "SELECT title, primary_orchestra_id, musical_type_id FROM tandas ORDER BY id DESC LIMIT 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        ).unwrap();
        assert_eq!((title.as_str(), orchestra, musical_type), ("Valses et tango, D’Arienzo et Biagi", 9000, 2));
        let saved_paths = settings.db.prepare(
            "SELECT t.file_path FROM tanda_tracks tt JOIN tracks t ON t.id = tt.track_id
             WHERE tt.tanda_id = (SELECT max(id) FROM tandas) ORDER BY tt.position",
        ).unwrap().query_map([], |row| row.get::<_, String>(0)).unwrap()
            .collect::<Result<Vec<_>, _>>().unwrap();
        assert!(saved_paths.iter().map(|path| {
            std::path::Path::new(path).file_stem().unwrap().to_str().unwrap()
        }).eq(["1", "1", "2", "3", "3"]));

        assert!(rt.find("broadcast-save-all-tandas").is_none());

        click(
            &mut rt,
            &format!("broadcast-track-{}/broadcast-cortina-toggle", ids[12]),
        );
        assert!(!rt.state.audio.broadcast.entries.last().unwrap().cortina);
        let final_tanda = format!("broadcast-tanda-{}", ids[11]);
        for id in &ids[11..] {
            assert!(rt.find(&format!("{final_tanda}/broadcast-track-{id}")).is_some());
        }
        click(&mut rt, &format!("{final_tanda}/broadcast-collapse-tanda"));
        click(&mut rt, &format!("{final_tanda}/broadcast-save-tanda"));
        click(&mut rt, "tanda-create");
        assert_eq!(tanda_count(&rt.state), baseline + 2);

        click(&mut rt, &format!("{final_tanda}/broadcast-remove-tanda"));
        assert!(rt.state.audio.broadcast.pending_removal == Some(Removal::Tanda(ids[11])));
        click(&mut rt, "broadcast-remove-confirm");
        assert!(rt.find(&final_tanda).is_none());
        assert_eq!(
            rt.state.audio.broadcast.entries.iter().map(|entry| entry.id).collect::<HashSet<_>>(),
            ids[..11].iter().copied().collect(),
        );
        assert_eq!(tanda_count(&rt.state), baseline + 2);
        let reopened = App::new(catalog::open(&path));
        assert_eq!(reopened.audio.broadcast.entries.len(), 11);

        let (_, settings) = rt.state.catalog.as_mut().unwrap();
        let queue = &mut rt.state.audio.broadcast;
        queue.edit(
            settings,
            Edit::Move {
                ids: &ids[1..6].iter().copied().collect(),
                anchor: ids[8],
                after: true,
                whole_tanda: true,
            },
        );
        queue.edit(settings, Edit::Remove(Removal::Track(ids[1])));
        let groups: Vec<_> = graph_tandas(&queue.entries)
            .map(|group| group.iter().map(|entry| entry.id).collect::<Vec<_>>())
            .collect();
        assert_eq!(groups, [vec![ids[9], ids[8]], ids[2..6].to_vec()]);

        let opening_cortina = format!("broadcast-card-{}", ids[0]);
        click(&mut rt, &format!("{opening_cortina}/broadcast-remove-cortina"));
        assert!(rt.state.audio.broadcast.pending_removal == Some(Removal::Track(ids[0])));
        click(&mut rt, "broadcast-remove-confirm");
        assert!(rt.find(&opening_cortina).is_none());
        assert!(rt.find(&cortina).is_some());

        let (_, settings) = rt.state.catalog.as_ref().unwrap();
        settings
            .db
            .execute(
                "UPDATE playlist_tracks SET broadcast_played = 1, is_last_track_played = 1
                 WHERE rowid = ?1",
                [ids[9]],
            )
            .unwrap();
        let queue = &mut rt.state.audio.broadcast;
        queue.refresh(settings);
        queue.transport = Transport::PausedGap(Duration::from_secs(2));
        assert!(queue.entries.iter().any(|entry| entry.id == ids[9] && entry.played));
        let order: Vec<_> = queue.entries.iter().map(|entry| entry.id).collect();
        click(&mut rt, "broadcast-reset-playback");
        let queue = &rt.state.audio.broadcast;
        assert!(matches!(queue.transport, Transport::Idle));
        assert_eq!(queue.next().unwrap().id, order[0]);
        let reopened = App::new(catalog::open(&path));
        for queue in [queue, &reopened.audio.broadcast] {
            assert!(queue.entries.iter().map(|entry| entry.id).eq(order.iter().copied()));
            assert!(queue.entries.iter().all(|entry| !entry.played));
        }
        let (_, settings) = reopened.catalog.as_ref().unwrap();
        let was_last_played: bool = settings
            .db
            .query_row(
                "SELECT is_last_track_played FROM playlist_tracks WHERE rowid = ?1",
                [ids[9]],
                |row| row.get(0),
            )
            .unwrap();
        assert!(!was_last_played);
        click(&mut rt, "broadcast-clear-list");
        assert_eq!(rt.state.audio.broadcast.entries.len(), order.len());
        click(&mut rt, "broadcast-remove-confirm");
        assert!(rt.state.audio.broadcast.entries.is_empty());
        assert!(App::new(catalog::open(&path)).audio.broadcast.entries.is_empty());
        assert_eq!(tanda_count(&rt.state), baseline + 2);
    }

    fn tanda_count(app: &App) -> i64 {
        let (_, settings) = app.catalog.as_ref().unwrap();
        settings.db.query_row("SELECT count(*) FROM tandas", [], |row| row.get(0)).unwrap()
    }

    #[test]
    fn broadcast_moves_selected_occurrences_together_without_moving_the_playing_track() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("broadcast.sqlite");
        crate::catalog::seed_user_tracks(&path, &[]).unwrap();
        let audio_file = directory.path().join("track.flac");
        fs::write(&audio_file, []).unwrap();
        let mut app = App::new(catalog::open(&path));
        let (_, settings) = app.catalog.as_ref().unwrap();
        let queue = &mut app.audio.broadcast;
        for track in [1, 2, 2, 1, 2] {
            queue
                .add(settings, track, &audio_file)
                .unwrap();
        }
        let entries: Vec<_> = queue.entries.iter().map(|entry| entry.id).collect();
        let [a, b, current, d, e] = entries[..] else {
            panic!("expected five entries");
        };
        queue.transport = Transport::Playing {
            id: current,
            fade: None,
            paused_at: None,
        };
        let mut rt = rune::App::new(ui::spec())
            .init(move || app)
            .headless_runtime((960.0, 900.0), Env::default());
        rt.frame(0.0);
        let click = |rt: &mut Runtime<App>, key: &str| {
            let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.3);
        };
        click(&mut rt, "t-broadcast");
        for id in [d, current, a] {
            click(
                &mut rt,
                &format!("broadcast-track-{id}/broadcast-select-track"),
            );
        }
        assert_eq!(rt.state.audio.broadcast.selected, HashSet::from([a, d]));

        let (x, y) = rt
            .find(&format!("broadcast-track-{d}/broadcast-drag-track"))
            .unwrap();
        let (_, current_y) = rt.find(&format!("broadcast-track-{current}")).unwrap();
        let (_, anchor_y) = rt.find(&format!("broadcast-track-{e}")).unwrap();
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_move(x, current_y);
        rt.frame(0.05);
        assert!(rt.presented("drag-card-left").is_some());
        assert!(rt.presented("drag-card-right").is_some());
        assert_eq!(rt.state.audio.broadcast.drag.as_ref().unwrap().target, None);
        rt.pointer_move(x, anchor_y + 5.0);
        rt.frame(0.05);
        assert_eq!(
            rt.state.audio.broadcast.drag.as_ref().unwrap().target,
            Some((e, true))
        );
        rt.pointer_up(x, anchor_y + 5.0);
        rt.frame(0.3);

        let queue = &rt.state.audio.broadcast;
        assert_eq!(queue.current(), Some(current));
        assert_eq!(queue.selected, HashSet::from([a, d]));
        let order = [b, e, current, a, d];
        assert!(queue.entries.iter().map(|entry| entry.id).eq(order));
        let mut reopened = App::new(catalog::open(&path));
        let (_, settings) = reopened.catalog.as_mut().unwrap();
        let queue = &mut reopened.audio.broadcast;
        assert!(queue.entries.iter().map(|entry| entry.id).eq(order));
        queue.transport = Transport::Playing {
            id: current,
            fade: None,
            paused_at: None,
        };
        queue.edit(
            settings,
            Edit::Move {
                ids: &HashSet::from([a, current]),
                anchor: b,
                after: false,
                whole_tanda: false,
            },
        );
        assert!(queue.entries.iter().map(|entry| entry.id).eq(order));
    }

    #[test]
    fn broadcast_previous_requeues_played_tracks_after_the_restarted_track() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("broadcast.sqlite");
        crate::catalog::seed_user_tracks(&path, &[]).unwrap();
        let audio_file = directory.path().join("track.wav");
        fs::write(&audio_file, include_bytes!("test_audio/tone.wav")).unwrap();
        let mut app = App::new(catalog::open(&path));
        let (_, settings) = app.catalog.as_ref().unwrap();
        let queue = &mut app.audio.broadcast;
        queue.trim_silence = true;
        for track in [1, 2, 1, 2, 1] {
            queue.add(settings, track, &audio_file).unwrap();
        }
        let ids: Vec<_> = queue.entries.iter().map(|entry| entry.id).collect();
        for &id in &ids[..4] {
            settings
                .db
                .execute(
                    "UPDATE playlist_tracks SET broadcast_played = 1 WHERE rowid = ?1",
                    [id],
                )
                .unwrap();
        }
        queue.refresh(settings);
        queue.transport = Transport::Preparing(ids[4]);
        let mut runtime = rune::App::new(ui::spec())
            .init(move || app)
            .headless_runtime((960.0, 900.0), Env::default());

        runtime.update(|app, tx| {
            let (_, settings) = app.catalog.as_ref().unwrap();
            let queue = &mut app.audio.broadcast;
            queue.play_previous(settings, tx);
            assert_eq!(queue.current(), Some(ids[3]));
            queue.play_previous(settings, tx);
            assert_eq!(queue.current(), Some(ids[2]));
            assert_eq!(queue.next().unwrap().id, ids[3]);
            let expected = [true, true, true, false, false];
            assert!(queue.entries.iter().map(|entry| entry.played).eq(expected));
            let saved = crate::broadcast::read_entries(&settings.db).unwrap();
            assert!(saved.iter().map(|entry| entry.played).eq(expected));
        });
    }

    #[test]
    fn past_sets_match_numbered_titles_with_typos_and_version_suffixes() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("milonga.m3u8");
        fs::write(
            &path,
            "#EXTM3U\n\
             15- el amanecer - instrumental.mp3\n\
             #EXTINF:42,13 - El Amancer\nmissing.mp3\n\
             15 - El Abandono.mp3\n\
             9 de julio.mp3\n",
        )
        .unwrap();
        let set = playlist_import::read_past_set(
            &path,
            crate::i18n::Language::English,
            &PastOrchestras::default(),
        )
        .unwrap();
        assert_eq!(set.tracks[0].title, "el amanecer - instrumental");
        assert_eq!(set.tracks[1].title, "El Amancer");
        assert_eq!(set.tracks[3].title, "9 de julio");
        assert!(set.tracks.iter().all(|track| track.artist.is_none()));
        for (title, past) in [
            ("13 - El Amancer", &set.tracks[0]),
            ("15- el amanecer - instrumental", &set.tracks[1]),
        ] {
            let key = TitleKey::new(title);
            let past_key = TitleKey::new(&past.title);
            assert!(key.similar(&past_key));
            assert!(!key.same_title(&past_key));
            assert!(!key.similar(&TitleKey::new(&set.tracks[2].title)));
        }
    }

    #[test]
    fn past_sets_match_virtual_dj_titles_from_metadata() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("virtual-dj.m3u");
        fs::write(
            &path,
            "\u{feff}#EXTVDJ:<artist>Orquesta Típica Francisco Canaro</artist><title>Mimosa</title><remix>27-11-1929</remix>\n\
             CANARO - Mimosa (27-11-1929).flac\n\
             #EXTVDJ:<artist>Roberto Firpo</artist><title>El Amanecer</title>\n\
             13 El Amanecer.mp3\n\
             #EXTVDJ:<artist>Pugliese - Instrumental</artist><title>Gallo ciego</title>\n\
             Gallo ciego 4172_TT_a.flac\n\
             #EXTINF:42,Orquesta desconocida - El vals\n\
             missing.mp3\n",
        )
        .unwrap();
        let orchestras = PastOrchestras::new([(1, "Francisco Canaro"), (2, "Roberto Firpo")]);
        let set = playlist_import::read_past_set(&path, crate::i18n::Language::English, &orchestras)
            .unwrap();
        for (queued, title, artist) in [
            (
                "Mimosa - Francisco Canaro - (1929)",
                "Mimosa",
                "Orquesta Típica Francisco Canaro",
            ),
            ("15-El Amanecer-Instrumental", "El Amanecer", "Roberto Firpo"),
            ("Gallo Ciego - 1937", "Gallo ciego", "Pugliese - Instrumental"),
        ] {
            let key = TitleKey::new(queued);
            let matches: Vec<_> = set
                .tracks
                .iter()
                .filter(|track| key.similar(&TitleKey::new(&track.title)))
                .map(|track| (track.title.as_str(), track.artist.as_deref()))
                .collect();
            assert_eq!(matches, [(title, Some(artist))], "{queued}");
        }
        assert_eq!(set.tracks[0].orchestra_id, Some(1));
        assert_eq!(set.tracks[3].title, "El vals");
    }

    #[test]
    fn broadcast_queue_persists_but_past_sets_only_mark_matches_in_the_session() {
        let directory = tempfile::tempdir().unwrap();
        let db_path = directory.path().join("broadcast.sqlite");
        crate::catalog::seed_user_tracks(&db_path, &[1]).unwrap();
        let local_file = directory.path().join("recording.flac");
        fs::write(&local_file, []).unwrap();
        let (_, mut settings) = catalog::open(&db_path).unwrap();
        settings.set_show_track_colors(true).unwrap();
        let db = &settings.db;
        db.execute(
            "UPDATE tracks SET is_local = 1, title = 'Café du bal', file_path = ?1,
                    rating = 4, comments = 'Broadcast cortina comment'
             WHERE id = 1",
            [local_file.to_str().unwrap()],
        ).unwrap();
        let app_path = db_path.clone();
        let mut runtime = rune::App::new(ui::spec())
            .init(move || App::new(catalog::open(&app_path)))
            .headless_runtime((640.0, 600.0), Env::default());
        runtime.frame(0.0);
        let click = |runtime: &mut Runtime<App>, key: &str| {
            let (x, y) = runtime.find(key).unwrap_or_else(|| panic!("missing {key}"));
            runtime.pointer_down(x, y);
            runtime.pointer_up(x, y);
            runtime.frame(0.3);
        };
        click(&mut runtime, "t-music");
        click(&mut runtime, "music-track-0-0/broadcast_output");
        click(&mut runtime, "music-track-0-0/broadcast_output");
        assert!(runtime.find("broadcast-duplicate-warning").is_some());
        click(&mut runtime, "t-broadcast");
        let queue = &runtime.state.audio.broadcast;
        assert_eq!(queue.entries.len(), 2);
        let (a, b) = (queue.entries[0].id, queue.entries[1].id);
        let row_a = format!("broadcast-track-{a}");
        assert!(queue.entries.iter().all(|entry| entry.speed == 100));
        let track_background = runtime.state.palette().track_background(
            Role::for_musical_type(&queue.entries[0].musical_type),
            runtime.state.kit.dark,
        );
        let played_background = runtime.state.broadcast_colors.played;
        let row_uses_color = |runtime: &Runtime<App>, background, border| {
            runtime.elements().iter().any(|element| {
                element.path.contains(&format!("/{row_a}/"))
                    && element.fill == background
                    && element.border_color == border
            })
        };
        assert!(row_uses_color(&runtime, track_background, None));
        runtime.update(|app, _| app.audio.broadcast.entries[0].played = true);
        runtime.frame(0.3);
        assert!(row_uses_color(
            &runtime,
            played_background,
            Some(readable_tint(track_background, played_background)),
        ));
        runtime.update(|app, _| app.audio.broadcast.entries[0].played = false);
        runtime.frame(0.3);
        db.execute(
            "UPDATE playlist_tracks SET broadcast_speed = 109, has_broadcast_speed_override = 1 WHERE rowid = ?1",
            [a],
        ).unwrap();
        let adjust = |runtime: &mut Runtime<App>, key, value| {
            use rune::a11y::{Action, ActionData};
            assert!(runtime.accessibility_action(key, Action::SetValue, Some(ActionData::NumericValue(value))));
            runtime.frame(0.3);
        };
        click(&mut runtime, &format!("{row_a}/track-audio-settings-button"));
        click(&mut runtime, "track-tab-playback");
        assert!(runtime.elements().iter().any(|item| item.text.as_deref()
            == Some("Saving playback settings replaces any previous speed set for this track in the Broadcast queue.")));
        adjust(&mut runtime, "track-audio-speed", 102.0);
        adjust(&mut runtime, "track-eq-bass", 3.0);
        click(&mut runtime, "music-track-save");
        assert_eq!(runtime.state.audio.broadcast.entries[0].speed, 102);
        assert_eq!(runtime.state.audio.broadcast.entries[1].speed, 102);
        assert!(runtime.find(&format!("{row_a}/broadcast-drag-track/broadcast-track-actions-{a}-trigger/track-modified")).is_some());
        let (_, saved) = catalog::open(&db_path).unwrap();
        assert_eq!(saved.track_audio(1).unwrap().gains, [3, 0, 0]);
        assert!(!saved.has_track_speed_override(1).unwrap());
        assert!(runtime
            .find(&format!("{row_a}/broadcast-preview"))
            .is_some());
        let menu_a = format!("broadcast-track-actions-{a}-trigger");
        let open_track_menu = |runtime: &mut Runtime<App>, key: &str| {
            let (x, y) = runtime.find(key).unwrap();
            runtime.secondary_down(x, y);
            runtime.secondary_up(x, y);
            runtime.frame(0.3);
        };
        click(&mut runtime, &format!("{row_a}/broadcast-cortina-toggle"));
        assert!(runtime.find(&format!("{row_a}/rating-summary")).is_some());
        let info = format!("broadcast-track-details-{a}");
        let other_info = format!("broadcast-track-details-{b}");
        assert!(runtime.find(&other_info).is_some());
        for _ in 0..8 {
            runtime.frame(0.15);
        }
        assert!(runtime.state.audio.broadcast.entries[0].cortina);
        assert!(row_uses_color(
            &runtime,
            runtime.state.broadcast_colors.cortina,
            None
        ));
        let other_row = runtime.find(&format!("broadcast-track-{b}")).unwrap();
        let (x, y) = runtime.find(&info).unwrap();
        runtime.pointer_move(x, y);
        runtime.frame(0.3);
        let open_row = runtime.find(&format!("broadcast-track-{b}")).unwrap();
        assert!((open_row.1 - other_row.1).abs() < 0.5);
        assert!(runtime.elements().iter().any(|element| {
            element.path.contains("track-details-panel")
                && element.label.as_deref() == Some("Overall rating : 4/5")
        }));
        for value in ["Broadcast cortina comment", "Never played"] {
            assert!(
                runtime.elements().iter().any(|element| {
                    !element.exiting
                        && element.path.contains("track-details-panel")
                        && element.text.as_deref() == Some(value)
                }),
                "Missing detail: {value}"
            );
        }
        runtime.pointer_move(0.0, 0.0);
        runtime.frame(0.3);
        runtime.frame(0.3);
        let (x, y) = runtime
            .find(&format!("{row_a}/broadcast-drag-track"))
            .unwrap();
        let (target_x, target_y) = runtime.find(&format!("broadcast-track-{b}")).unwrap();
        runtime.pointer_move(x, y);
        runtime.pointer_down(x, y);
        runtime.frame(0.05);
        runtime.pointer_move(target_x, target_y + 5.0);
        runtime.frame(0.05);
        runtime.pointer_up(target_x, target_y + 5.0);
        runtime.frame(0.3);
        assert_eq!(runtime.state.audio.broadcast.entries[0].id, b);
        assert!(runtime.state.audio.broadcast.entries[1].cortina);
        let stored = crate::broadcast::read_entries(&db).unwrap();
        assert_eq!((stored[0].speed, stored[1].speed), (102, 102));
        click(&mut runtime, "broadcast-gap-seconds/stepper/increment");
        assert_eq!(runtime.state.audio.broadcast.seconds[1], 3);
        assert!(!runtime.state.audio.broadcast.auto_cortina);
        assert_eq!(runtime.state.audio.broadcast.seconds[2], 30);
        click(&mut runtime, "broadcast-auto-cortina");
        click(&mut runtime, "broadcast-cortina-seconds/stepper/increment");
        assert!(runtime.state.audio.broadcast.auto_cortina);
        assert_eq!(runtime.state.audio.broadcast.seconds[2], 31);
        assert!(runtime.state.audio.broadcast.trim_silence);
        let (x, y) = runtime.find("broadcast-sidebar").unwrap();
        runtime.wheel(x, y, -140.0);
        runtime.frame(0.3);
        click(&mut runtime, "broadcast-trim-silence");
        assert!(!runtime.state.audio.broadcast.trim_silence);

        runtime.update(|app, _| {
            app.audio.broadcast.transport = Transport::Playing {
                id: b,
                fade: None,
                paused_at: None,
            };
        });
        runtime.frame(0.3);
        click(&mut runtime, "broadcast-player/broadcast-player-track-audio");
        click(&mut runtime, "track-tab-playback");
        click(&mut runtime, "track-audio-reset");
        click(&mut runtime, "music-track-save");
        assert!(runtime.state.audio.broadcast.entries.iter().all(|entry| entry.speed == 100));
        assert_eq!(saved.track_audio(1).unwrap(), catalog::TrackAudio::default());
        open_track_menu(
            &mut runtime,
            &format!("broadcast-track-actions-{b}-trigger"),
        );
        assert!(runtime.find("broadcast-cortina").is_some());
        assert!(runtime.find("broadcast-remove").is_none());
        runtime.key(KeyEvent {
            key: Key::Escape,
            mods: Mods::default(),
        });
        runtime.frame(0.3);
        runtime.state.audio.broadcast.stop();
        runtime.frame(0.3);

        let alternate = directory.path().join("alternate.flac");
        fs::write(&alternate, []).unwrap();
        db.execute(
            "UPDATE builtin_tracks SET is_cortina = 1, artist = 'Artiste de la cortina' WHERE id = 2",
            [],
        )
        .unwrap();
        let (_, settings) = runtime.state.catalog.as_ref().unwrap();
        runtime
            .state
            .audio
            .broadcast
            .add(settings, 2, &alternate)
            .unwrap();
        let (_, settings) = runtime.state.catalog.as_mut().unwrap();
        let queue = &mut runtime.state.audio.broadcast;
        assert!(queue.entries[2].cortina);
        assert_eq!(queue.entries[2].credit(), "Artiste de la cortina");
        assert!(!queue.entries[0].cortina);
        let c = queue.entries[2].id;
        queue.transport = Transport::Playing {
            id: a,
            fade: None,
            paused_at: None,
        };
        queue.edit(settings, Edit::Remove(Removal::Track(a)));
        queue.edit(
            settings,
            Edit::Move {
                ids: &HashSet::from([c]),
                anchor: b,
                after: false,
                whole_tanda: false,
            },
        );
        assert!(queue.entries.iter().map(|entry| entry.id).eq([c, a, b]));
        queue.edit(
            settings,
            Edit::Move {
                ids: &HashSet::from([c]),
                anchor: b,
                after: true,
                whole_tanda: false,
            },
        );
        assert!(queue.entries.iter().map(|entry| entry.id).eq([b, a, c]));
        queue.stop();
        runtime.frame(0.3);
        click(&mut runtime, "broadcast-export-playlist");
        assert_eq!(runtime.file_dialog().unwrap().0, rune::FileDialogKind::Save);
        let exported = directory.path().join("broadcast.m3u8");
        runtime.resolve_file_dialog(Some(exported.clone())).unwrap();
        runtime.frame(0.3);
        let contents = fs::read_to_string(exported).unwrap();
        assert!(contents.starts_with("#EXTM3U\n#PLAYLIST:"));
        assert!(contents.lines().skip(2).eq([
            local_file.to_str().unwrap(),
            local_file.to_str().unwrap(),
            alternate.to_str().unwrap(),
        ]));

        click(&mut runtime, "broadcast-save-playlist");
        click(&mut runtime, "music-edit-name");
        for character in "Saved broadcast".chars() {
            runtime.key(KeyEvent {
                key: Key::Text(character.to_string()),
                mods: Mods::default(),
            });
            runtime.frame(1.0 / 60.0);
        }
        click(&mut runtime, "music-edit-create");
        let saved: Vec<_> = db.prepare(
            "SELECT t.file_path, pt.is_cortina FROM playlists p JOIN playlist_tracks pt ON p.id = pt.playlist_id
             JOIN tracks t ON t.id = pt.track_id WHERE p.name = 'Saved broadcast' AND p.is_system = 0 ORDER BY pt.position"
        ).unwrap().query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, bool>(1)?)))
            .unwrap().collect::<rusqlite::Result<_>>().unwrap();
        assert_eq!(
            saved,
            [
                (local_file.to_str().unwrap().to_owned(), false),
                (local_file.to_str().unwrap().to_owned(), true),
                (alternate.to_str().unwrap().to_owned(), true),
            ]
        );
        let copied = runtime
            .state
            .catalog
            .as_ref()
            .unwrap()
            .0
            .music_tracks
            .iter()
            .find(|track| track.file_path.as_deref() == Some(alternate.as_path()))
            .unwrap();
        assert!(copied.is_cortina);
        assert_eq!(copied.artist.as_deref(), Some("Artiste de la cortina"));

        let m3u = directory.path().join("Milonga.m3u8");
        let mut m3u_content =
            "#EXTM3U\n#EXTINF:42,Orquesta Anterior - CAFE DU BALS (1938)\nmissing.flac\n".to_owned();
        for index in 1..24 {
            m3u_content.push_str(&format!("#EXTINF:42,Past track {index}\nmissing-{index}.flac\n"));
        }
        fs::write(&m3u, m3u_content).unwrap();
        let pls = directory.path().join("Domingo.pls");
        fs::write(
            &pls,
            "[playlist]\nFile1=not-current.mp3\nTitle1=Cafe du bal [1951] – Biagi con Jorge Ortiz\n",
        )
        .unwrap();
        let (sender, wake) = mpsc::channel();
        runtime.state.audio.waker = Some(Arc::new(move || {
            let _ = sender.send(());
        }));
        let (x, y) = runtime.find("broadcast-sidebar").unwrap();
        runtime.wheel(x, y, -280.0);
        runtime.frame(0.3);
        click(&mut runtime, "broadcast-load-history");
        runtime
            .resolve_file_dialog_files(Some(vec![m3u, pls]))
            .unwrap();
        runtime.frame(0.3);
        wake.recv_timeout(Duration::from_secs(2)).unwrap();
        runtime.frame(0.3);
        let loaded = &runtime.state.audio.broadcast.history.sets;
        assert_eq!(loaded.len(), 2);
        assert_eq!(loaded[0].1.name, "Milonga");
        assert_eq!(
            loaded[0].1.tracks[0].artist.as_deref(),
            Some("Orquesta Anterior")
        );
        assert!(runtime
            .find(&format!(
                "{row_a}/broadcast-drag-track/broadcast-past-matches"
            ))
            .is_some());
        assert_eq!(loaded[0].1.tracks[0].orchestra_id, None);
        assert_eq!(loaded[1].1.tracks[0].orchestra_id, Some(2));
        assert!(runtime.elements().iter().any(|element| {
            element.path.contains(&format!("/{row_a}/"))
                && element.text.as_deref().is_some_and(|text| {
                    text.starts_with("Same title and orchestra in a previous set")
                })
        }));

        runtime.update(|app, _| {
            let (_, settings) = app.catalog.as_mut().unwrap();
            settings
                .set_listening_service(catalog::ListeningService::Spotify, true)
                .unwrap();
        });
        runtime.frame(0.3);
        let (x, y) = runtime.find("broadcast-sidebar").unwrap();
        runtime.wheel(x, y, -280.0);
        runtime.frame(0.3);
        click(&mut runtime, "broadcast-history-0/view-playlist");
        let dialog = "broadcast-history-preview-dialog";
        let ([x, y, width, height], _) = runtime.presented(dialog).unwrap();
        assert!(width > 550.0 && height > 500.0);
        assert!(x + width <= 640.0 && y + height <= 600.0);
        assert!(runtime.elements().iter().any(|element| {
            element.path.contains(dialog) && element.text.as_deref() == Some("Milonga")
        }));
        for service in ["youtube", "spotify"] {
            assert!(runtime
                .find(&format!("broadcast-history-track-0/listen-{service}"))
                .is_some());
        }
        assert!(runtime.find("broadcast-history-track-0/listen-deezer").is_none());
        let (x, y) = runtime.find("broadcast-history-tracks").unwrap();
        let (_, before) = runtime.find("broadcast-history-track-23").unwrap();
        runtime.wheel(x, y, -2000.0);
        runtime.frame(0.3);
        let (_, after) = runtime.find("broadcast-history-track-23").unwrap();
        assert!(before > 600.0 && after < 600.0);
        runtime.key(KeyEvent {
            key: Key::Escape,
            mods: Mods::default(),
        });
        runtime.frame(0.3);
        assert!(runtime.find(dialog).is_none());
        click(&mut runtime, "broadcast-history-1/view-playlist");
        assert!(runtime.elements().iter().any(|element| {
            element.path.contains(dialog) && element.text.as_deref() == Some("Domingo")
        }));
        click(&mut runtime, &format!("{dialog}/header/close"));
        assert!(runtime.find(dialog).is_none());

        let (x, y) = runtime.find("broadcast-list").unwrap();
        runtime.wheel(x, y, -280.0);
        runtime.frame(0.3);
        open_track_menu(&mut runtime, &menu_a);
        assert!(runtime.find("music-menu-delete-track").is_none());
        click(&mut runtime, "broadcast-remove");
        assert_eq!(runtime.state.audio.broadcast.entries.len(), 3);
        assert!(runtime.state.audio.broadcast.pending_removal == Some(Removal::Track(a)));
        click(&mut runtime, "broadcast-remove-confirm");
        assert!(local_file.is_file());
        let reopened = App::new(catalog::open(&db_path));
        assert_eq!(reopened.audio.broadcast.entries.len(), 2);
        assert_eq!(reopened.audio.broadcast.entries[0].id, b);
        assert_eq!(reopened.audio.broadcast.seconds[1], 3);
        assert!(reopened.audio.broadcast.auto_cortina);
        assert!(!reopened.audio.broadcast.trim_silence);
        assert_eq!(reopened.audio.broadcast.seconds[2], 31);
        assert!(reopened.audio.broadcast.history.sets.is_empty());
    }
}
