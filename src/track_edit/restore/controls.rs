use super::*;
use music::{Settings as Effects, Strength};
use rune_kit::Slider;

struct Control {
    key: &'static str,
    title: [&'static str; 3],
    help: [&'static str; 3],
    parameter: fn(&mut Effects) -> &mut u8,
}

const CLEANUP: [Control; 6] = [
    Control {
        key: "restore-declip",
        title: [
            "Clipping repair",
            "Réparation de la saturation",
            "Reparación de la saturación",
        ],
        help: [
            "Repair clipped peaks.",
            "Atténue la distorsion des pics écrêtés.",
            "Reduce la distorsión de los picos recortados.",
        ],
        parameter: |s| &mut s.cleanup.declip,
    },
    Control {
        key: "restore-clicks",
        title: ["Clicks", "Craquements", "Chasquidos"],
        help: [
            "Reduce clicks and small pops.",
            "Atténue les clics et les petits chocs.",
            "Atenúa clics y pequeños golpes.",
        ],
        parameter: |s| &mut s.cleanup.clicks,
    },
    Control {
        key: "restore-hiss",
        title: ["Hiss", "Souffle", "Siseo"],
        help: [
            "Reduce the spectral noise floor.",
            "Réduit le bruit de fond spectral.",
            "Reduce el ruido de fondo espectral.",
        ],
        parameter: |s| &mut s.cleanup.hiss,
    },
    Control {
        key: "restore-rumble",
        title: [
            "Rumble reduction",
            "Réduction du grondement",
            "Reducción del retumbo",
        ],
        help: [
            "Cut low turntable vibrations.",
            "Coupe les vibrations très graves de la platine.",
            "Filtra las vibraciones graves del tocadiscos.",
        ],
        parameter: |s| &mut s.cleanup.rumble,
    },
    Control {
        key: "restore-treble",
        title: ["Treble cut", "Coupe des aigus", "Recorte de agudos"],
        help: [
            "Reduce surface noise; 0% disables the filter.",
            "Réduit le bruit de surface ; 0 % désactive le filtre.",
            "Reduce el ruido de superficie; 0 % desactiva el filtro.",
        ],
        parameter: |s| &mut s.cleanup.treble_cut,
    },
    Control {
        key: "restore-metallic",
        title: [
            "Metallic sound reduction",
            "Atténuer le son métallique",
            "Atenuar el sonido metálico",
        ],
        help: [
            "Soften resonant bands; 0% disables correction.",
            "Adoucit les bandes résonantes ; 0 % désactive la correction.",
            "Suaviza las bandas resonantes; 0 % desactiva la corrección.",
        ],
        parameter: |s| &mut s.cleanup.metallic,
    },
];
const MODERN: [Control; 2] = [
    Control {
        key: "restore-presence",
        title: ["Presence", "Présence", "Presencia"],
        help: [
            "Bring instruments forward and reduce low mids.",
            "Fait ressortir les instruments et allège les bas médiums.",
            "Destaca los instrumentos y atenúa los medios graves.",
        ],
        parameter: |s| &mut s.clarity,
    },
    Control {
        key: "restore-compression",
        title: ["Compression", "Compression", "Compresión"],
        help: [
            "Gently narrow level differences.",
            "Resserre doucement les écarts de niveau.",
            "Reduce suavemente las diferencias de nivel.",
        ],
        parameter: |s| &mut s.compression,
    },
];
pub(super) fn apply_recommendation(
    current: &mut Effects,
    mut previous: Effects,
    mut proposal: Effects,
) {
    for c in CLEANUP.iter().chain(&MODERN) {
        let value = (c.parameter)(current);
        if *value == *(c.parameter)(&mut previous) {
            *value = *(c.parameter)(&mut proposal);
        }
    }
    if current.cleanup.hum == previous.cleanup.hum {
        current.cleanup.hum = proposal.cleanup.hum;
    }
    if current.cleanup.auto_mono == previous.cleanup.auto_mono {
        current.cleanup.auto_mono = proposal.cleanup.auto_mono;
    }
    current.cleanup.strength = proposal.cleanup.strength;
}

fn slider(app: &App, control: &'static Control, mut settings: Effects, mut preset: Effects) -> El {
    let l = app.language();
    let kit = &app.dialog_kit();
    let [en, fr, es] = control.title;
    let title = l.tr(en, fr, es);
    let [en, fr, es] = control.help;
    let param = control.parameter;
    let value = *param(&mut settings);
    let recommended = *param(&mut preset);
    let mut caption = format!("{title}   {value} %");
    if recommended != value {
        caption.push_str(&format!(
            "   ({} : {recommended} %)",
            l.tr("Preset", "Préréglage", "Preajuste")
        ));
    }
    col()
        .gap(2.)
        .child(
            text(caption)
                .font(kit.ty.body_medium)
                .color(kit.c.text_base),
        )
        .child(ui::copy(l.tr(en, fr, es), kit).wrap())
        .child(
            Slider::new(control.key, f32::from(value))
                .range(0.0..=100.0)
                .step(1.)
                .width(440.)
                .label(title)
                .hide_label()
                .value_text(format!("{value} %"))
                .on_change(move |a: &mut App, v, _| {
                    if let Some(f) = &mut a.music.track_form {
                        *param(&mut f.restoration.settings) = v.round() as u8;
                    }
                })
                .build(kit),
        )
        .into()
}
fn strength(level: Strength, l: Language) -> &'static str {
    match level {
        Strength::Light => l.tr("Light", "Léger", "Suave"),
        Strength::Medium => l.tr("Medium", "Moyen", "Medio"),
        Strength::Strong => l.tr("Strong", "Fort", "Intenso"),
    }
}
fn selected(yes: bool) -> ButtonVariant {
    if yes {
        ButtonVariant::Neutral
    } else {
        ButtonVariant::Outline
    }
}

pub(super) fn settings(app: &App, state: &State) -> El {
    let l = app.language();
    let kit = &app.dialog_kit();
    let s = state.settings;
    let level = s.cleanup.strength;
    let preset = state.preset(level);
    let header = |v: &str| text(v).font(kit.ty.body_medium).color(kit.c.text_base);
    let enabled = app
        .catalog
        .as_ref()
        .is_ok_and(|(_, settings)| settings.local_ai() == Some(true));
    let ai = enabled && models::installed();
    let availability = if !enabled {
        l.tr(
            "Signal analysis is available. You can enable local AI in Settings → Local models.",
            "L’analyse du signal est disponible. Tu peux activer l’IA locale dans Paramètres → Modèles locaux.",
            "El análisis de señal está disponible. Puedes activar la IA local en Ajustes → Modelos locales.",
        )
    } else if ai {
        l.tr(
            "Local models ready: BEATs and SQUIM.",
            "Modèles locaux disponibles : BEATs et SQUIM.",
            "Modelos locales disponibles: BEATs y SQUIM.",
        )
    } else {
        l.tr("Download and install BEATs and SQUIM (393 MB plus Python dependencies) for local AI diagnosis. Signal analysis is already available.", "Téléchargez et installez BEATs et SQUIM (393 Mo, plus les dépendances Python) pour le diagnostic IA local. L’analyse du signal est déjà disponible.", "Descarga e instala BEATs y SQUIM (393 MB más las dependencias de Python) para el diagnóstico local con IA. El análisis de señal ya está disponible.")
    };
    let diagnose = if ai {
        l.tr(
            "Run AI diagnosis",
            "Lancer le diagnostic IA",
            "Iniciar diagnóstico con IA",
        )
    } else {
        l.tr("Analyze signal", "Analyser le signal", "Analizar la señal")
    };
    let repair = state
        .analysis
        .as_ref()
        .is_some_and(|a| a.model_error.is_some());
    let mut panel = col()
        .gap(10.)
        .child(header(l.tr(
            "Track diagnosis",
            "Diagnostic du morceau",
            "Diagnóstico del tema",
        )))
        .child(ui::copy(availability, kit).wrap())
        .child(
            row()
                .gap(8.)
                .flex_wrap()
                .child(
                    ui::action(diagnose)
                        .on_press(|a| start(a, Task::Diagnose))
                        .build(kit),
                )
                .children((enabled && (!ai || repair)).then(|| {
                    ui::action(l.tr(
                        "Download and install AI models",
                        "Télécharger et installer les modèles IA",
                        "Descargar e instalar los modelos de IA",
                    ))
                    .on_press(|a| start(a, Task::Install))
                    .build(kit)
                })),
        );
    if let Some(a) = &state.analysis {
        let method = if a.used_models {
            l.tr(
                "AI and signal analysis",
                "IA et analyse du signal",
                "IA y análisis de señal",
            )
        } else {
            l.tr("Signal analysis", "Analyse du signal", "Análisis de señal")
        };
        panel = panel.child(ui::copy(
            format!(
                "{method} · {} : {}",
                l.tr("Recommended", "Recommandé", "Recomendado"),
                strength(a.music_recommended, l)
            ),
            kit,
        ));
        if a.model_error.is_some() {
            panel=panel.child(ui::copy(l.tr("Local inference failed; recommendations use signal measurements.","L’inférence locale a échoué ; les propositions utilisent les mesures du signal.","Falló la inferencia local; las propuestas usan mediciones de señal."),kit));
        }
        if a.findings.is_empty() {
            panel = panel.child(ui::copy(
                l.tr(
                    "No significant defect detected.",
                    "Aucun défaut notable détecté.",
                    "No se detectaron defectos significativos.",
                ),
                kit,
            ));
        }
        panel = panel.children(a.findings.iter().map(|f| ui::copy(f, kit).wrap()));
    }
    panel
        .child(header(l.tr(
            "Music restoration",
            "Restauration musicale",
            "Restauración musical",
        )))
        .child(row().gap(6.).children(diagnostic::LEVELS.map(|v| {
            ui::action(strength(v, l))
                .variant(selected(v == level))
                .on_press(move |a: &mut App| {
                    if let Some(f) = &mut a.music.track_form {
                        f.restoration.settings = f.restoration.preset(v);
                    }
                })
                .build(kit)
        })))
        .children(CLEANUP.iter().map(|c| slider(app, c, s, preset)))
        .child(
            Switch::new(s.cleanup.auto_mono)
                .standard()
                .label(l.tr("Automatic mono", "Mono automatique", "Mono automático"))
                .on_toggle(|a: &mut App| {
                    if let Some(f) = &mut a.music.track_form {
                        f.restoration.settings.cleanup.auto_mono ^= true;
                    }
                })
                .build(kit),
        )
        .child(header(l.tr(
            "Electrical hum",
            "Ronflement électrique",
            "Zumbido eléctrico",
        )))
        .child(row().gap(6.).children(
            [(0, l.tr("Off", "Non", "No")), (50, "50 Hz"), (60, "60 Hz")].map(|(hz, label)| {
                ui::action(label)
                    .variant(selected(s.cleanup.hum == hz))
                    .on_press(move |a: &mut App| {
                        if let Some(f) = &mut a.music.track_form {
                            f.restoration.settings.cleanup.hum = hz;
                        }
                    })
                    .build(kit)
            }),
        ))
        .child(header(l.tr(
            "Modern version",
            "Rendu moderne",
            "Versión moderna",
        )))
        .children(MODERN.iter().map(|c| slider(app, c, s, preset)))
        .child(
            Switch::new(s.stereo)
                .standard()
                .label(l.tr(
                    "Light stereo for mono",
                    "Stéréo légère sur le mono",
                    "Estéreo suave para mono",
                ))
                .on_toggle(|a: &mut App| {
                    if let Some(f) = &mut a.music.track_form {
                        f.restoration.settings.stereo ^= true;
                    }
                })
                .build(kit),
        )
        .child(
            ui::action(l.tr(
                "Restore preset",
                "Rétablir les réglages",
                "Restablecer ajustes",
            ))
            .disabled(s == preset)
            .on_press(move |a: &mut App| {
                if let Some(f) = &mut a.music.track_form {
                    f.restoration.settings = preset;
                }
            })
            .build(kit),
        )
        .child(
            ui::action(l.tr(
                "Create Faithful and Modern versions",
                "Créer les rendus Fidèle et Moderne",
                "Crear versiones Fiel y Moderna",
            ))
            .variant(ButtonVariant::Submit)
            .on_press(|a| start(a, Task::Render))
            .build(kit),
        )
        .into()
}
