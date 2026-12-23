use super::*;
use crate::{broadcast::Entry, i18n::Language};
use rune_kit::{ButtonVariant, IconButtonVariant};

const MENU: rune::Icon = rune::Icon::svg(
    "karaoke-actions",
    r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><path d="M4 6h16M4 12h16M4 18h16"/></svg>"#,
);

fn track_label(j: &Job, kit: &Kit) -> El {
    rune::text(
        j.original
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned(),
    )
    .font(kit.ty.body_medium)
    .color(kit.c.text_base)
    .w_full()
    .wrap()
}

fn create(l: Language) -> &'static str {
    l.tr("Create karaoke", "Créer le karaoké", "Crear karaoke")
}
fn name(l: Language) -> &'static str {
    l.tr("Karaoke", "Karaoké", "Karaoke")
}
fn show(app: &mut App) {
    app.karaoke.open = true;
}
fn close(app: &mut App) {
    let k = &mut app.karaoke;
    k.open = false;
    k.pending = None;
    k.delete = None;
    k.editor = None;
    k.error = None;
    if k.queue.is_empty() {
        k.done = 0;
        k.failures.clear()
    }
}
fn progress(app: &App) -> String {
    let k = &app.karaoke;
    let l = app.language();
    let phase = match k.stage {
        Some(Phase::Models) => l.tr(
            "Preparing models",
            "Préparation des modèles",
            "Preparando modelos",
        ),
        Some(Phase::Separate) => l.tr(
            "Separating vocals",
            "Séparation de la voix",
            "Separando voz",
        ),
        Some(Phase::Transcribe) => l.tr("Transcribing", "Transcription", "Transcripción"),
        None if k.queue.is_empty() && !k.failures.is_empty() => {
            l.tr("Review needed", "À vérifier", "Para revisar")
        }
        None if k.queue.is_empty() => l.tr("Karaoke ready", "Karaoké prêt", "Karaoke listo"),
        None if k.paused => l.tr("Paused", "En pause", "En pausa"),
        None => l.tr("Queued", "En attente", "En espera"),
    };
    let waiting = k
        .queue
        .len()
        .saturating_sub(usize::from(k.worker.is_some()));
    if k.queue.is_empty() && k.done > 1 {
        format!(
            "{phase} · {} {}",
            k.done,
            l.tr("created", "créés", "creados")
        )
    } else if waiting > 0 && k.worker.is_some() {
        format!(
            "{phase} · {waiting} {}",
            l.tr("queued", "en attente", "en espera")
        )
    } else {
        phase.into()
    }
}
pub(crate) fn status(app: &App, kit: &Kit) -> Option<El> {
    let k = &app.karaoke;
    (!k.queue.is_empty() || k.done > 0 || !k.failures.is_empty() || k.error.is_some()).then(|| {
        IconButton::new(&lyrics::ICON)
            .variant(IconButtonVariant::Ghost)
            .label(name(app.language()))
            .help(progress(app))
            .on_press(show)
            .build(kit)
            .key("karaoke-queue")
    })
}

pub(crate) fn broadcast_control(app: &App, entry: &Entry, current: bool, kit: &Kit) -> Option<El> {
    if entry.cortina {
        return None;
    }
    let l = app.language();
    let id = entry.id;
    let track = entry.track;
    let j = job(app, track);
    let enabled = entry.path.as_deref().is_some_and(is_backing);
    if enabled
        || j.as_ref()
            .is_some_and(|j| app.karaoke.available(j) && !app.karaoke.untimed.contains(&j.original))
    {
        let label = if enabled {
            l.tr(
                "Disable karaoke",
                "Désactiver le karaoké",
                "Desactivar karaoke",
            )
        } else {
            l.tr("Enable karaoke", "Activer le karaoké", "Activar karaoke")
        };
        return Some(Switch::new(enabled)
            .disabled(current)
            .label(name(l))
            .on_toggle(move |app: &mut App| {
                let Ok((_, settings)) = &app.catalog else { return };
                let queue = &mut app.audio.broadcast;
                if queue.current() == Some(id) { return }
                let path = if enabled {
                    None
                } else {
                    let Some(j) = &j else { return };
                    if !app.karaoke.available(j) {
                        queue.error = Some(l.tr("Missing karaoke file", "Fichier karaoké introuvable",
                            "Falta el archivo de karaoke").into());
                        return;
                    }
                    Some(j.output())
                };
                let update = settings.db.execute(
                    "UPDATE playlist_tracks SET broadcast_karaoke=?1 WHERE rowid=?2 AND track_id=?3",
                    params![path.as_deref().and_then(Path::to_str), id, track],
                );
                match update {
                    Ok(_) => queue.refresh(settings),
                    Err(e) => queue.error = Some(e.to_string()),
                }
            })
            .build(kit).help(label).key(format!("karaoke-toggle-{id}")));
    }
    None
}

