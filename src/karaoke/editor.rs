use super::*;
use crate::i18n::Language;

struct Line {
    fields: [TextEdit; 3],
}
impl Line {
    fn new(c: &Cue) -> Self {
        Self {
            fields: [
                TextEdit::new(&format!("{:.3}", c.start)),
                TextEdit::new(&format!("{:.3}", c.end)),
                TextEdit::new(&c.text),
            ],
        }
    }
    fn time(&self, i: usize) -> Option<f64> {
        self.fields[i]
            .text
            .trim()
            .replace(',', ".")
            .parse::<f64>()
            .ok()
            .filter(|v| (0.0..86400.).contains(v))
    }
}
pub(super) struct Editor {
    id: i64,
    job: Job,
    lines: Vec<Line>,
    page: usize,
    wave: crate::audio::Waveform,
    scrub: Option<Duration>,
    backing: bool,
}
impl Editor {
    pub(super) fn poll(&mut self, tx: &mut Tx) -> bool {
        self.wave.poll(tx)
    }
}
const PAGE: usize = 5;
pub(super) fn open(app: &mut App, id: i64) {
    let Some(j) = job(app, id) else { return };
    let Ok((_, s)) = &app.catalog else { return };
    app.karaoke.open = true;
    match cues(s, &j.output()) {
        Ok(lines) => {
            app.karaoke.editor = Some(Editor {
                id,
                wave: crate::audio::Waveform::start(
                    j.source(),
                    false,
                    None,
                    app.audio.waker.clone(),
                ),
                scrub: None,
                backing: false,
                job: j,
                lines: lines.iter().map(Line::new).collect(),
                page: 0,
            })
        }
        Err(e) => app.karaoke.error = Some(e.to_string()),
    }
}
fn save(app: &mut App) {
    let Some(e) = &app.karaoke.editor else { return };
    let l = app.language();
    let mut cues = Vec::new();
    let mut last = 0.;
    for (i, line) in e.lines.iter().enumerate() {
        let start = line.time(0).unwrap_or(-1.);
        let end = line.time(1).unwrap_or(-1.);
        let text = line.fields[2].text.trim().to_owned();
        if start < last || end <= start || text.is_empty() {
            app.karaoke.error = Some(format!(
                "{} {}",
                l.tr(
                    "Check text and times, line",
                    "Vérifie le texte et les temps de la ligne",
                    "Revisa texto y tiempos de la línea"
                ),
                i + 1
            ));
            return;
        }
        last = end;
        cues.push(Cue { start, end, text });
    }
    match db(&app.karaoke.database).and_then(|c| store(&c, &e.job, &cues)) {
        Ok(()) => {
            app.karaoke.untimed.remove(&e.job.original);
            app.karaoke.refresh_lyrics = true;
            app.karaoke.open = false;
            app.karaoke.editor = None;
            app.karaoke.error = None;
            app.secondary_display.invalidate_lyrics()
        }
        Err(err) => app.karaoke.error = Some(err.to_string()),
    }
}
fn listen(app: &mut App, index: Option<usize>, backing: bool) {
    let Some(e) = &mut app.karaoke.editor else {
        return;
    };
    let Ok((_, s)) = &app.catalog else { return };
    let resume = app.audio.karaoke_position(e.id);
    let path = if backing {
        e.job.output()
    } else {
        e.job.source().to_owned()
    };
    if e.backing != backing {
        e.backing = backing;
        e.wave = crate::audio::Waveform::start(&path, false, None, app.audio.waker.clone());
    }
    let range = index.and_then(|i| {
        let line = e.lines.get(i)?;
        Some((line.time(0)?, line.time(1)?))
    });
    app.audio.karaoke_preview(e.id, path.clone(), s, range);
    if let (None, Some(target)) = (index, resume) {
        app.audio.karaoke_seek(e.id, path, s, target);
    }
}
fn insert(e: &mut Editor, i: usize) {
    let start = i
        .checked_sub(1)
        .and_then(|n| e.lines[n].time(1))
        .unwrap_or(0.);
    let end = e
        .lines
        .get(i)
        .and_then(|n| n.time(0))
        .filter(|&t| t > start)
        .unwrap_or(start + 3.);
    e.lines.insert(
        i,
        Line::new(&Cue {
            start,
            end,
            text: String::new(),
        }),
    );
    e.page = i / PAGE;
}
fn clock(t: Duration) -> String {
    format!(
        "{:02}:{:02}.{:01}",
        t.as_secs() / 60,
        t.as_secs() % 60,
        t.subsec_millis() / 100
    )
}

