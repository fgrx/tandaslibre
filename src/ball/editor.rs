use super::*;
use crate::ui;
use rune::{col, icon, row, text, El, Icon, ScrollSpec, TextEdit};
use rune_kit::{ButtonVariant, Checkbox, Dialog, Kit, Slider, TextInput};

const HELP: Icon = Icon::svg(
    "ball-help",
    r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><circle cx="12" cy="12" r="10"/><path d="M9 9a3 3 0 1 1 4.5 2.6C12.5 12.2 12 12.7 12 14M12 17v.1"/></svg>"#,
);

enum Page {
    Setup,
    Filters,
    Phases,
    Profile(i64, String),
    Report,
}
pub(super) struct Form {
    page: Page,
    plan: Plan,
    rank_help: [String; 4],
    folders: Vec<(i64, String)>,
    periods: Vec<Period>,
    index: usize,
    name: TextEdit,
    pub(super) error: Option<String>,
}
impl Form {
    fn select(&mut self, index: usize) {
        self.index = index;
        if let Some(ph) = self.plan.phases.get(index) {
            self.name = TextEdit::new(&ph.name);
        }
    }
    fn sync(&mut self) {
        if let Some(ph) = self.plan.phases.get_mut(self.index) {
            if !self.name.text.trim().is_empty() {
                ph.name = self.name.text.trim().into();
            }
        }
    }
}
fn edit(a: &mut App) -> &mut Form {
    a.audio.broadcast.ball.form.as_deref_mut().unwrap()
}
fn rank_help(s: &Settings) -> rusqlite::Result<[String; 4]> {
    let mut groups: [Vec<String>; 4] = Default::default();
    let mut query = s.db.prepare(
        "SELECT ranking,name FROM orchestras ORDER BY ranking IS NULL,name COLLATE NOCASE",
    )?;
    let mut rows = query.query([])?;
    while let Some(r) = rows.next()? {
        groups[rank_index(r.get(0)?)].push(r.get(1)?);
    }
    Ok(groups.map(|names| names.join(", ")))
}
fn open(a: &mut App, page: Page) {
    let l = a.language();
    let Ok((_, s)) = &a.catalog else { return };
    let plan = read::<Plan>(s, "ball.plan")
        .filter(Plan::valid)
        .unwrap_or_else(|| Plan::new(l));
    let periods = if let Page::Profile(id, name) = &page {
        profile(s, *id, name)
    } else {
        vec![]
    };
    let folders =
        s.db.prepare("SELECT id,name FROM tanda_folders ORDER BY name COLLATE NOCASE")
            .and_then(|mut q| q.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect())
            .unwrap_or_default();
    let mut f = Form {
        rank_help: if matches!(page, Page::Setup) {
            rank_help(s).unwrap_or_default()
        } else {
            Default::default()
        },
        plan,
        page,
        periods,
        folders,
        index: 0,
        name: TextEdit::default(),
        error: None,
    };
    f.select(0);
    a.audio.broadcast.ball.form = Some(Box::new(f));
}
fn close(a: &mut App) {
    a.audio.broadcast.ball.pending = None;
    a.audio.broadcast.ball.form = None;
    a.open_select = None;
}
fn label(a: &App) -> &'static str {
    let l = a.language();
    if a.audio.broadcast.entries.is_empty() {
        l.tr("Generate a set", "Générer un bal", "Generar una milonga")
    } else {
        l.tr("Add tandas", "Ajouter des tandas", "Añadir tandas")
    }
}
fn profile_label(l: Language) -> &'static str {
    l.tr("Musical profile", "Profil musical", "Perfil musical")
}
fn report_label(l: Language) -> &'static str {
    l.tr(
        "Generation details",
        "Explication de la génération",
        "Detalles de la generación",
    )
}
pub(crate) fn button(a: &App, k: &Kit) -> El {
    ui::action(label(a))
        .icon(&ui::BRAIN_ICON)
        .variant(ButtonVariant::Submit)
        .on_press(|a: &mut App| open(a, Page::Setup))
        .build(k)
        .w_full()
        .key("ball-open")
}
pub(crate) fn report_button(a: &App, k: &Kit) -> Option<El> {
    (!a.audio.broadcast.ball.report.is_empty()).then(|| {
        crate::appearance::Button::new(report_label(a.language()))
            .icon(&HELP)
            .variant(ButtonVariant::Outline)
            .on_press(|a: &mut App| open(a, Page::Report))
            .build(k)
            .px(3.)
            .w_full()
            .key("ball-report")
    })
}
pub(crate) fn profile_button(a: &App, id: i64) -> El {
    ui::action(profile_label(a.language()))
        .on_press(move |a: &mut App| {
            if let Ok((cat, _)) = &a.catalog {
                if let Some(o) = cat.orchestras.iter().find(|o| o.id == id) {
                    open(a, Page::Profile(id, o.name.clone()))
                }
            }
        })
        .build(&a.kit)
        .key("ball-profile")
}
fn line() -> El {
    row().w_full().center_y().flex_wrap().gap(6.)
}
fn stack() -> El {
    col().w_full().gap(10.)
}
fn heading(k: &Kit, title: impl Into<String>) -> El {
    let mut font = k.ty.body_medium;
    font.weight = 700.;
    font.size += 2.;
    row()
        .w_full()
        .center_y()
        .gap(12.)
        .pt(9.)
        .pb(3.)
        .child(
            text(title.into())
                .font(font)
                .color(k.c.text_base)
                .truncate(),
        )
        .child(col().grow(1.).h(1.).fill(k.c.text_muted.alpha(0.35)))
}
fn allocation(k: &Kit, title: &str, total: i32) -> El {
    let status = if total == 100 {
        "Total 100 %".to_string()
    } else {
        format!("{total} % / 100 %")
    };
    heading(k, title).child(caption(k, status).color(if total == 100 {
        k.c.text_muted
    } else {
        k.c.danger.fg
    }))
}
fn caption(k: &Kit, s: impl Into<String>) -> El {
    text(s.into())
        .font(k.ty.body_medium)
        .color(k.c.text_base)
        .wrap()
}
fn action(k: &Kit, label: &str, active: bool, change: impl Fn(&mut Form) + 'static) -> El {
    ui::action(label)
        .variant(if active {
            ButtonVariant::Contrast
        } else {
            ButtonVariant::Ghost
        })
        .on_press(move |a: &mut App| {
            a.open_select = None;
            let f = edit(a);
            f.error = None;
            f.sync();
            change(f);
        })
        .build(k)
}
fn range(
    k: &Kit,
    label: &str,
    v: i32,
    min: i32,
    max: i32,
    set: impl Fn(&mut Form, i32) + Copy + 'static,
) -> El {
    range_with_help(k, label, None, v, min, max, set)
}
fn range_with_help(
    k: &Kit,
    label: &str,
    help: Option<&str>,
    v: i32,
    min: i32,
    max: i32,
    set: impl Fn(&mut Form, i32) + Copy + 'static,
) -> El {
    let id = format!("ball-{label}");
    let year = max == 2100;
    let min = if year { 1899 } else { min };
    let apply = move |f: &mut Form, x: i32| {
        set(
            f,
            if year && x <= min {
                0
            } else {
                x.clamp(min, max)
            },
        )
    };
    let title = match help {
        Some(names) => row()
            .center_y()
            .gap(6.)
            .child(caption(k, label))
            .child(icon(&HELP, 16.).color(k.c.text_base).help(names)),
        None => caption(k, label),
    };
    line()
        .key(&id)
        .child(title.grow(1.).min_w(115.))
        .child(action(k, "−", false, move |f| apply(f, v - 1)).help(format!("− {label}")))
        .child(
            Slider::new(
                format!("{id}-slider"),
                (v.max(min) - min) as f32 / (max - min) as f32,
            )
            .width(138.)
            .label(label)
            .hide_label()
            .on_change_tx(move |a: &mut App, x, _, _| {
                apply(edit(a), min + (x * (max - min) as f32).round() as i32)
            })
            .build(k),
        )
        .child(action(k, "+", false, move |f| apply(f, v.max(min) + 1)).help(format!("+ {label}")))
        .child(
            caption(
                k,
                if year && v == 0 {
                    "—".into()
                } else {
                    v.to_string()
                },
            )
            .w(46.),
        )
}
fn check(k: &Kit, label: &'static str, v: bool, set: impl Fn(&mut Plan) + 'static) -> El {
    Checkbox::new(v)
        .label(label)
        .on_toggle(move |a: &mut App| set(&mut edit(a).plan))
        .build(k)
}
fn source(
    a: &App,
    k: &Kit,
    id: &'static str,
    label: &'static str,
    options: Vec<(i64, String)>,
    value: Option<i64>,
    popups: &mut Vec<El>,
    set: fn(&mut Plan, Option<i64>),
) -> El {
    let l = a.language();
    let names = std::iter::once(l.tr("All", "Tous", "Todos").into())
        .chain(options.iter().map(|o| o.1.clone()))
        .collect();
    let selected = if value.is_none() {
        Some(0)
    } else {
        options
            .iter()
            .position(|o| Some(o.0) == value)
            .map(|i| i + 1)
    };
    ui::filter_field(
        k,
        label,
        ui::search_select(
            a,
            id,
            label,
            names,
            selected,
            l.tr(
                "Source unavailable",
                "Source indisponible",
                "Fuente no disponible",
            ),
            move |a, i| {
                set(
                    &mut edit(a).plan,
                    i.checked_sub(1).and_then(|j| options.get(j)).map(|o| o.0),
                );
            },
        )
        .fill()
        .build(k, popups),
    )
}
fn setup(a: &App, k: &Kit, f: &Form, popups: &mut Vec<El>) -> El {
    let l = a.language();
    let p = &f.plan;
    let total = p.ranks.iter().sum::<i32>();
    let mut body = stack()
        .gap(6.)
        .child(
            heading(
                k,
                l.tr("Time to add", "Durée à ajouter", "Duración a añadir"),
            )
            .child(caption(k, format!("{} h {:02} min", p.hours, p.minutes))),
        )
        .child(range(
            k,
            l.tr("Hours", "Heures", "Horas"),
            p.hours,
            0,
            24,
            |f, v| f.plan.hours = v,
        ))
        .child(range(
            k,
            l.tr("Minutes", "Minutes", "Minutos"),
            p.minutes,
            0,
            59,
            |f, v| f.plan.minutes = v,
        ))
        .child(ui::copy(
            l.tr(
                "Only complete tandas are added. Allow 40 seconds per cortina.",
                "Seules des tandas entières sont ajoutées. L’estimation compte 40 s par cortina.",
                "Solo se añaden tandas completas. Se estiman 40 s por cortina.",
            ),
            k,
        ))
        .child(allocation(
            k,
            l.tr(
                "Tandas by orchestra group",
                "Répartition par groupe d’orchestres",
                "Tandas por grupo de orquestas",
            ),
            total,
        ));
    let ranks = [
        l.tr("A: Main (%)", "A : principaux (%)", "A: principales (%)"),
        l.tr(
            "B: Secondary (%)",
            "B : secondaires (%)",
            "B: secundarias (%)",
        ),
        l.tr(
            "C: Complementary (%)",
            "C : complémentaires (%)",
            "C: complementarias (%)",
        ),
        l.tr(
            "D: Discoveries (%)",
            "D : découvertes (%)",
            "D: descubrimientos (%)",
        ),
    ];
    for (i, v) in p.ranks.iter().enumerate() {
        body = body.child(range_with_help(
            k,
            ranks[i],
            Some(&f.rank_help[i]),
            *v,
            0,
            100,
            move |f, v| f.plan.ranks[i] = v,
        ));
    }
    body = body
        .child(heading(
            k,
            l.tr("Tracks per tanda", "Morceaux par tanda", "Temas por tanda"),
        ))
        .child(ui::copy(
            l.tr(
                "Cycle: 2 tango tandas, 1 vals, 2 tango, 1 milonga",
                "Cycle : 2 tandas de tango, 1 de valse, 2 de tango, 1 de milonga",
                "Ciclo: 2 tandas de tango, 1 de vals, 2 de tango, 1 de milonga",
            ),
            k,
        ));
    for (i, v) in p.sizes.iter().enumerate() {
        body = body.child(range(
            k,
            ["Tango", l.tr("Vals", "Valse", "Vals"), "Milonga"][i],
            *v as i32,
            2,
            8,
            move |f, v| f.plan.sizes[i] = v as usize,
        ));
    }
    body = body
        .child(heading(
            k,
            l.tr("Tanda source", "Source des tandas", "Origen de las tandas"),
        ))
        .child(
            line().children(
                [
                    (1, l.tr("Saved", "Préfaites", "Guardadas")),
                    (2, l.tr("Generated", "Générées", "Generadas")),
                    (0, l.tr("Both", "Les deux", "Ambas")),
                ]
                .into_iter()
                .map(|(i, name)| action(k, name, p.mode == i, move |f| f.plan.mode = i)),
            ),
        );
    if p.mode != 2 {
        body = body.child(source(
            a,
            k,
            "ball-folder",
            l.tr("Tanda folder", "Dossier de tandas", "Carpeta de tandas"),
            f.folders.clone(),
            p.folder,
            popups,
            |p, v| p.folder = v,
        ));
    }
    body = body.child(source(
        a,
        k,
        "ball-cortinas",
        l.tr(
            "Cortina playlist",
            "Playlist de cortinas",
            "Lista de cortinas",
        ),
        a.music
            .playlists()
            .filter(|x| x.is_cortina)
            .map(|x| (x.id, x.name.clone()))
            .collect(),
        p.playlist,
        popups,
        |p, v| p.playlist = v,
    ));
    body = body.child(heading(
        k,
        l.tr("End of the set", "Fin du bal", "Final de la milonga"),
    ));
    if !a.audio.broadcast.entries.is_empty() {
        body = body.child(
            line()
                .child(action(
                    k,
                    l.tr("Continue", "Continuer le bal", "Continuar"),
                    !p.closing,
                    |f| {
                        f.plan.closing = false;
                        f.plan.finale = false
                    },
                ))
                .child(action(
                    k,
                    l.tr("Prepare closing", "Préparer la fin", "Preparar el cierre"),
                    p.closing,
                    |f| f.plan.closing = true,
                )),
        );
    }
    body.child(check(
        k,
        l.tr(
            "End with La Cumparsita",
            "Terminer par La Cumparsita",
            "Terminar con La Cumparsita",
        ),
        p.finale,
        |p| {
            p.finale = !p.finale;
            p.closing = p.finale
        },
    ))
}
fn filters(l: Language, k: &Kit, p: &Plan) -> El {
    stack()
        .child(ui::copy(
            l.tr(
                "0 disables a minimum or history filter. A dash means no year limit.",
                "0 désactive un seuil ou l’exclusion récente. Un tiret indique une année libre.",
                "0 desactiva un mínimo o la exclusión reciente. Un guion indica un año libre.",
            ),
            k,
        ))
        .child(range(
            k,
            l.tr("Minimum rating", "Note minimale", "Nota mínima"),
            p.rating,
            0,
            5,
            |f, v| f.plan.rating = v,
        ))
        .child(range(
            k,
            l.tr(
                "Minimum sound quality",
                "Qualité sonore minimale",
                "Calidad mínima",
            ),
            p.quality,
            0,
            5,
            |f, v| f.plan.quality = v,
        ))
        .child(range(
            k,
            l.tr("From", "À partir de", "Desde"),
            p.from,
            0,
            2100,
            |f, v| f.plan.from = v,
        ))
        .child(range(
            k,
            l.tr("To", "Jusqu’à", "Hasta"),
            p.to,
            0,
            2100,
            |f, v| f.plan.to = v,
        ))
        .child(range(
            k,
            l.tr(
                "Days since last play",
                "Jours depuis la dernière diffusion",
                "Días desde la última difusión",
            ),
            p.days,
            0,
            365,
            |f, v| f.plan.days = v,
        ))
        .child(check(
            k,
            l.tr(
                "Include unrated tracks",
                "Inclure les morceaux non notés",
                "Incluir temas sin nota",
            ),
            p.unrated,
            |p| p.unrated = !p.unrated,
        ))
        .child(check(
            k,
            l.tr(
                "Include modern orchestras",
                "Inclure les orchestres modernes",
                "Incluir orquestas modernas",
            ),
            p.modern,
            |p| p.modern = !p.modern,
        ))
        .child(check(
            k,
            l.tr(
                "Prefer top ratings",
                "Privilégier les meilleures notes",
                "Preferir las mejores notas",
            ),
            p.prefer,
            |p| p.prefer = !p.prefer,
        ))
        .child(range(
            k,
            l.tr(
                "Discoveries → Classics",
                "Découvertes → Classiques",
                "Descubrimientos → Clásicos",
            ),
            p.classics,
            0,
            100,
            |f, v| f.plan.classics = v,
        ))
}
fn traits(l: Language) -> [&'static str; 7] {
    [
        l.tr("Energy", "Énergie", "Energía"),
        l.tr("Rhythm", "Rythmique", "Ritmo"),
        l.tr("Melody", "Mélodique", "Melodía"),
        l.tr("Romance", "Romantisme", "Romanticismo"),
        l.tr("Drama", "Intensité dramatique", "Dramatismo"),
        l.tr(
            "Ease of dancing",
            "Facilité à danser",
            "Facilidad para bailar",
        ),
        l.tr("Complexity", "Complexité musicale", "Complejidad musical"),
    ]
}
fn periods(l: Language, k: &Kit, f: &Form, name: &str) -> El {
    let mut body = stack()
        .child(caption(k, name))
        .child(ui::copy(
            l.tr(
                "Suggested values · 1 low, 5 high. Unlisted years are neutral.",
                "Valeurs indicatives · 1 faible, 5 élevé. Les années non couvertes sont neutres.",
                "Valores orientativos · 1 bajo, 5 alto. Los años sin perfil son neutros.",
            ),
            k,
        ))
        .child(line().children(f.periods.iter().enumerate().map(|(i, p)| {
            action(
                k,
                &format!("{}–{}", p.from, p.to),
                i == f.index,
                move |f| f.index = i,
            )
        })));
    if let Some(p) = f.periods.get(f.index) {
        body = body
            .child(range(
                k,
                l.tr("From", "De", "Desde"),
                p.from,
                0,
                2100,
                |f, v| f.periods[f.index].from = v.max(1900),
            ))
            .child(range(
                k,
                l.tr("To", "À", "Hasta"),
                p.to,
                0,
                2100,
                |f, v| f.periods[f.index].to = v.max(1900),
            ));
        for (i, label) in traits(l).iter().enumerate() {
            let help = [
                l.tr(
                    "Calm to explosive",
                    "Calme à explosive",
                    "Tranquila a explosiva",
                ),
                l.tr(
                    "Subtle to strong beat",
                    "Pulsation discrète à marquée",
                    "Pulso sutil a marcado",
                ),
                l.tr(
                    "Subtle to prominent melody",
                    "Mélodie discrète à dominante",
                    "Melodía sutil a dominante",
                ),
                l.tr(
                    "Restrained to romantic",
                    "Sobre à très romantique",
                    "Sobrio a romántico",
                ),
                l.tr("Light to intense", "Légère à intense", "Ligera a intensa"),
                l.tr(
                    "Demanding to easy",
                    "Exigeante à très facile",
                    "Exigente a muy fácil",
                ),
                l.tr(
                    "Predictable to complex",
                    "Prévisible à complexe",
                    "Previsible a compleja",
                ),
            ][i];
            body = body.child(
                range(k, label, p.traits[i], 1, 5, move |f, v| {
                    f.periods[f.index].traits[i] = v
                })
                .help(help),
            );
        }
    }
    let name = name.to_owned();
    body.child(
        line()
            .child(action(
                k,
                l.tr("Add period", "Ajouter une période", "Añadir período"),
                false,
                |f| {
                    let from = f
                        .periods
                        .iter()
                        .map(|p| p.to + 1)
                        .max()
                        .unwrap_or(1930)
                        .min(2100);
                    f.index = f.periods.len();
                    f.periods.push(Period {
                        from,
                        to: (from + 9).min(2100),
                        traits: [3; 7],
                    });
                },
            ))
            .children((!f.periods.is_empty()).then(|| {
                action(k, l.tr("Remove", "Supprimer", "Eliminar"), false, |f| {
                    f.periods.remove(f.index);
                    f.index = 0;
                })
            }))
            .child(action(
                k,
                l.tr(
                    "Restore defaults",
                    "Restaurer les valeurs",
                    "Restaurar valores",
                ),
                false,
                move |f| {
                    f.periods = defaults(&name);
                    f.index = 0;
                },
            )),
    )
}
fn phase_columns(time: El, name: El, share: El, energy: El) -> El {
    row()
        .w_full()
        .center_y()
        .gap(10.)
        .child(time.w(112.))
        .child(name.grow(1.).min_w(0.).truncate())
        .child(share.w(66.))
        .child(energy.w(80.))
}
fn schedule(l: Language, k: &Kit, f: &Form) -> El {
    let mins = f.plan.hours * 60 + f.plan.minutes;
    let clock = |m: i32| format!("{}:{:02}", m / 60, m % 60);
    let mut time = 0;
    col()
        .w_full()
        .gap(2.)
        .child(
            phase_columns(
                ui::copy(
                    l.tr("Time (h:min)", "Créneau (h:min)", "Horario (h:min)"),
                    k,
                ),
                ui::copy(l.tr("Phase", "Phase", "Fase"), k),
                ui::copy(l.tr("Share", "Part", "Parte"), k),
                ui::copy(traits(l)[0], k),
            )
            .px(8.)
            .pb(3.),
        )
        .children(f.plan.phases.iter().enumerate().map(|(i, p)| {
            let start = clock(time * mins / 100);
            time += p.share;
            let span = format!("{start} – {}", clock(time * mins / 100));
            let name = p.name.clone();
            let share = format!("{} %", p.share);
            let energy = p.energy;
            let label = format!("{span} · {name} · {share} · {} {energy}/5", traits(l)[0]);
            ui::action(&label)
                .variant(if i == f.index {
                    ButtonVariant::Contrast
                } else {
                    ButtonVariant::Ghost
                })
                .label_with(move |font, ink| {
                    let cell = |s: String| text(s).font(font).color(ink);
                    phase_columns(
                        cell(span),
                        cell(name),
                        cell(share),
                        row()
                            .center_y()
                            .gap(6.)
                            .child(row().gap(2.).children((0..5).map(|j| {
                                col().w(6.).h(10.).radius(1.).fill(if j < energy {
                                    ink
                                } else {
                                    ink.alpha(0.2)
                                })
                            })))
                            .child(cell(format!("{energy}/5"))),
                    )
                })
                .help(label)
                .on_press(move |a: &mut App| {
                    a.open_select = None;
                    let f = edit(a);
                    f.error = None;
                    f.sync();
                    f.select(i);
                })
                .build(k)
                .px(8.)
                .w_full()
                .key(format!("ball-phase-{i}"))
        }))
}
fn phases(l: Language, k: &Kit, f: &Form) -> El {
    let idx = f.index;
    let list = &f.plan.phases;
    let ph = &list[idx];
    let total = list.iter().map(|p| p.share).sum::<i32>();
    let names = [
        l.tr("Balanced", "Équilibré", "Equilibrado"),
        l.tr("Traditional", "Traditionnel", "Tradicional"),
        l.tr("Energetic", "Énergique", "Enérgico"),
        l.tr("Romantic", "Romantique", "Romántico"),
        l.tr("Beginners", "Débutants", "Principiantes"),
    ];
    let body = stack()
        .gap(6.)
        .child(heading(
            k,
            l.tr("Presets", "Préréglages", "Ajustes predefinidos"),
        ))
        .child(line().children(names.into_iter().enumerate().map(|(i, s)| {
            action(k, s, false, move |f| {
                f.plan.phases = preset(l, i);
                f.select(0)
            })
        })))
        .child(allocation(
            k,
            l.tr(
                "Set timeline",
                "Déroulement du bal",
                "Desarrollo de la milonga",
            ),
            total,
        ))
        .child(ui::copy(
            l.tr(
                "Select a phase to edit it below.",
                "Sélectionnez une phase pour la modifier ci-dessous.",
                "Selecciona una fase para editarla abajo.",
            ),
            k,
        ))
        .child(schedule(l, k, f))
        .child(
            heading(
                k,
                format!(
                    "{} {} · {}",
                    l.tr("Phase", "Phase", "Fase"),
                    idx + 1,
                    ph.name
                ),
            )
            .key(format!("ball-phase-editor-{idx}")),
        )
        .child(
            line()
                .child(
                    TextInput::new(&f.name)
                        .label(l.tr("Phase", "Phase", "Fase"))
                        .width(Some(180.))
                        .on_edit(|a: &mut App| &mut edit(a).name)
                        .build(k)
                        .key("phase-name"),
                )
                .children((idx > 0).then(|| {
                    action(k, "↑", false, move |f| {
                        f.plan.phases.swap(idx, idx - 1);
                        f.select(idx - 1)
                    })
                    .help(l.tr(
                        "Move earlier",
                        "Avancer cette phase",
                        "Adelantar esta fase",
                    ))
                }))
                .children((idx + 1 < list.len()).then(|| {
                    action(k, "↓", false, move |f| {
                        f.plan.phases.swap(idx, idx + 1);
                        f.select(idx + 1)
                    })
                    .help(l.tr(
                        "Move later",
                        "Reculer cette phase",
                        "Retrasar esta fase",
                    ))
                }))
                .children((ph.share > 1).then(|| {
                    action(k, l.tr("Split", "Diviser", "Dividir"), false, move |f| {
                        let mut new = f.plan.phases[idx].clone();
                        new.share /= 2;
                        new.name.push_str(" 2");
                        f.plan.phases[idx].share -= new.share;
                        f.plan.phases.insert(idx + 1, new);
                        f.select(idx + 1)
                    })
                }))
                .children((list.len() > 1).then(|| {
                    action(
                        k,
                        l.tr("Remove", "Supprimer", "Eliminar"),
                        false,
                        move |f| {
                            let old = f.plan.phases.remove(idx);
                            f.plan.phases[idx.saturating_sub(1)].share += old.share;
                            f.select(idx.saturating_sub(1))
                        },
                    )
                })),
        )
        .child(range(
            k,
            l.tr(
                "Share of set (%)",
                "Part de la durée du bal (%)",
                "Parte de la milonga (%)",
            ),
            ph.share,
            1,
            100,
            move |f, v| f.plan.phases[idx].share = v,
        ))
        .child(range(k, traits(l)[0], ph.energy, 1, 5, move |f, v| {
            f.plan.phases[idx].energy = v
        }))
        .child(range(
            k,
            l.tr("Classics (%)", "Part de classiques (%)", "Clásicos (%)"),
            ph.classics,
            0,
            100,
            move |f, v| f.plan.phases[idx].classics = v,
        ))
        .child(heading(
            k,
            l.tr(
                "Preferred recording years",
                "Années d’enregistrement à privilégier",
                "Años de grabación preferidos",
            ),
        ))
        .child(range(
            k,
            l.tr("From year", "À partir de", "Desde"),
            ph.from,
            0,
            2100,
            move |f, v| f.plan.phases[idx].from = v,
        ))
        .child(range(
            k,
            l.tr("Through year", "Jusqu’à", "Hasta"),
            ph.to,
            0,
            2100,
            move |f, v| f.plan.phases[idx].to = v,
        ))
        .child(heading(
            k,
            l.tr(
                "Preferred tracks",
                "Morceaux à privilégier",
                "Temas a priorizar",
            ),
        ))
        .child(
            line().children(
                [
                    l.tr("No preference", "Sans préférence", "Sin preferencia"),
                    l.tr("Instrumental", "Instrumentaux", "Instrumentales"),
                    l.tr("With vocals", "Chantés", "Cantados"),
                ]
                .into_iter()
                .enumerate()
                .map(|(i, name)| {
                    action(k, name, ph.voice == i, move |f| {
                        f.plan.phases[idx].voice = i
                    })
                }),
            ),
        );
    let styles = [
        l.tr(
            "Alternate rhythm and melody",
            "Alterner rythme et mélodie",
            "Alternar ritmo y melodía",
        ),
        l.tr("Rhythmic", "Rythmique", "Rítmico"),
        l.tr("Melodic", "Mélodique", "Melódico"),
        l.tr("Romantic", "Romantique", "Romántico"),
        l.tr("Dramatic", "Dramatique", "Dramático"),
        l.tr("Easy to dance to", "Facile à danser", "Fácil de bailar"),
    ];
    body.child(heading(
        k,
        l.tr(
            "Preferred musical style",
            "Style musical à privilégier",
            "Estilo musical preferido",
        ),
    ))
    .child(line().children(styles.iter().enumerate().map(|(i, name)| {
        action(k, name, ph.style == i, move |f| {
            f.plan.phases[idx].style = i
        })
    })))
}
fn submit(a: &mut App) {
    let l = a.language();
    let f = edit(a);
    f.sync();
    f.error = None;
    match f.page {
        Page::Report => close(a),
        Page::Profile(id, _) => {
            let mut rows = f.periods.clone();
            rows.sort_by_key(|r| r.from);
            if rows.iter().any(|r| r.to < r.from) || rows.windows(2).any(|w| w[0].to >= w[1].from) {
                f.error = Some(
                    l.tr(
                        "Check dates and overlaps",
                        "Vérifie les dates et les chevauchements",
                        "Revisa fechas y solapamientos",
                    )
                    .into(),
                );
                return;
            }
            if let Ok((_, s)) = &a.catalog {
                match save(s, &format!("ball.profile.{id}"), &rows) {
                    Ok(()) => close(a),
                    Err(e) => edit(a).error = Some(e.to_string()),
                }
            }
        }
        _ => {
            let plan = f.plan.clone();
            if let Err(e) = launch(a, plan) {
                edit(a).error = Some(e.to_string())
            }
        }
    }
}
pub(crate) fn dialog(a: &App, layers: &mut Vec<El>) {
    let state = &a.audio.broadcast.ball;
    let Some(f) = state.form.as_deref() else {
        return;
    };
    let k = &a.dialog_kit();
    let l = a.language();
    let mut popups = vec![];
    let busy = state.pending.is_some();
    let mut tabs = None;
    let (title, mut body, confirm, invalid) = match &f.page {
        Page::Report => (
            report_label(l),
            stack().children(state.report.iter().map(|s| ui::copy(s, k))),
            l.close(),
            false,
        ),
        Page::Profile(_, name) => (
            profile_label(l),
            periods(l, k, f, name),
            l.tr("Save", "Enregistrer", "Guardar"),
            false,
        ),
        _ => {
            let nav = line()
                .child(
                    action(
                        k,
                        l.tr("Set", "Bal", "Milonga"),
                        matches!(f.page, Page::Setup),
                        |f| f.page = Page::Setup,
                    )
                    .key("ball-setup"),
                )
                .child(
                    action(
                        k,
                        l.tr("Music", "Sélection musicale", "Selección musical"),
                        matches!(f.page, Page::Filters),
                        |f| f.page = Page::Filters,
                    )
                    .key("ball-filters"),
                )
                .child(
                    action(
                        k,
                        l.tr("Musical plan", "Plan de musicalisation", "Plan musical"),
                        matches!(f.page, Page::Phases),
                        |f| f.page = Page::Phases,
                    )
                    .key("ball-phases"),
                );
            let content = if busy {
                ui::copy(
                    l.tr(
                        "Selecting tandas and checking durations",
                        "Sélection des tandas et vérification des durées",
                        "Selección de tandas y verificación de duraciones",
                    ),
                    k,
                )
            } else {
                tabs = Some(nav);
                match f.page {
                    Page::Setup => setup(a, k, f, &mut popups),
                    Page::Filters => filters(l, k, &f.plan),
                    _ => phases(l, k, f),
                }
            };
            let title = label(a);
            (title, content, title, !f.plan.valid())
        }
    };
    if invalid {
        body = body.child(
            ui::copy(
                l.tr(
                    "Check duration, dates and both 100% totals.",
                    "Vérifie la durée, les dates et les deux totaux de 100 %.",
                    "Revisa la duración, las fechas y ambos totales del 100 %.",
                ),
                k,
            )
            .color(k.c.danger.fg),
        )
    }
    Dialog::new("ball-dialog", title)
        .open(true)
        .width(580.)
        .fit()
        .close_label(l.close())
        .on_close(close)
        .child(
            col()
                .shrink()
                .min_h(0.)
                .padding(12.)
                .gap(12.)
                .children(tabs)
                .child(
                    k.scroll_bar(
                        col()
                            .key(match f.page {
                                Page::Filters => "ball-filter-scroll",
                                Page::Phases => "ball-phases-scroll",
                                _ => "ball-scroll",
                            })
                            .w_full()
                            .shrink()
                            .min_h(0.)
                            .scroll(ScrollSpec::default())
                            .child(body.padding(4.)),
                    ),
                )
                .children(
                    f.error
                        .as_ref()
                        .map(|s| ui::copy(s, k).color(k.c.danger.fg)),
                )
                .child(
                    row()
                        .justify_end()
                        .gap(8.)
                        .children(
                            (!matches!(f.page, Page::Report))
                                .then(|| ui::action(l.cancel()).on_press(close).build(k)),
                        )
                        .children((!busy).then(|| {
                            ui::action(confirm)
                                .variant(ButtonVariant::Submit)
                                .disabled(invalid)
                                .on_press(submit)
                                .build(k)
                                .key("ball-submit")
                        })),
                ),
        )
        .build(k, layers);
    layers.extend(popups);
}
