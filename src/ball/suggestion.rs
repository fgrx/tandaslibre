use super::*;
use crate::{
    appearance::IconButton,
    audio_ui::{PreviewSource, PreviewTrack},
    broadcast::QueueTarget,
    ui,
};
use rune::{col, row, text, El, ScrollSpec};
use rune_kit::{ButtonVariant, Dialog, IconButtonVariant};

pub(crate) fn dialog_kit(app: &App) -> rune_kit::Kit {
    let mut kit = app.dialog_kit();
    let mut metrics = kit
        .metrics
        .dialog
        .unwrap_or_else(|| rune_kit::DialogMetrics::kit(&kit));
    metrics.title = Some(rune::TextStyle::new(kit.text_size(19.), 700.).lh(kit.text_size(25.)));
    kit.metrics.dialog = Some(metrics);
    kit
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Kind {
    Saved,
    Generate,
    Cortina,
}

impl Kind {
    pub(crate) fn start(self, app: &mut App, target: QueueTarget) {
        start(app, target, self, vec![]);
    }

    pub(crate) fn label(self, l: Language) -> &'static str {
        match self {
            Self::Saved => l.tr(
                "Suggest a saved tanda",
                "Suggérer une tanda existante",
                "Sugerir una tanda guardada",
            ),
            Self::Generate => l.tr("Generate a tanda", "Générer une tanda", "Generar una tanda"),
            Self::Cortina => l.tr(
                "Suggest a cortina",
                "Suggérer une cortina",
                "Sugerir una cortina",
            ),
        }
    }
}

pub(super) struct Preview {
    pub ids: Vec<i64>,
    pub eq: Option<[i8; 3]>,
    pub time: Duration,
    pub heading: String,
    pub reason: String,
}

type ResultPreview = Result<Preview, String>;
enum Status {
    Pending(mpsc::Receiver<ResultPreview>),
    Ready(Preview),
    Error(String),
}
pub(super) struct Session {
    kind: Kind,
    target: QueueTarget,
    before: Signature,
    seen: Vec<Vec<i64>>,
    status: Status,
}

fn cortinas(app: &App, playlist: Option<i64>, seen: &[Vec<i64>]) -> Vec<(bool, i64, PathBuf)> {
    let Ok((catalog, _)) = &app.catalog else {
        return vec![];
    };
    let preferred: HashSet<_> = app
        .music
        .playlists()
        .filter(|p| p.is_cortina && Some(p.id) == playlist)
        .flat_map(|p| p.tracks.iter().map(|t| t.track))
        .collect();
    let entries = &app.audio.broadcast.entries;
    let titles: HashSet<_> = entries.iter().map(|e| key(&e.title)).collect();
    let paths: HashSet<_> = entries.iter().filter_map(|e| e.path.as_deref()).collect();
    let used: HashSet<_> = entries
        .iter()
        .map(|e| e.track)
        .chain(seen.iter().flatten().copied())
        .collect();
    let mut choices: Vec<_> = catalog
        .music_tracks
        .iter()
        .filter(|t| t.is_cortina && !used.contains(&t.id))
        .filter_map(|t| {
            let path = t.playback_path()?;
            let title = key(&t.title);
            (!paths.contains(path) && (title.is_empty() || !titles.contains(&title)))
                .then(|| (preferred.contains(&t.id), t.id, path.to_owned()))
        })
        .collect();
    fastrand::shuffle(&mut choices);
    choices.sort_by_key(|c| !c.0);
    choices
}

fn start(app: &mut App, target: QueueTarget, kind: Kind, seen: Vec<Vec<i64>>) {
    let l = app.language();
    let Ok((_, settings)) = &app.catalog else {
        return;
    };
    let mut plan = read::<Plan>(settings, "ball.plan")
        .filter(Plan::valid)
        .unwrap_or_else(|| Plan::new(l));
    let (send, recv) = mpsc::channel();
    let wake = app.audio.waker.clone();
    let history = seen.clone();
    let work: Box<dyn FnOnce() -> ResultPreview + Send> = if kind == Kind::Cortina {
        let choices = cortinas(app, plan.playlist, &seen);
        Box::new(move || {
            for (preferred, id, path) in choices {
                if !audio::local_file_available(&path) {
                    continue;
                }
                if let Some(time) = audio::track_duration(&path).filter(|d| !d.is_zero()) {
                    return Ok(Preview {
                        ids: vec![id],
                        eq: None,
                        time,
                        heading: "Cortina".into(),
                        reason: if preferred {
                            l.tr(
                                "From the ball playlist",
                                "Playlist du bal",
                                "Lista del baile",
                            )
                        } else {
                            l.tr("From the library", "Bibliothèque", "Biblioteca")
                        }
                        .into(),
                    });
                }
            }
            Err(l
                .tr(
                    "No other unused cortina available.",
                    "Aucune autre cortina disponible sans répétition.",
                    "No quedan cortinas disponibles sin repetir.",
                )
                .into())
        })
    } else {
        plan.mode = if kind == Kind::Saved { 1 } else { 2 };
        let before = match target {
            QueueTarget::Before(id) => Some(id),
            _ => None,
        };
        let pool = snapshot_before(app, &plan, before).map_err(|e| e.to_string());
        Box::new(move || engine::suggest(pool?, &plan, &history, l))
    };
    let status = match std::thread::Builder::new()
        .name("ball-suggestion".into())
        .spawn(move || {
            let _ = send.send(work());
            if let Some(w) = wake {
                w();
            }
        }) {
        Ok(_) => Status::Pending(recv),
        Err(e) => Status::Error(e.to_string()),
    };
    app.open_select = None;
    let q = &mut app.audio.broadcast;
    q.ball.suggestion = Some(Session {
        kind,
        target,
        before: signature(q),
        seen,
        status,
    });
}