fn timeline(app: &App, e: &Editor, l: Language, kit: &Kit) -> El {
    use crate::audio_ui::waveform;
    let Some(analysis) = e.wave.result.as_ref().filter(|a| !a.duration.is_zero()) else {
        return waveform::pending(kit, l, e.wave.loading());
    };
    let duration = analysis.duration;
    let pos = e
        .scrub
        .or_else(|| app.audio.karaoke_position(e.id))
        .unwrap_or_default()
        .min(duration);
    let wave = waveform::view(
        kit,
        l,
        analysis.envelope.clone(),
        pos.as_secs_f32() / duration.as_secs_f32(),
        62.,
        0.,
        waveform::peak_scale(&analysis.envelope),
    )
    .w_full()
    .key("karaoke-waveform")
    .cursor(rune::Cursor::Pointer)
    .on_drag(move |app: &mut App, drag, _| {
        let Some(e) = &mut app.karaoke.editor else {
            return;
        };
        if drag.w <= 0. || drag.cancelled() {
            e.scrub = None;
            return;
        }
        let target = duration
            .mul_f64(f64::from((drag.x / drag.w).clamp(0., 1.)))
            .min(duration.saturating_sub(Duration::from_millis(1)));
        if drag.phase != rune::Phase::Up {
            e.scrub = Some(target);
            return;
        }
        e.scrub = None;
        let Ok((_, s)) = &app.catalog else { return };
        let path = if e.backing {
            e.job.output()
        } else {
            e.job.source().to_owned()
        };
        app.audio.karaoke_seek(e.id, path, s, target);
    });
    col().w_full().gap(4.).child(wave).child(
        row().w_full().justify_end().child(
            rune::text(format!("{} / {}", clock(pos), clock(duration)))
                .font(kit.ty.ui_medium)
                .color(kit.c.text_base)
                .key("karaoke-clock"),
        ),
    )
}

