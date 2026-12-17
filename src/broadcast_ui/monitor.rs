use super::*;
use crate::monitoring::MicDialog;
use crate::{audio_ui::VOLUME_ICON, ui::SETTINGS_ICON};

macro_rules! symbol {
    ($name:literal,$path:literal) => {
        Icon::svg($name, concat!(r#"<svg viewBox="0 0 24 24"><path fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" d=""#, $path, r#""/></svg>"#))
    };
}
const MIC: Icon = symbol!(
    "monitor-mic",
    "M9 5a3 3 0 0 1 6 0v6a3 3 0 0 1-6 0zM5 10v1a7 7 0 0 0 14 0v-1M12 18v4M9 22h6"
);
const CPU: Icon = symbol!(
    "monitor-cpu",
    "M5 5h14v14H5zM9 9h6v6H9zM9 2v3m6-3v3M9 19v3m6-3v3M2 9h3m-3 6h3M19 9h3m-3 6h3"
);
const GPU: Icon = symbol!(
    "monitor-gpu",
    "M2 4h20v13H2zM12 17v4M7 21h10M6 13l4-4 3 3 5-5"
);
const RAM: Icon = symbol!(
    "monitor-ram",
    "M2 6h20v11H2zM6 10v3m4-3v3m4-3v3m4-3v3M5 17v2m4-2v2m6-2v2m4-2v2"
);
const TEMP: Icon = symbol!(
    "monitor-temp",
    "M9 14V5a3 3 0 0 1 6 0v9a5 5 0 1 1-6 0M12 10v8M18 6h2m-2 4h2"
);

pub(super) fn panel(app: &App) -> El {
    let m = &app.audio.broadcast.monitor;
    let kit = &app.panel_kit(Role::Sidebars);
    let lang = app.language();
    let line = |glyph: &'static Icon, label: &str, value: String| {
        row()
            .w_full()
            .center_y()
            .gap(6.0)
            .child(icon(glyph, 16.0).color(kit.c.text_muted))
            .child(
                text(label)
                    .font(kit.ty.ui_medium)
                    .color(kit.c.text_base)
                    .grow(1.0),
            )
            .child(text(value).font(kit.ty.ui_medium).color(kit.c.text_base))
    };
    let gauge = |glyph, label: &str, db: Option<f32>, unit: &str, limit: Option<f32>| {
        let value = db.map_or_else(|| "—".into(), |v| format!("{v:.1} {unit}"));
        let high = limit.zip(db).map(|(limit, v)| v - limit);
        let color = match high {
            Some(delta) if delta >= 0.0 => "#dc3545",
            Some(delta) if delta >= -3.0 => "#da8616",
            Some(_) => "#239969",
            None => "#548fc3",
        };
        let max = limit.filter(|v| *v > 0.0).map_or(0.0, |v| v + 10.0);
        let fraction = db.map_or(0.0, |v| (1.0 + (v - max) / 60.0).clamp(0.0, 1.0));
        col()
            .w_full()
            .gap(3.0)
            .child(line(glyph, label, value))
            .child(
                row()
                    .w_full()
                    .h(5.0)
                    .radius(2.5)
                    .fill(contrasting_tint(kit.c.layer_01, kit.c.layer_01, 1.6))
                    .child(
                        el().h(5.0)
                            .w_frac(fraction)
                            .radius(2.5)
                            .fill(contrasting_tint(
                                rune::color::hex(color).unwrap(),
                                kit.c.layer_01,
                                3.0,
                            )),
                    ),
            )
    };
    let room = m.raw.zip(m.offset).map(|(db, offset)| db + offset);
    let options = lang.tr(
        "Sound level settings",
        "Réglages du niveau sonore",
        "Ajustes de nivel sonoro",
    );
    let mut panel = col().key("broadcast-monitor").w_full().gap(4.0).child(
        row()
            .w_full()
            .center_y()
            .child(
                sidebar_switch(
                    app,
                    Switch::new(m.enabled()).on_toggle(|app: &mut App| {
                        app.audio.broadcast.monitor.toggle();
                    }),
                    lang.tr("Room mic", "Micro salle", "Micro de sala"),
                )
                .grow(1.0)
                .key("room-mic"),
            )
            .children(m.offset.is_some().then(|| {
                IconButton::new(&SETTINGS_ICON)
                    .label(options)
                    .help(options)
                    .on_press(|app: &mut App| {
                        app.audio.broadcast.monitor.dialog = Some(MicDialog::Settings);
                    })
                    .build(kit)
                    .key("room-settings")
            })),
    );
    if m.offset.is_some() {
        panel = panel.child(
            gauge(
                &MIC,
                lang.tr("Room", "Salle", "Sala"),
                room,
                "dB(A)",
                Some(m.threshold),
            )
            .help(lang.tr(
                "Estimated at the microphone",
                "Estimation au niveau du micro",
                "Estimación junto al micrófono",
            )),
        );
    }
    if m.failed {
        panel = panel.child(
            ui::copy(
                lang.tr(
                    "Mic unavailable. Check permissions.",
                    "Micro indisponible. Vérifiez les autorisations.",
                    "Micro no disponible. Revisa los permisos.",
                ),
                kit,
            )
            .color(kit.c.danger.fg),
        );
    } else if m.enabled() && m.offset.is_none() {
        panel = panel.child(
            Button::new(lang.tr(
                "Calibrate microphone",
                "Calibrer le microphone",
                "Calibrar el micrófono",
            ))
            .variant(ButtonVariant::Outline)
            .on_press(|app: &mut App| app.audio.broadcast.monitor.start_calibration())
            .build(kit)
            .w_full()
            .key("room-calibration"),
        );
    } else if room.is_some_and(|v| v >= m.threshold) {
        panel = panel.child(
            ui::copy(
                lang.tr(
                    "Room limit reached",
                    "Seuil atteint en salle",
                    "Límite de sala alcanzado",
                ),
                kit,
            )
            .color(kit.c.danger.fg),
        );
    }
    panel = panel.child(
        gauge(
            &VOLUME_ICON,
            lang.tr("Output", "Sortie", "Salida"),
            m.peak,
            "dBFS",
            Some(0.0),
        )
        .help(lang.tr(
            "Broadcast peak before the system volume",
            "Crête de diffusion avant le volume système",
            "Pico de emisión antes del volumen del sistema",
        )),
    );
    let stats = &m.stats;
    let metric = |glyph: &'static Icon, label: &str, value: Option<f32>, unit: &str| {
        row()
            .w_frac(0.5)
            .center_y()
            .gap(5.0)
            .child(icon(glyph, 16.0).color(kit.c.text_muted))
            .child(
                text(value.map_or_else(|| "—".into(), |v| format!("{v:.0} {unit}")))
                    .font(kit.ty.ui_medium)
                    .color(kit.c.text_base),
            )
            .help(label)
    };
    panel
        .child(
            row()
                .w_full()
                .pt(3.0)
                .child(metric(
                    &CPU,
                    lang.tr("Processor", "Processeur", "Procesador"),
                    stats.cpu,
                    "%",
                ))
                .child(metric(&GPU, "GPU", stats.gpu, "%")),
        )
        .child(
            row()
                .w_full()
                .child(metric(&RAM, "RAM", stats.ram, "%"))
                .child(metric(
                    &TEMP,
                    lang.tr("CPU temperature", "Température CPU", "Temperatura CPU"),
                    stats.temperature,
                    "°C",
                )),
        )
}