pub(super) fn poll(app: &mut App) -> bool {
    let l = app.language();
    let Some(s) = &mut app.audio.broadcast.ball.suggestion else {
        return false;
    };
    let Status::Pending(recv) = &s.status else {
        return false;
    };
    s.status = match recv.try_recv() {
        Err(mpsc::TryRecvError::Empty) => return false,
        Err(_) => Status::Error(
            l.tr(
                "Search interrupted",
                "Recherche interrompue",
                "Búsqueda interrumpida",
            )
            .into(),
        ),
        Ok(Err(e)) => Status::Error(e),
        Ok(Ok(preview)) => Status::Ready(preview),
    };
    true
}

pub(crate) fn reset(app: &mut App) {
    stop_preview(app);
    app.audio.broadcast.ball.suggestion = None;
}
fn stop_preview(app: &mut App) {
    if app.audio.suggestion_preview() {
        app.audio.clear_preview();
    }
}
fn close(app: &mut App) {
    reset(app);
    app.music.add_to_tanda = None;
    app.audio.broadcast.cortina_picker = None;
}
fn another(app: &mut App) {
    stop_preview(app);
    let Some(mut s) = app.audio.broadcast.ball.suggestion.take() else {
        return;
    };
    if let Status::Ready(p) = s.status {
        s.seen.push(p.ids);
    }
    start(app, s.target, s.kind, s.seen);
}
fn add(app: &mut App) {
    stop_preview(app);
    let l = app.language();
    let Ok((catalog, settings)) = &app.catalog else {
        return;
    };
    let q = &mut app.audio.broadcast;
    let Some(s) = &q.ball.suggestion else { return };
    let Status::Ready(p) = &s.status else { return };
    let result = if s.before != signature(q) {
        Err(l
            .tr(
                "Queue changed. Try again.",
                "La file a changé. Relance la suggestion.",
                "La cola cambió. Vuelve a intentarlo.",
            )
            .into())
    } else {
        let files = p
            .ids
            .iter()
            .map(|&id| {
                let path = catalog.find_track(id)?.playback_path()?;
                path.is_file().then_some((id, path))
            })
            .collect::<Option<Vec<_>>>();
        match files {
            Some(files) => q
                .enqueue_tracks(settings, &files, s.kind != Kind::Cortina, p.eq, s.target)
                .map(|duplicates| (files.len(), duplicates)),
            None => Err(ui::missing_file_label(l).into()),
        }
    };
    match result {
        Ok((count, duplicates)) => {
            app.audio
                .notify_broadcast_added(settings, count, &duplicates);
            close(app);
        }
        Err(e) => q.ball.suggestion.as_mut().unwrap().status = Status::Error(e),
    }
}

fn preview_button(app: &App, id: i64, eq: Option<[i8; 3]>, cortina: bool, title: &str) -> El {
    let kit = &app.dialog_kit();
    let l = app.language();
    let track = PreviewTrack {
        id,
        playlist_entry: None,
        as_cortina: cortina,
    };
    let source = PreviewSource::Suggestion(track, eq);
    let label = l.tr("Preview", "Préécouter", "Preescuchar");
    let (glyph, label, help) = app.audio.preview_action(source, l, label, label);
    IconButton::new(glyph)
        .variant(IconButtonVariant::Neutral)
        .label(format!("{label} : {title}"))
        .help(help)
        .on_press(move |app: &mut App| {
            let Ok((catalog, settings)) = &app.catalog else {
                return;
            };
            let Some(t) = catalog.find_track(id) else {
                return;
            };
            let Some(path) = t.playback_path() else {
                return;
            };
            app.audio
                .play_preview(source, track, t.display_title(l), path.to_owned(), settings);
        })
        .build(kit)
        .key(format!("suggest-preview-{id}"))
}