pub(super) fn view(app: &App, e: &Editor, l: Language, kit: &Kit) -> El {
    let field_kit = app.palette().on_field(
        kit,
        rune::color::hex(if kit.c.layer_01.luminance() > 0.4 {
            "#FFFFFF"
        } else {
            "#252936"
        })
        .unwrap(),
    );
    let mut body = col().gap(10.).w_full().child(
        row()
            .gap(8.)
            .child(
                Button::new(l.tr("With vocals", "Avec voix", "Con voz"))
                    .on_press(|app: &mut App| listen(app, None, false))
                    .build(kit),
            )
            .child(
                Button::new(l.tr("Stop", "Arrêter", "Detener"))
                    .on_press(|app: &mut App| app.audio.clear_preview())
                    .build(kit),
            )
            .child(
                Button::new(l.tr("Without vocals", "Sans voix", "Sin voz"))
                    .on_press(|app: &mut App| listen(app, None, true))
                    .build(kit),
            ),
    );
    body = body.child(timeline(app, e, l, kit));
    let labels = [
        l.tr("Start (s)", "Début (s)", "Inicio (s)"),
        l.tr("End (s)", "Fin (s)", "Fin (s)"),
        l.tr("Lyrics", "Paroles", "Letra"),
    ];
    body = body.child(
        row()
            .gap(8.)
            .child(ui::copy(labels[0], kit).w(94.))
            .child(ui::copy(labels[1], kit).w(94.))
            .child(
                rune::text(labels[2])
                    .font(kit.ty.body)
                    .color(kit.c.text_muted),
            ),
    );
    for (i, line) in e.lines.iter().enumerate().skip(e.page * PAGE).take(PAGE) {
        let mut r = row().gap(8.).w_full().items_center();
        for (f, field) in line.fields.iter().enumerate() {
            let input = TextInput::new(field)
                .label(labels[f])
                .width(None)
                .on_edit(move |app: &mut App| {
                    &mut app.karaoke.editor.as_mut().unwrap().lines[i].fields[f]
                })
                .build(&field_kit)
                .key(format!("karaoke-{i}-{f}"));
            r = r.child(if f < 2 {
                input.w(94.)
            } else {
                input.grow(1.).min_w(0.)
            });
        }
        body = body.child(
            r.child(
                Button::new("▶")
                    .on_press(move |app: &mut App| listen(app, Some(i), false))
                    .build(kit)
                    .help(l.tr("Listen", "Écouter", "Escuchar")),
            )
            .child(
                Button::new("+")
                    .on_press(move |app: &mut App| insert(app.karaoke.editor.as_mut().unwrap(), i))
                    .build(kit)
                    .help(l.tr("Insert before", "Insérer avant", "Insertar antes")),
            )
            .child(
                Button::new("−")
                    .on_press(move |app: &mut App| {
                        let e = app.karaoke.editor.as_mut().unwrap();
                        e.lines.remove(i);
                        e.page = e.page.min(e.lines.len().saturating_sub(1) / PAGE)
                    })
                    .build(kit)
                    .no_press_on_return()
                    .help(l.tr("Remove line", "Retirer la phrase", "Quitar frase")),
            ),
        );
    }
    let pages = e.lines.len().div_ceil(PAGE).max(1);
    let mut nav = row()
        .w_full()
        .flex_wrap()
        .gap(8.)
        .items_center()
        .child(
            Button::new("‹")
                .disabled(e.page == 0)
                .on_press(|app: &mut App| app.karaoke.editor.as_mut().unwrap().page -= 1)
                .build(kit),
        )
        .child(
            rune::text(format!("{} / {}", e.page + 1, pages))
                .font(kit.ty.ui_medium)
                .color(kit.c.text_base),
        )
        .child(
            Button::new("›")
                .disabled(e.page + 1 >= pages)
                .on_press(|app: &mut App| app.karaoke.editor.as_mut().unwrap().page += 1)
                .build(kit)
                .key("karaoke-next"),
        )
        .child(
            Button::new(l.tr("Add line", "Ajouter une phrase", "Añadir frase"))
                .on_press(|app: &mut App| {
                    let e = app.karaoke.editor.as_mut().unwrap();
                    insert(e, e.lines.len())
                })
                .build(kit),
        );
    for (label, delta) in [("− 0,1 s", -0.1), ("+ 0,1 s", 0.1)] {
        nav = nav.child(
            Button::new(label)
                .on_press(move |app: &mut App| {
                    let e = app.karaoke.editor.as_mut().unwrap();
                    if e.lines
                        .iter()
                        .any(|line| line.time(0).is_none_or(|t| t + delta < 0.))
                    {
                        return;
                    }
                    for line in &mut e.lines {
                        for f in 0..2 {
                            if let Some(t) = line.time(f) {
                                line.fields[f] = TextEdit::new(&format!("{:.3}", t + delta))
                            }
                        }
                    }
                })
                .build(kit)
                .key(format!("karaoke-shift-{label}"))
                .help(l.tr(
                    "Shift all lines",
                    "Décaler toutes les phrases",
                    "Desplazar todas las frases",
                )),
        );
    }
    body.child(nav).child(
        row().w_full().justify_end().child(
            lyrics::blue_button(
                ui::action(l.tr("Save", "Enregistrer", "Guardar"))
                    .disabled(e.lines.is_empty())
                    .on_press(save),
                kit,
            )
            .default_button()
            .key("karaoke-save"),
        ),
    )
}