pub(crate) fn voice_slider(app: &App, path: &Path, key: String, kit: &Kit) -> Option<El> {
    let level = *app.karaoke.levels.get(path)?;
    if !vocals(path).is_file() {
        return None;
    }
    let path = path.to_owned();
    let label = app.language().tr("Vocal level", "Volume du chant", "Volumen de la voz");
    let value = format!("{level} %");
    Some(row().items_center().gap(8.)
        .child(rune::text(label).font(kit.ty.ui).color(kit.c.text_base))
        .child(rune_kit::Slider::new(key, f32::from(level))
            .range(0.0..=100.0)
            .step(10.)
            .width(140.)
            .label(label)
            .hide_label()
            .value_text(&value)
            .on_change(move |app: &mut App, value, _| {
                let level = (value / 10.).round().clamp(0., 10.) as u8 * 10;
                let k = &mut app.karaoke;
                if k.levels.get(&path) == Some(&level) { return }
                let result = Connection::open(&k.database).and_then(|c| c.execute(
                    "UPDATE karaoke SET voice_level=?1 WHERE backing=?2 AND voice_level IS NOT NULL",
                    params![level, path.to_str()],
                ));
                match result {
                    Ok(1) => {
                        k.levels.insert(path.clone(), level);
                        app.audio.set_voice_level(&path, level);
                    }
                    Ok(_) => {}
                    Err(e) => {
                        k.error = Some(e.to_string());
                        show(app);
                    }
                }
            })
            .build(kit))
        .child(rune::text(value).font(kit.ty.ui).color(kit.c.text_base).w(48.)))
}