pub(crate) fn dialog(app: &App, layers: &mut Vec<El>) -> bool {
    let Some(s) = &app.audio.broadcast.ball.suggestion else {
        return false;
    };
    let Ok((catalog, _)) = &app.catalog else {
        return false;
    };
    let l = app.language();
    let kit = &dialog_kit(app);
    let mut body = col().gap(8.).w_full();
    let mut actions = row().gap(8.).flex_wrap().justify_end().child(
        ui::action(l.tr("Back", "Retour", "Volver"))
            .on_press(reset)
            .build(kit),
    );
    match &s.status {
        Status::Pending(_) => {
            body = body.child(ui::copy(
                l.tr(
                    "Searching the library",
                    "Recherche dans la bibliothèque",
                    "Buscando en la biblioteca",
                ),
                kit,
            ))
        }
        Status::Error(e) => body = body.child(ui::copy(e, kit)),
        Status::Ready(p) => {
            let saved = (s.kind == Kind::Saved)
                .then(|| {
                    app.music
                        .tandas
                        .iter()
                        .find(|t| t.ball_source().1 == p.ids)
                        .and_then(|t| t.title.as_ref().filter(|name| !name.trim().is_empty()))
                })
                .flatten();
            let title = saved.unwrap_or(&p.heading);
            let time = if s.kind == Kind::Cortina {
                let q = &app.audio.broadcast;
                catalog.find_track(p.ids[0]).and_then(|t| {
                    let speed = audio::speed_factor(t.audio.speed);
                    let d = audio::playback_duration(Some(p.time), None, t.start_ms, t.end_ms)?
                        .div_f32(speed);
                    Some(if q.auto_cortina {
                        d.min(
                            Duration::from_secs(q.seconds[2].into()).div_f32(speed)
                                + Duration::from_secs(q.seconds[0].into()),
                        )
                    } else {
                        d
                    })
                })
            } else {
                Some(p.time)
            };
            body = body
                .child(
                    text(format!(
                        "{title} · {}",
                        crate::audio_ui::duration_label(time)
                    ))
                    .font(kit.ty.body_medium)
                    .color(kit.c.text_base)
                    .wrap()
                    .w_full(),
                )
                .child(ui::copy(&p.reason, kit));
            for (i, id) in p.ids.iter().enumerate() {
                if let Some(t) = catalog.find_track(*id) {
                    let mut line = format!("{}. {}", i + 1, t.display_title(l));
                    if let Some(artist) = &t.artist {
                        line.push_str(&format!(" · {artist}"));
                    }
                    if let Some(year) = t.year {
                        line.push_str(&format!(" · {year}"));
                    }
                    body = body.child(
                        row()
                            .w_full()
                            .gap(8.)
                            .center_y()
                            .child(preview_button(
                                app,
                                *id,
                                p.eq,
                                s.kind == Kind::Cortina,
                                &t.display_title(l),
                            ))
                            .child(
                                text(line)
                                    .font(kit.ty.body)
                                    .color(kit.c.text_base)
                                    .wrap()
                                    .min_w(0.)
                                    .grow(1.)
                                    .shrink(),
                            ),
                    );
                }
            }
            actions = actions.child(
                ui::action(l.tr("Another suggestion", "Autre proposition", "Otra propuesta"))
                    .on_press(another)
                    .build(kit)
                    .key("suggest-another"),
            );
        }
    }
    actions = actions.child(ui::action(l.cancel()).on_press(close).build(kit));
    if matches!(s.status, Status::Ready(_)) {
        actions = actions.child(
            ui::action(l.tr("Add", "Ajouter", "Añadir"))
                .variant(ButtonVariant::Submit)
                .on_press(add)
                .build(kit)
                .default_button()
                .key("suggest-add"),
        );
    }
    Dialog::new("broadcast-suggestion", s.kind.label(l))
        .open(true)
        .width(560.)
        .fit()
        .close_label(l.close())
        .on_close(close)
        .child(
            col()
                .padding(12.)
                .gap(12.)
                .min_h(0.)
                .shrink()
                .child(
                    kit.scroll_bar(
                        body.key("suggest-details")
                            .max_h(300.)
                            .min_h(0.)
                            .shrink()
                            .scroll(ScrollSpec::default()),
                    ),
                )
                .children(
                    app.audio
                        .suggestion_preview()
                        .then(|| app.audio.tanda_preview(app))
                        .flatten(),
                )
                .child(actions),
        )
        .build(kit, layers);
    true
}