pub(super) fn dialog(app: &App, step: MicDialog, layers: &mut Vec<El>) {
    let kit = &app.dialog_kit();
    let lang = app.language();
    let m = &app.audio.broadcast.monitor;
    let close = |app: &mut App| app.audio.broadcast.monitor.dialog = None;
    let title = if step == MicDialog::Settings {
        lang.tr(
            "Room sound level",
            "Niveau sonore de la salle",
            "Nivel sonoro de la sala",
        )
    } else {
        lang.tr(
            "Calibrate microphone",
            "Calibrer le microphone",
            "Calibrar el micrófono",
        )
    };
    let field = |label: &str, input: El| {
        row()
            .w_full()
            .center_y()
            .gap(12.0)
            .child(
                text(label)
                    .font(kit.ty.ui_medium)
                    .color(kit.c.text_base)
                    .grow(1.0)
                    .min_w(0.0)
                    .wrap(),
            )
            .child(input)
    };
    let mut body = col().padding(16.0).gap(14.0);
    let actions = row().w_full().justify_end().gap(8.0);
    let form = &app.field_kit(kit, Role::Form);
    let description = match step {
        MicDialog::Prepare => {
            body = body.child(ui::copy(lang.tr(
                "Place a sound level meter next to the microphone. Play music at a steady volume and wait for the reading to settle.",
                "Placez un sonomètre près du micro. Diffusez de la musique à volume constant et attendez que la mesure se stabilise.",
                "Coloca un sonómetro junto al micrófono. Pon música a volumen constante y espera a que se estabilice la lectura."
            ),kit))
            .child(ui::copy(m.name(),kit))
            .child(actions
                .child(ui::action(lang.tr("Later","Plus tard","Más tarde")).on_press(close).build(kit))
                .child(ui::action(lang.tr("Next","Suivant","Siguiente")).variant(ButtonVariant::Submit)
                    .on_press(|app: &mut App| app.audio.broadcast.monitor.dialog = Some(MicDialog::Measure))
                    .build(kit).key("room-next")));
            lang.tr(
                "1 of 2 · Set up the meter",
                "1 sur 2 · Préparer le sonomètre",
                "1 de 2 · Preparar el sonómetro",
            )
        }
        MicDialog::Measure => {
            let label = lang.tr(
                "Meter reading in dB(A)",
                "Valeur du sonomètre en dB(A)",
                "Lectura del sonómetro en dB(A)",
            );
            body = body.child(ui::copy(lang.tr(
                "Keep the volume steady. Enter the number on the meter to estimate the sound level in the room.",
                "Gardez le même volume. Saisissez le nombre affiché par le sonomètre pour estimer le niveau sonore de la salle.",
                "Mantén el mismo volumen. Introduce el número del sonómetro para estimar el nivel sonoro de la sala."
            ),kit))
            .child(field(label,rune_kit::TextInput::new(&m.reference).label(label).width(Some(108.0))
                .on_edit(|app: &mut App| &mut app.audio.broadcast.monitor.reference)
                .build(form).key("room-reference")))
            .children(m.raw.is_none().then(|| ui::copy(lang.tr("Waiting for sound","En attente de son","Esperando sonido"),kit)))
            .children((!m.reference.text.is_empty() && m.reading().is_none()).then(|| ui::copy(lang.tr(
                "Enter a number from 20 to 140.","Saisissez un nombre entre 20 et 140.","Introduce un número entre 20 y 140."
            ),kit).color(kit.c.danger.fg)))
            .child(actions
                .child(ui::action(lang.tr("Back","Retour","Atrás"))
                    .on_press(|app: &mut App| app.audio.broadcast.monitor.dialog = Some(MicDialog::Prepare)).build(kit))
                .child(ui::action(lang.tr("Calibrate","Calibrer","Calibrar")).variant(ButtonVariant::Submit)
                    .disabled(m.raw.is_none() || m.reading().is_none())
                    .on_press(|app: &mut App| {
                        if let Ok((_,settings)) = &app.catalog {
                            let b = &mut app.audio.broadcast;
                            if let Err(error) = b.monitor.calibrate(settings) { b.error = Some(error.to_string()); }
                        }
                    }).build(kit).key("room-calibrate")));
            lang.tr(
                "2 of 2 · Enter the reading",
                "2 sur 2 · Reporter la mesure",
                "2 de 2 · Introducir la lectura",
            )
        }
        MicDialog::Settings => {
            let label = lang.tr(
                "Alert threshold in dB(A)",
                "Seuil d’alerte en dB(A)",
                "Umbral de alerta en dB(A)",
            );
            body = body
                .child(field(
                    label,
                    NumberField::new(&m.limit_field)
                        .integer()
                        .stepper(true)
                        .range(40.0..=120.0)
                        .width(Some(108.0))
                        .label(label)
                        .on_edit(|app: &mut App| &mut app.audio.broadcast.monitor.limit_field)
                        .on_commit(|app: &mut App, value| {
                            let b = &mut app.audio.broadcast;
                            if let (Some(value), Ok((_, settings))) = (value, &app.catalog) {
                                match settings.write("room_threshold", &value.to_string()) {
                                    Ok(()) => b.monitor.threshold = value as f32,
                                    Err(error) => b.error = Some(error.to_string()),
                                }
                            }
                            b.monitor
                                .limit_field
                                .set_value(Some(b.monitor.threshold.into()));
                        })
                        .build(form)
                        .key("room-threshold"),
                ))
                .child(ui::copy(
                    lang.tr(
                        "Recalibrate if you change the microphone input volume.",
                        "Recalibrez le micro si vous modifiez son volume d’entrée.",
                        "Vuelve a calibrar si cambias el volumen de entrada del micrófono.",
                    ),
                    kit,
                ))
                .child(
                    actions
                        .child(
                            ui::action(lang.tr("Recalibrate", "Recalibrer", "Recalibrar"))
                                .on_press(|app: &mut App| {
                                    app.audio.broadcast.monitor.start_calibration()
                                })
                                .build(kit),
                        )
                        .child(ui::action(lang.close()).on_press(close).build(kit)),
                );
            m.name()
        }
    };
    Dialog::new("room-wizard", title)
        .open(true)
        .width(440.0)
        .fit()
        .description(description)
        .close_label(lang.close())
        .on_close(close)
        .child(body)
        .build(kit, layers);
}