pub(crate) fn controls(app: &App, id: i64, preview: bool, kit: &Kit) -> El {
    let l = app.language();
    let k = &app.karaoke;
    let Some(j) = job(app, id) else {
        return lyrics::blue_button(
            Button::new(create(l)).icon(&lyrics::ICON).disabled(true),
            kit,
        );
    };
    if k.queued(&j) && k.queue.iter().any(|q|!q.lyrics_only && q.output()==j.output()) {
        let label = if k.queue.front().is_some_and(|q| q.original == j.original) {
            progress(app)
        } else {
            l.tr("Queued", "En attente", "En espera").into()
        };
        return row()
            .items_center()
            .gap(8.)
            .flex_wrap()
            .children(
                k.worker
                    .is_some()
                    .then(|| crate::loading::dancers(kit)),
            )
            .child(rune::text(label).font(kit.ty.body).color(kit.c.text_base))
            .child(
                Button::new(l.tr("View queue", "Voir le suivi", "Ver cola"))
                    .variant(ButtonVariant::Outline)
                    .on_press(show)
                    .build(kit)
                    .key("karaoke-follow"),
            );
    }
    if !k.available(&j) {
        let mut body = col().gap(4.);
        if k.known.contains(&j.original) {
            body = body.child(ui::copy(
                l.tr(
                    "Missing karaoke file",
                    "Fichier karaoké introuvable",
                    "Falta el archivo de karaoke",
                ),
                kit,
            ));
        }
        if k.queued(&j) {
            body=body.child(row().gap(8.).items_center()
                .child(crate::loading::dancers(kit))
                .child(rune::text(l.tr("Loading lyrics","Chargement des paroles","Cargando letra"))
                    .font(kit.ty.body).color(kit.c.text_base)).key("karaoke-lyrics-loading"));
        }
        return body.child(row().child(
            lyrics::blue_button(
                Button::new(create(l))
                    .icon(&lyrics::ICON)
                    .on_press(move |app: &mut App| request(app, vec![id])),
                kit,
            )
            .key("create-karaoke"),
        ));
    }
    let path = j.output();
    let trial_path = path.clone();
    let mut body = col().gap(8.).w_full();
    let key = if preview { "karaoke-preview-voice" } else { "karaoke-voice" };
    if let Some(slider) = voice_slider(app, &path, key.into(), kit) {
        body = body.child(slider);
    } else if !preview {
        body = body.child(ui::copy(l.tr(
            "Recreate karaoke to adjust the vocal level.",
            "Recrée le karaoké pour régler le volume du chant.",
            "Vuelve a crear el karaoke para ajustar el volumen de la voz.",
        ), kit).wrap());
    }
    if k.untimed.contains(&j.original) {
        body = body.child(
            ui::copy(
                l.tr(
                    "Add timed lyrics before broadcast.",
                    "Ajoute des phrases minutées avant la diffusion.",
                    "Añade tiempos antes de emitir.",
                ),
                kit,
            )
            .wrap(),
        );
    }
    let mut actions = row().w_full().items_center().flex_wrap().gap(8.).child(
        lyrics::blue_button(
            Button::new(l.tr("Preview karaoke", "Écouter le karaoké", "Escuchar karaoke"))
                .icon(&ui::HEADPHONES_ICON)
                .on_press(move |app: &mut App| {
                    if let Ok((_, s)) = &app.catalog {
                        app.audio.karaoke_preview(id, path.clone(), s, None);
                    }
                }),
            kit,
        )
        .key("karaoke-listen"),
    );
    let blocked = crate::secondary_display::karaoke_blocked(
        &app.audio.broadcast.transport,
        app.secondary_display.is_open(),
    );
    let help = if blocked {
        l.tr(
            "Close the secondary display or stop broadcasting to try karaoke",
            "Ferme l’écran secondaire ou arrête la diffusion pour essayer le karaoké",
            "Cierra la pantalla secundaria o detén la emisión para probar el karaoke",
        )
    } else {
        l.tr("Preview on the secondary display", "Préécouter sur l’écran secondaire", "Probar en la pantalla secundaria")
    };
    actions = actions.child(
        lyrics::blue_button(
            Button::new(l.tr("Try karaoke", "Essayer le karaoké", "Probar el karaoke"))
                .icon(&crate::secondary_display::ICON)
                .disabled(blocked)
                .on_press_tx(move |app: &mut App, tx| {
                    crate::secondary_display::try_karaoke(app, id, trial_path.clone(), tx);
                }),
            kit,
        ).help(help).key("karaoke-try"),
    );
    if !preview {
        actions = actions.child(
            Button::new(l.tr(
                "Edit timing",
                "Modifier la synchronisation",
                "Editar sincronización",
            ))
            .icon(&crate::music_ui::EDIT_ICON)
            .variant(ButtonVariant::Outline)
            .control_size(rune_kit::ControlSize::Large)
            .on_press(move |app: &mut App| editor::open(app, id))
            .build(kit)
            .key("karaoke-edit"),
        );
        let more = k.more == Some(id);
        let label = l.tr(
            "Karaoke actions",
            "Actions du karaoké",
            "Acciones de karaoke",
        );
        actions = actions.child(
            IconButton::new(&MENU)
                .variant(IconButtonVariant::Ghost)
                .control_size(rune_kit::ControlSize::Large)
                .label(label)
                .help(label)
                .on_press(move |app: &mut App| app.karaoke.more = (!more).then_some(id))
                .build(kit)
                .expanded(more)
                .key("karaoke-more"),
        );
    }
    body = body.child(actions);
    if !preview && k.more == Some(id) {
        body = body.child(
            row()
                .flex_wrap()
                .gap(8.)
                .child(
                    Button::new(l.tr(
                        "Recreate karaoke",
                        "Recréer le karaoké",
                        "Volver a crear karaoke",
                    ))
                    .variant(ButtonVariant::Outline)
                    .on_press(move |app: &mut App| {
                        app.karaoke.more = None;
                        request(app, vec![id]);
                        if let Some(b) = &mut app.karaoke.pending {
                            b.recreate = true
                        }
                    })
                    .build(kit),
                )
                .child(
                    Button::new(l.tr("Delete karaoke", "Supprimer le karaoké", "Eliminar karaoke"))
                        .variant(ButtonVariant::Outline)
                        .on_press(move |app: &mut App| {
                            app.karaoke.more = None;
                            app.karaoke.delete = Some(j.clone());
                            show(app)
                        })
                        .build(kit),
                ),
        );
    }
    body
}

fn delete(app: &mut App) {
    let Some(j) = &app.karaoke.delete else { return };
    let Ok((_, s)) = &app.catalog else { return };
    let path = j.output();
    let remove = || -> Result<()> {
        ensure!(
            app.karaoke.known.contains(&j.original) && !app.karaoke.queued(j),
            "Karaoke unavailable"
        );
        ensure!(
            !app.audio
                .broadcast
                .entries
                .iter()
                .any(|e| e.path.as_ref() == Some(&path)),
            "Karaoke enabled in Broadcast"
        );
        let voice = vocals(&path);
        if app.karaoke.levels.contains_key(&path) && voice.is_file() {
            fs::remove_file(voice)?;
        }
        fs::remove_file(&path)?;
        db(&app.karaoke.database)?
            .execute("DELETE FROM karaoke WHERE backing=?1", [path.to_str()])?;
        s.db.execute(
            "UPDATE playlist_tracks SET broadcast_karaoke=NULL WHERE broadcast_karaoke=?1",
            [path.to_str()],
        )?;
        Ok(())
    };
    match remove() {
        Ok(()) => {
            app.karaoke.levels.remove(&path);
            app.karaoke.known.remove(&j.original);
            app.karaoke.legacy.remove(&j.original);
            app.karaoke.refresh_lyrics = true;
            close(app)
        }
        Err(e) => app.karaoke.error = Some(e.to_string()),
    }
    app.music.karaoke_versions_changed();
}

pub(crate) fn dialog(app: &App, layers: &mut Vec<El>) {
    let k = &app.karaoke;
    if !k.open {
        return;
    }
    let l = app.language();
    let mut dialog_kit = app.dialog_kit();
    dialog_kit.c.bg_button_neutral = dialog_kit.c.layer_01.mix(dialog_kit.c.text_base, 0.08);
    dialog_kit.c.text_base = crate::appearance::contrasting_tint(
        dialog_kit.c.text_base,
        dialog_kit.c.bg_button_neutral,
        4.5,
    );
    let kit = &dialog_kit;
    let Ok((_, s)) = &app.catalog else { return };
    let mut body = col().w_full().px(18.).pt(6.).pb(18.).gap(12.);
    let mut title = name(l);
    if let Some(b) = &k.pending {
        title = create(l);
        let count = b.new.len() + if b.recreate { b.existing.len() } else { 0 };
        let total = b.new.len() + b.existing.len() + b.missing;
        if total == 1 {
            if let Some(j) = b.new.first().or(b.existing.first()) {
                body = body.child(track_label(j, kit));
            }
        } else if total == 0 {
            body = body.child(ui::copy(
                l.tr("Already queued", "Déjà en attente", "Ya en cola"),
                kit,
            ));
        } else {
            let mut summary = vec![];
            for (n, label) in [
                (b.new.len(), l.tr("new", "à créer", "nuevos")),
                (
                    b.existing.len(),
                    l.tr("existing", "déjà disponibles", "existentes"),
                ),
            ] {
                if n > 0 {
                    summary.push(format!("{n} {label}"))
                }
            }
            if !summary.is_empty() {
                body = body.child(ui::copy(summary.join(" · "), kit).color(kit.c.text_base));
            }
        }
        if b.missing > 0 {
            body = body.child(ui::copy(
                format!(
                    "{} : {}",
                    l.tr(
                        "Missing files",
                        "Fichiers introuvables",
                        "Archivos no encontrados"
                    ),
                    b.missing
                ),
                kit,
            ));
        }
        if !b.existing.is_empty() {
            body = body.child(
                Checkbox::new(b.recreate)
                    .label(l.tr(
                        "Replace existing karaoke and edits",
                        "Remplacer les karaokés et leurs corrections",
                        "Reemplazar karaoke y correcciones",
                    ))
                    .on_toggle(|app: &mut App| {
                        if let Some(b) = &mut app.karaoke.pending {
                            b.recreate = !b.recreate
                        }
                    })
                    .build(kit),
            );
        }
        let mut download = false;
        if count > 0 && s.local_ai() != Some(true) {
            body = body.child(ui::copy(
                l.tr(
                    "This enables local AI.",
                    "Cette action active l’IA locale.",
                    "Esto activa la IA local.",
                ),
                kit,
            ))
        }
        for model in [Model::Demucs, Model::Speech(Speech::Whisper)] {
            if count > 0 && !model.ready() {
                download = true;
                body = body.child(ui::copy(
                    format!(
                        "{} : {} ({})",
                        l.tr("Download", "À télécharger", "Descargar"),
                        model.name(),
                        crate::audio_ui::local_models::size(model.download_bytes(), l),
                    ),
                    kit,
                ));
            }
        }
        let label = if download {
            l.tr(
                "Download and create",
                "Télécharger et créer",
                "Descargar y crear",
            )
        } else {
            l.tr("Create", "Créer", "Crear")
        };
        let mut footer = row().w_full().justify_end().items_center().gap(8.).child(
            ui::action(if count > 0 { l.cancel() } else { l.close() })
                .variant(ButtonVariant::Outline)
                .on_press(close)
                .build(kit),
        );
        if count > 0 {
            let label = if count > 1 {
                format!("{label} ({count})")
            } else {
                label.to_owned()
            };
            footer = footer.child(
                lyrics::blue_button(Button::new(label).on_press(enqueue), kit)
                    .key("karaoke-confirm"),
            );
        }
        body = body.child(footer);
    } else if let Some(j) = &k.delete {
        title = l.tr(
            "Delete karaoke?",
            "Supprimer le karaoké ?",
            "¿Eliminar karaoke?",
        );
        body = body.child(track_label(j, kit)).child(
            Button::new(l.tr(
                "Delete audio and timing",
                "Supprimer le fichier et les repères",
                "Eliminar audio y tiempos",
            ))
            .on_press(delete)
            .build(kit),
        );
    } else if let Some(e) = &k.editor {
        title = l.tr(
            "Karaoke timing",
            "Synchronisation du karaoké",
            "Sincronización del karaoke",
        );
        body = body.child(editor::view(app, e, l, kit));
    } else {
        if let Some(j) = k.queue.front() {
            body = body.child(track_label(j, kit));
        }
        body = body.child(
            row()
                .w_full()
                .items_center()
                .gap(10.)
                .children(
                    k.worker
                        .is_some()
                        .then(|| crate::loading::dancers(kit).key("karaoke-loader")),
                )
                .child(
                    rune::text(progress(app))
                        .font(kit.ty.body)
                        .color(kit.c.text_base)
                        .grow(1.)
                        .min_w(0.)
                        .wrap()
                        .key("karaoke-phase"),
                ),
        );
        if k.queue.len() > usize::from(k.worker.is_some()) {
            body = body.child(
                row()
                    .w_full()
                    .flex_wrap()
                    .gap(8.)
                    .child(
                        Button::new(if k.paused {
                            l.tr("Resume", "Reprendre", "Reanudar")
                        } else {
                            l.tr("Pause queue", "Suspendre la file", "Pausar cola")
                        })
                        .variant(ButtonVariant::Outline)
                        .on_press(|app: &mut App| {
                            if let Ok((_, s)) = &app.catalog {
                                if s.local_ai() != Some(true) {
                                    app.karaoke.error = Some(
                                        app.language()
                                            .tr(
                                                "Enable local AI",
                                                "Active l’IA locale",
                                                "Activa la IA local",
                                            )
                                            .into(),
                                    );
                                    return;
                                }
                            }
                            app.karaoke.paused = !app.karaoke.paused
                        })
                        .build(kit),
                    )
                    .child(
                        Button::new(l.tr(
                            "Cancel pending",
                            "Annuler la suite",
                            "Cancelar pendientes",
                        ))
                        .variant(ButtonVariant::Outline)
                        .on_press(|app: &mut App| {
                            let k = &mut app.karaoke;
                            k.queue.truncate(usize::from(k.worker.is_some()));
                            k.persist()
                        })
                        .build(kit),
                    ),
            );
        }
        if !k.failures.is_empty() {
            let pages = k.failures.len().div_ceil(3);
            body = body.child(
                row()
                    .gap(8.)
                    .items_center()
                    .child(ui::copy(
                        format!(
                            "{} {} · {} / {}",
                            k.failures.len(),
                            l.tr("to review", "à vérifier", "para revisar"),
                            k.failure_page + 1,
                            pages
                        ),
                        kit,
                    ))
                    .child(
                        Button::new("‹")
                            .disabled(k.failure_page == 0)
                            .on_press(|app: &mut App| app.karaoke.failure_page -= 1)
                            .build(kit),
                    )
                    .child(
                        Button::new("›")
                            .disabled(k.failure_page + 1 >= pages)
                            .on_press(|app: &mut App| app.karaoke.failure_page += 1)
                            .build(kit),
                    ),
            );
        }
        for msg in k.failures.iter().rev().skip(k.failure_page * 3).take(3) {
            body = body.child(ui::copy(msg.chars().take(200).collect::<String>(), kit).wrap())
        }
        body = body.child(
            row().w_full().justify_end().child(
                lyrics::blue_button(
                    Button::new(if k.queue.is_empty() {
                        l.close()
                    } else {
                        l.tr("Minimize", "Réduire", "Minimizar")
                    })
                    .on_press(close),
                    kit,
                )
                .key("karaoke-minimize"),
            ),
        );
    }
    if let Some(msg) = &k.error {
        body = body.child(ui::copy(msg.clone(), kit).wrap())
    }
    Dialog::new("karaoke-dialog", title)
        .open(true)
        .width(if k.editor.is_some() { 780. } else { 446. })
        .fit()
        .close_label(l.close())
        .child(body)
        .on_close(close)
        .build(kit, layers);
}
