use super::*;
use crate::tandas::Tanda;

const CHART: Icon = Icon::svg(
    "statistics-chart",
    r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><path d="M3 3v18h18M8 16v-5m5 5V5m5 11V8"/></svg>"#,
);

pub(super) fn title(l: Language) -> &'static str {
    l.tr("Statistics", "Statistiques", "Estadísticas")
}

pub(super) fn button(app: &App) -> El {
    Button::new(title(app.language()))
        .icon(&CHART)
        .variant(ButtonVariant::Neutral)
        .on_press(open)
        .build(&app.kit)
        .key("discover-statistics")
}

#[derive(Default)]
pub(super) struct State {
    tab: usize,
    period: usize,
    report: Option<Report>,
    detail: Option<usize>,
    pages: HashMap<usize, usize>,
    timing: Timing,
    current: Option<i64>,
}

pub(super) fn open(app: &mut App) {
    if app.catalog.is_ok() {
        app.about_open = false;
        app.release_notes = None;
        app.statistics = Some(State::default());
        refresh(app, false);
    }
}

pub(super) fn refresh(app: &mut App, changed: bool) -> bool {
    let l = app.language();
    let Some(state) = &mut app.statistics else {
        return false;
    };
    let Ok((db, settings)) = &app.catalog else {
        return false;
    };
    let mut dirty = false;
    let current = app.audio.broadcast.current();
    if state.report.is_none() || changed || (current.is_some() && current != state.current) {
        match Report::load(db, settings, app.discovery_files.as_ref(), l, state.period) {
            Ok(report) => {
                state.report = Some(report);
                state.timing = Timing::default();
                dirty = true;
            }
            Err(error) => {
                app.error = Some((title(l), error.to_string()));
                app.statistics = None;
                return true;
            }
        }
    }
    state.current = current;
    if state.timing.revision != Some(app.audio.durations_revision) {
        state.timing = Timing::measure(db, &app.audio, state.report.as_ref().unwrap(), l);
        dirty = true;
    }
    dirty
}

#[derive(Default)]
struct Timing {
    revision: Option<u64>,
    collection: String,
    played: String,
    tandas: Vec<Line>,
}

fn time(d: Duration, l: Language) -> String {
    let s = d.as_secs();
    let days = s / 86400;
    let clock = format!("{:02}:{:02}:{:02}", s / 3600 % 24, s / 60 % 60, s % 60);
    if days == 0 {
        clock
    } else {
        format!("{days} {} {clock}", l.tr("d", "j", "d"))
    }
}

impl Timing {
    fn measure(db: &Catalog, audio: &AudioUi, report: &Report, l: Language) -> Self {
        let mut total = Duration::ZERO;
        let mut played = Duration::ZERO;
        let mut known = 0;
        let mut tracks = HashMap::new();
        for t in &db.music_tracks {
            tracks.insert(t.id, t);
            if t.is_cortina {
                continue;
            }
            if let Some(duration) = audio.track_duration(t) {
                known += 1;
                total += duration;
                played += duration.mul_f64(*report.plays.get(&t.id).unwrap_or(&0) as f64);
            }
        }
        let duration = |d| {
            if known == 0 {
                "—".into()
            } else if known < report.count {
                format!("{} ({known}/{})", time(d, l), report.count)
            } else {
                time(d, l)
            }
        };
        let mut lengths: Vec<_> = report
            .tandas
            .iter()
            .filter_map(|t| {
                let d =
                    audio.tanda_duration(t.tracks().iter().map(|id| tracks.get(id).copied()))?;
                Some((d, t))
            })
            .collect();
        lengths.sort_by_key(|(d, _)| *d);
        let mut tandas = Vec::new();
        if let (Some((short, a)), Some((long, b))) = (lengths.first(), lengths.last()) {
            let avg = lengths.iter().map(|(d, _)| *d).sum::<Duration>() / lengths.len() as u32;
            tandas.push(Line::new(
                format!(
                    "{} ({}/{})",
                    l.tr("Average", "Moyenne", "Promedio"),
                    lengths.len(),
                    report.tandas.len()
                ),
                time(avg, l),
            ));
            for (label, t, d) in [
                (l.tr("Shortest", "La plus courte", "Más corta"), a, short),
                (l.tr("Longest", "La plus longue", "Más larga"), b, long),
            ] {
                tandas.push(Line::new(
                    format!("{label} · {}", t.membership_label(l)),
                    time(*d, l),
                ));
            }
        }
        Self {
            revision: Some(audio.durations_revision),
            collection: duration(total),
            played: duration(played),
            tandas,
        }
    }
}

struct Report {
    tabs: [Vec<Group>; 4],
    count: usize,
    plays: HashMap<i64, u64>,
    tandas: Vec<Tanda>,
    summary: String,
}

struct Group {
    name: &'static str,
    lines: Vec<Line>,
}

struct Line {
    label: String,
    value: String,
    bars: Vec<f32>,
    track: Option<i64>,
    missing: Vec<String>,
}

impl Line {
    fn new(label: impl Into<String>, value: impl ToString) -> Self {
        Self {
            label: label.into(),
            value: value.to_string(),
            bars: vec![],
            track: None,
            missing: vec![],
        }
    }
}

type Counts = HashMap<String, u64>;
fn add(counts: &mut Counts, key: &str, n: u64) {
    if n > 0 && !key.is_empty() {
        *counts.entry(key.to_owned()).or_default() += n;
    }
}

fn pct(a: u64, b: u64) -> String {
    if b == 0 {
        "—".into()
    } else {
        format!("{:.1} %", 100. * a as f64 / b as f64)
    }
}

fn ranking(name: &'static str, counts: Counts) -> Group {
    let mut rows: Vec<_> = counts.into_iter().collect();
    rows.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    let max = rows.first().map_or(1, |r| r.1);
    Group {
        name,
        lines: rows
            .into_iter()
            .enumerate()
            .map(|(i, (k, n))| {
                let mut line = Line::new(format!("{}.  {k}", i + 1), n);
                line.bars.push(n as f32 / max as f32);
                line
            })
            .collect(),
    }
}

fn track_label(t: &Track) -> String {
    [&t.title, &t.primary, &t.date]
        .into_iter()
        .filter(|s| !s.is_empty())
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(" · ")
}

fn top(
    name: &'static str,
    tracks: &HashMap<i64, &Track>,
    counts: &HashMap<i64, u64>,
    cortina: bool,
) -> Group {
    let mut rows: Vec<_> = counts
        .iter()
        .filter_map(|(id, &n)| {
            let t = tracks.get(id)?;
            (t.is_cortina == cortina && n > 0).then_some((*t, n))
        })
        .collect();
    rows.sort_by(|a, b| {
        b.1.cmp(&a.1)
            .then(a.0.title.cmp(&b.0.title))
            .then(a.0.id.cmp(&b.0.id))
    });
    Group {
        name,
        lines: rows
            .into_iter()
            .take(50)
            .enumerate()
            .map(|(i, (t, n))| {
                let mut line = Line::new(format!("{}.  {}", i + 1, track_label(t)), n);
                line.track = Some(t.id);
                line
            })
            .collect(),
    }
}

#[derive(Default)]
struct Coverage {
    owned: u64,
    total: u64,
    missing: Vec<String>,
}

fn coverage(db: &Catalog, files: Option<&DiscoveryMap>, l: Language) -> Group {
    let name = l.tr(
        "Catalogue by orchestra",
        "Catalogue par orchestre",
        "Catálogo por orquesta",
    );
    let Some(files) = files else {
        return Group {
            name,
            lines: vec![Line::new(
                l.tr(
                    "Matching recordings",
                    "Identification des enregistrements",
                    "Identificando grabaciones",
                ),
                "",
            )],
        };
    };
    let mut by = HashMap::<_, Coverage>::new();
    let mut owned = 0;
    let mut total = 0;
    for t in db.tracks.iter().filter(|t| !t.is_cortina) {
        let c = by.entry(&t.primary).or_default();
        total += 1;
        c.total += 1;
        if t.is_local || files.contains_key(&t.id) {
            c.owned += 1;
            owned += 1;
        } else {
            c.missing.push(
                format!("{} · {}", t.title, t.date)
                    .trim_end_matches(" · ")
                    .to_owned(),
            );
        }
    }
    let mut rows: Vec<_> = by.into_iter().collect();
    rows.sort_by(|(a, x), (b, y)| {
        (y.owned * x.total)
            .cmp(&(x.owned * y.total))
            .then(y.owned.cmp(&x.owned))
            .then(a.cmp(b))
    });
    let make = |name: &str, a: u64, b: u64| {
        let mut line = Line::new(name, format!("{a} / {b}    {}", pct(a, b)));
        line.bars.push(a as f32 / b.max(1) as f32);
        line
    };
    let mut lines = vec![make(
        l.tr(
            "All orchestras",
            "Tous les orchestres",
            "Todas las orquestas",
        ),
        owned,
        total,
    )];
    for (name, c) in rows {
        let mut line = make(name, c.owned, c.total);
        line.missing = c.missing;
        lines.push(line);
    }
    Group { name, lines }
}

// Historical counters have no dates. Only use dated events for a bounded period.
fn history(
    s: &Settings,
    period: usize,
    tandas: &[Tanda],
    l: Language,
) -> rusqlite::Result<(HashMap<i64, u64>, Group)> {
    let mut plays = HashMap::new();
    let mut sequences = HashMap::<Vec<i64>, u64>::new();
    let mut sequence = Vec::new();
    let mut expected = 0;
    let mut last = 0_i64;
    let mut query = s.db.prepare(
        "SELECT track_id,group_position,group_size,played_at FROM broadcast_plays
        WHERE ?1 IS NULL OR played_at >= unixepoch('now',?1) ORDER BY id",
    )?;
    let mut rows =
        query.query([[None, Some("-30 days"), Some("-6 months"), Some("-1 year")][period]])?;
    while let Some(row) = rows.next()? {
        let track: i64 = row.get(0)?;
        let position: usize = row.get(1)?;
        let size: usize = row.get(2)?;
        let at: i64 = row.get(3)?;
        *plays.entry(track).or_default() += 1;
        if position == 1 || size != expected || at.abs_diff(last) > 3600 || at < last {
            sequence.clear();
            expected = size;
        }
        last = at;
        if size < 2 || position != sequence.len() + 1 {
            sequence.clear();
            continue;
        }
        sequence.push(track);
        if position == size {
            *sequences.entry(std::mem::take(&mut sequence)).or_default() += 1;
        }
    }
    if period == 0 {
        plays =
            s.db.prepare("SELECT id,play_count FROM all_tracks WHERE play_count > 0")?
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<rusqlite::Result<_>>()?;
    }
    let mut counts = Counts::new();
    for t in tandas {
        if let Some(n) = sequences.get(t.tracks()) {
            counts.insert(format!("{} · #{}", t.membership_label(l), t.id()), *n);
        }
    }
    Ok((
        plays,
        ranking(
            l.tr(
                "Tandas played in order",
                "Tandas diffusées dans l’ordre",
                "Tandas difundidas en orden",
            ),
            counts,
        ),
    ))
}

impl Report {
    fn load(
        db: &Catalog,
        s: &Settings,
        files: Option<&DiscoveryMap>,
        l: Language,
        period: usize,
    ) -> rusqlite::Result<Self> {
        let tandas = crate::tandas::read(&s.db, None)?;
        let (plays, played_tandas) = history(s, period, &tandas, l)?;
        let tracks: HashMap<_, _> = db
            .tracks
            .iter()
            .chain(&db.music_tracks)
            .map(|t| (t.id, t))
            .collect();
        let mut orchestras = Counts::new();
        let mut singers = Counts::new();
        let mut genres = Counts::new();
        let mut voices = Counts::new();
        let mut years = Counts::new();
        let mut decades = Counts::new();
        let mut duos = Counts::new();
        let mut before = 0;
        let mut dated = 0;
        let mut total = 0;
        for (id, &n) in &plays {
            let Some(t) = tracks.get(id).filter(|t| !t.is_cortina) else {
                continue;
            };
            total += n;
            add(&mut orchestras, &t.primary, n);
            add(&mut genres, &t.track_type, n);
            add(
                &mut voices,
                if t.instrumental {
                    "Instrumental"
                } else {
                    l.tr("Vocal", "Chanté", "Cantado")
                },
                n,
            );
            for singer in &t.singers {
                add(&mut singers, singer, n);
                add(&mut duos, &format!("{} · {singer}", t.primary), n);
            }
            if let Some(y) = t.year {
                add(&mut years, &y.to_string(), n);
                add(
                    &mut decades,
                    &format!("{}–{}", y / 10 * 10, y / 10 * 10 + 9),
                    n,
                );
                dated += n;
                if y < 1960 {
                    before += n;
                }
            }
        }
        let mut by_orchestra = Counts::new();
        let mut by_singer = Counts::new();
        let mut by_type = Counts::new();
        let mut sizes = Counts::new();
        let mut used = HashSet::new();
        let mut opening = HashMap::new();
        let mut closing = HashMap::new();
        for tanda in &tandas {
            let items = tanda.tracks();
            used.extend(items.iter().copied());
            let members: Vec<_> = items.iter().filter_map(|id| tracks.get(id)).collect();
            let orchestra = tanda.orchestra().or_else(|| {
                let first = members.first()?.primary.as_str();
                members.iter().all(|t| t.primary == first).then_some(first)
            });
            add(
                &mut by_orchestra,
                orchestra.unwrap_or(l.tr(
                    "Mixed or unspecified",
                    "Mixte ou non précisé",
                    "Mixta o sin especificar",
                )),
                1,
            );
            for singer in members
                .iter()
                .flat_map(|t| &t.singers)
                .collect::<HashSet<_>>()
            {
                add(&mut by_singer, singer, 1);
            }
            add(&mut by_type, tanda.musical_type(), 1);
            add(
                &mut sizes,
                &format!("{} {}", items.len(), l.tr("tracks", "morceaux", "temas")),
                1,
            );
            if let Some(&id) = items.first() {
                *opening.entry(id).or_default() += 1;
            }
            if let Some(&id) = items.last() {
                *closing.entry(id).or_default() += 1;
            }
        }
        let mut collection = HashMap::<&str, [u64; 3]>::new();
        let mut artists = HashSet::new();
        let mut dates = Counts::new();
        let mut count = 0;
        let mut explored = 0;
        let mut unused = 0;
        let mut versions = 0;
        let mut forgotten = Vec::new();
        for t in db.music_tracks.iter().filter(|t| !t.is_cortina) {
            let played = plays.contains_key(&t.id);
            let in_tanda = used.contains(&t.id);
            count += 1;
            explored += played as u64;
            unused += (!in_tanda) as u64;
            versions += (!t.alternate_files.is_empty()) as u64;
            let row = collection.entry(&t.primary).or_default();
            row[0] += 1;
            row[1] += in_tanda as u64;
            row[2] += played as u64;
            artists.extend(&t.singers);
            if let Some(y) = t.year {
                add(&mut dates, &y.to_string(), 1);
            }
        }
        for id in &db.liked_tracks {
            let Some(t) = tracks.get(id) else { continue };
            let local = files
                .and_then(|m| m.get(id))
                .map(|m| m.tracks.as_slice())
                .unwrap_or_default();
            if plays.contains_key(id) || local.iter().any(|id| plays.contains_key(id)) {
                continue;
            }
            let mut line = Line::new(track_label(t), "");
            line.track = Some(local.first().copied().unwrap_or(*id));
            forgotten.push(line);
        }
        forgotten.sort_by(|a, b| a.label.cmp(&b.label));
        let mut diversity: Vec<_> = collection.into_iter().collect();
        diversity.sort_by(|a, b| b.1[0].cmp(&a.1[0]).then(a.0.cmp(b.0)));
        let mut facts = vec![];
        for (label, counts) in [
            (
                l.tr(
                    "Favourite orchestra",
                    "Mon orchestre fétiche",
                    "Mi orquesta favorita",
                ),
                &orchestras,
            ),
            (
                l.tr("Favourite year", "Mon année préférée", "Mi año favorito"),
                &years,
            ),
            (
                l.tr("Favourite duo", "Mon duo inséparable", "Mi dúo inseparable"),
                &duos,
            ),
        ] {
            if let Some((name, n)) = counts.iter().max_by(|a, b| a.1.cmp(b.1).then(b.0.cmp(a.0))) {
                facts.push(Line::new(label, format!("{name} · {n}")));
            }
        }
        if let Some((name, [all, _, played])) = diversity
            .iter()
            .max_by_key(|(_, v)| v[0] - v[2])
            .filter(|(_, v)| v[0] > v[2])
        {
            facts.push(Line::new(
                l.tr(
                    "Most unexplored tracks",
                    "Mon orchestre délaissé",
                    "Mi orquesta menos explorada",
                ),
                format!("{name} · {played} / {all}"),
            ));
        }
        facts.push(Line::new(
            l.tr(
                "Plays recorded before 1960",
                "Enregistrements d’avant 1960 parmi les diffusions datées",
                "Grabaciones anteriores a 1960 entre las fechadas",
            ),
            pct(before, dated),
        ));
        facts.push(Line::new(
            l.tr(
                "Collection explored",
                "Ma collection explorée",
                "Colección explorada",
            ),
            pct(explored, count),
        ));
        let most = top(
            l.tr("Top 50 · Tracks", "Top 50 · Morceaux", "Top 50 · Temas"),
            &tracks,
            &plays,
            false,
        );
        let share: u64 = most.lines.iter().filter_map(|r| plays.get(&r.track?)).sum();
        facts.push(Line::new(
            l.tr(
                "Share of plays in my top 50",
                "Part des diffusions de mon top 50",
                "Difusiones de mis 50 favoritos",
            ),
            pct(share, total),
        ));
        let summary = format!(
            "{count} {}    ·    {} {}    ·    {} tandas    ·    {total} {}",
            l.tr("tracks", "morceaux", "temas"),
            diversity.len(),
            l.tr("orchestras", "orchestres", "orquestas"),
            tandas.len(),
            l.tr("plays", "diffusions", "difusiones")
        );
        let mut overview = vec![
            Line::new(l.tr("Singers", "Chanteurs", "Cantantes"), artists.len()),
            Line::new(
                l.tr(
                    "Multiple audio versions",
                    "Plusieurs versions audio",
                    "Varias versiones de audio",
                ),
                versions,
            ),
            Line::new(
                l.tr("Tracks played", "Morceaux diffusés", "Temas difundidos"),
                format!("{explored} / {count}    {}", pct(explored, count)),
            ),
        ];
        if let (Some(first), Some(last)) = (dates.keys().min(), dates.keys().max()) {
            overview.push(Line::new(
                l.tr(
                    "Recording years",
                    "Années d’enregistrement",
                    "Años de grabación",
                ),
                format!("{first} – {last}"),
            ));
        }
        let mut size_group = Group {
            name: l.tr("Tanda length", "Composition", "Composición"),
            lines: sizes
                .into_iter()
                .map(|(name, n)| Line::new(name, format!("{n} · {}", pct(n, tandas.len() as u64))))
                .collect(),
        };
        size_group.lines.sort_by(|a, b| a.label.cmp(&b.label));
        size_group.lines.push(Line::new(
            l.tr(
                "Tracks without a tanda",
                "Morceaux sans tanda",
                "Temas sin tanda",
            ),
            unused,
        ));
        let cortinas = top("Cortinas", &tracks, &plays, true);
        Ok(Self {
            summary,
            count: count as usize,
            plays,
            tandas,
            tabs: [
                vec![
                    most,
                    ranking(l.tr("Orchestras", "Orchestres", "Orquestas"), orchestras),
                    ranking(l.tr("Singers", "Chanteurs", "Cantantes"), singers),
                    cortinas,
                    played_tandas,
                    ranking(l.tr("Genres", "Genres", "Géneros"), genres),
                    ranking(l.tr("Vocals", "Voix", "Voces"), voices),
                    ranking(l.tr("Decades", "Décennies", "Décadas"), decades),
                    ranking(
                        l.tr(
                            "Recording years",
                            "Années d’enregistrement",
                            "Años de grabación",
                        ),
                        years,
                    ),
                ],
                vec![
                    coverage(db, files, l),
                    Group {
                        name: l.tr("Library", "Bibliothèque", "Biblioteca"),
                        lines: overview,
                    },
                    Group {
                        name: l.tr(
                            "Owned / In tandas / Played",
                            "Possédés / En tanda / Diffusés",
                            "Propios / En tandas / Difundidos",
                        ),
                        lines: diversity
                            .into_iter()
                            .map(|(name, [all, used, played])| {
                                let mut line =
                                    Line::new(name, format!("{all} / {used} / {played}"));
                                line.bars =
                                    vec![1., used as f32 / all as f32, played as f32 / all as f32];
                                line
                            })
                            .collect(),
                    },
                    ranking(
                        l.tr("Tracks by year", "Morceaux par année", "Temas por año"),
                        dates,
                    ),
                ],
                vec![
                    ranking(
                        l.tr(
                            "Tandas by orchestra",
                            "Tandas par orchestre",
                            "Tandas por orquesta",
                        ),
                        by_orchestra,
                    ),
                    ranking(
                        l.tr(
                            "Tandas by singer",
                            "Tandas par chanteur",
                            "Tandas por cantante",
                        ),
                        by_singer,
                    ),
                    ranking(
                        l.tr("Tandas by genre", "Tandas par genre", "Tandas por género"),
                        by_type,
                    ),
                    size_group,
                    top(
                        l.tr("Opening tracks", "Ouvertures", "Aperturas"),
                        &tracks,
                        &opening,
                        false,
                    ),
                    top(
                        l.tr("Closing tracks", "Clôtures", "Cierres"),
                        &tracks,
                        &closing,
                        false,
                    ),
                ],
                vec![
                    Group {
                        name: l.tr("My habits", "Mes habitudes", "Mis hábitos"),
                        lines: facts,
                    },
                    Group {
                        name: l.tr(
                            "Unplayed favourites",
                            "Mes trésors oubliés · Favoris non diffusés",
                            "Favoritos sin difundir",
                        ),
                        lines: forgotten,
                    },
                ],
            ],
        })
    }
}

const PAGE: usize = 10;

fn display_line(app: &App, kit: &Kit, line: &Line, index: usize, narrow: bool) -> El {
    let l = app.language();
    let mut row_view = row().w_full().center_y().gap(10.).py(5.);
    if let Some(id) = line.track {
        let playing = app.audio.active_preview().is_some_and(|(t, _)| t.id == id);
        let label = if playing {
            l.tr("Pause", "Pause", "Pausa")
        } else {
            l.tr("Preview", "Préécouter", "Escuchar")
        };
        row_view = row_view.child(
            IconButton::new(if playing {
                &PAUSE_ICON
            } else {
                &crate::audio_ui::PLAY_ICON
            })
            .label(label)
            .help(label)
            .variant(IconButtonVariant::Ghost)
            .on_press(move |app: &mut App| {
                if let Ok((db, s)) = &app.catalog {
                    if let Some(t) = db.find_track(id) {
                        app.audio.search(s, db, t, PlaybackMode::Preview, None);
                    }
                }
            })
            .build(kit),
        );
    }
    let mut label = col().grow(1.).min_w(0.).gap(4.).child(
        text(&line.label)
            .font(kit.ty.body)
            .color(kit.c.text_base)
            .wrap(),
    );
    for (i, &fraction) in line.bars.iter().enumerate() {
        let color = [kit.c.text_accent, kit.c.text_base, kit.c.text_muted][i];
        label = label.child(
            row()
                .w_full()
                .h(4.)
                .fill(kit.c.layer_02)
                .child(el().h(4.).grow(fraction).fill(color))
                .child(el().grow(1. - fraction)),
        );
    }
    let number = text(&line.value)
        .font(kit.ty.body_medium)
        .color(kit.c.text_accent)
        .wrap();
    if narrow || line.value.chars().count() > 23 {
        row_view = row_view.child(label.child(number));
    } else {
        row_view = row_view.child(label).child(number);
    }
    if !line.missing.is_empty() {
        row_view = row_view.child(
            Button::new(l.tr("Missing", "Manquants", "Faltan"))
                .variant(ButtonVariant::Outline)
                .on_press(move |app: &mut App| {
                    if let Some(s) = &mut app.statistics {
                        s.detail = Some(index);
                        s.pages.remove(&usize::MAX);
                    }
                })
                .build(kit)
                .key(format!("statistics-missing-{index}")),
        );
    }
    row_view
}

fn heading(kit: &Kit, name: &str) -> El {
    text(name)
        .font(TextStyle::new(17., 620.))
        .color(kit.c.text_base)
        .wrap()
}

fn list(
    app: &App,
    kit: &Kit,
    state: &State,
    key: usize,
    name: &str,
    lines: &[Line],
    narrow: bool,
) -> El {
    let l = app.language();
    let pages = lines.len().div_ceil(PAGE);
    let page = state
        .pages
        .get(&key)
        .copied()
        .unwrap_or(0)
        .min(pages.saturating_sub(1));
    let mut body = col().w_full().gap(5.).child(heading(kit, name));
    if pages > 1 {
        let go = |name: &str, target: usize| {
            Button::new(name)
                .variant(ButtonVariant::Ghost)
                .on_press(move |app: &mut App| {
                    if let Some(s) = &mut app.statistics {
                        s.pages.insert(key, target);
                    }
                })
                .build(kit)
        };
        body = body.child(
            row()
                .gap(6.)
                .center_y()
                .children(
                    (page > 0).then(|| go(l.tr("Previous", "Précédent", "Anterior"), page - 1)),
                )
                .child(
                    text(format!("{} / {pages}", page + 1))
                        .font(kit.ty.body)
                        .color(kit.c.text_muted),
                )
                .children(
                    (page + 1 < pages).then(|| go(l.tr("Next", "Suivant", "Siguiente"), page + 1)),
                ),
        );
    }
    if lines.is_empty() {
        body = body.child(copy(
            l.tr(
                "No results yet",
                "Aucun résultat pour le moment",
                "Sin resultados por ahora",
            ),
            kit,
        ));
    }
    for (i, line) in lines.iter().enumerate().skip(page * PAGE).take(PAGE) {
        body = body.child(display_line(app, kit, line, i, narrow));
    }
    body
}

pub(super) fn dialog(app: &App, state: &State, size: Option<[f32; 2]>, layers: &mut Vec<El>) {
    let Some(report) = &state.report else { return };
    let l = app.language();
    let kit = &app.dialog_kit();
    let [w, h] = size.unwrap_or([640., 480.]);
    let compact = w < 750.;
    let width = if compact { 56. } else { 205. };
    let tabs = [
        (
            l.tr("DJ habits", "Mes habitudes de DJ", "Mis hábitos de DJ"),
            &CHART,
        ),
        (
            l.tr("My collection", "Ma collection", "Mi colección"),
            &MUSIC_TAB_ICON,
        ),
        (
            l.tr("My tandas", "Mes tandas", "Mis tandas"),
            &TANDAS_TAB_ICON,
        ),
        (
            l.tr("Fun facts", "Mes curiosités", "Curiosidades"),
            &EXPLORE_TAB_ICON,
        ),
    ];
    let mut nav = section_list("statistics-tabs", title(l), width);
    for (index, (name, icon)) in tabs.iter().enumerate() {
        nav = nav.child(
            section_button(kit, name, icon, state.tab == index, compact, move |app| {
                if let Some(s) = &mut app.statistics {
                    s.tab = index;
                    s.pages.clear();
                    s.detail = None;
                }
            })
            .key(format!("statistics-tab-{index}")),
        );
    }
    let mut content = col().w_full().padding(16.).gap(18.);
    let narrow = w < 570.;
    if let Some(line) = state.detail.and_then(|i| report.tabs[1][0].lines.get(i)) {
        let missing: Vec<_> = line
            .missing
            .iter()
            .map(|name| Line::new(name, ""))
            .collect();
        content = content
            .child(
                row().child(
                    Button::new(l.tr("Back", "Retour", "Volver"))
                        .icon(&BACK_ICON)
                        .on_press(|app: &mut App| {
                            if let Some(s) = &mut app.statistics {
                                s.detail = None;
                            }
                        })
                        .build(kit)
                        .key("statistics-back"),
                ),
            )
            .child(list(
                app,
                kit,
                state,
                usize::MAX,
                &format!(
                    "{} · {} {}",
                    line.label,
                    missing.len(),
                    l.tr("missing", "manquants", "faltantes")
                ),
                &missing,
                narrow,
            ));
    } else {
        let timing = &state.timing;
        if compact {
            content = content.child(heading(kit, tabs[state.tab].0));
        }
        if state.tab != 2 {
            let mut filters = row().gap(4.);
            for (period, label) in [
                l.tr("All time", "Toujours", "Siempre"),
                l.tr("30 days", "30 jours", "30 días"),
                l.tr("6 months", "6 mois", "6 meses"),
                l.tr("1 year", "1 an", "1 año"),
            ]
            .into_iter()
            .enumerate()
            {
                filters = filters.child(
                    Button::new(label)
                        .variant(if period == state.period {
                            ButtonVariant::Neutral
                        } else {
                            ButtonVariant::Ghost
                        })
                        .on_press(move |app: &mut App| {
                            if let Some(s) = &mut app.statistics {
                                s.period = period;
                                s.pages.clear();
                                s.report = None;
                            }
                            refresh(app, false);
                        })
                        .build(kit)
                        .key(format!("statistics-period-{period}")),
                );
            }
            content = content.child(col().gap(5.).child(filters)
                .children((state.tab == 0 || state.period != 0).then(||copy(l.tr("Periods and complete tandas use plays logged since this update.",
                "Les périodes et les tandas complètes utilisent les diffusions enregistrées depuis cette mise à jour.",
                "Los períodos y las tandas completas usan las difusiones registradas desde esta actualización."),kit))));
        }
        let timing_line = match state.tab {
            0 => Some((
                l.tr(
                    "Estimated airtime",
                    "Durée diffusée estimée",
                    "Tiempo de difusión estimado",
                ),
                &timing.played,
            )),
            1 => Some((
                l.tr(
                    "Collection duration",
                    "Durée de la collection",
                    "Duración de la colección",
                ),
                &timing.collection,
            )),
            3 => Some((
                l.tr(
                    "My endless milonga",
                    "Ma milonga sans fin",
                    "Mi milonga sin fin",
                ),
                &timing.collection,
            )),
            _ => None,
        };
        if let Some((label, value)) = timing_line {
            content = content.child(display_line(app, kit, &Line::new(label, value), 0, narrow));
        }
        for (i, g) in report.tabs[state.tab].iter().enumerate() {
            if i > 0 {
                content = content.child(app.divider(kit, Divider::horizontal()));
            }
            content = content.child(list(app, kit, state, i, g.name, &g.lines, narrow));
        }
        if state.tab == 2 {
            content = content.child(list(
                app,
                kit,
                state,
                100,
                l.tr("Duration", "Durée", "Duración"),
                &timing.tandas,
                narrow,
            ));
        }
    }
    let viewport = col()
        .key(format!(
            "statistics-scroll-{}-{}",
            state.tab,
            state.detail.is_some()
        ))
        .grow(1.)
        .min_h(0.)
        .scroll(ScrollSpec::default())
        .child(content);
    Dialog::new("statistics", title(l))
        .open(true)
        .width((w - 32.).min(940.))
        .fit()
        .description(&report.summary)
        .close_label(l.close())
        .child(section_layout(
            app,
            kit,
            (h - 155.).clamp(180., 650.),
            width,
            "statistics-navigation",
            nav,
            kit.scroll_bar(viewport).grow(1.).min_h(0.).shrink(),
        ))
        .on_close(|s: &mut App| s.statistics = None)
        .build(kit, layers);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn statistics_navigation_and_missing_recordings() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("stats.sqlite");
        std::fs::write(&path, catalog::SHIPPED_DATABASE).unwrap();
        let (db, mut s) = catalog::open(&path).unwrap();
        s.set_language(Language::French).unwrap();
        let mut rt = rune::App::new(spec())
            .init(move || App::new(Ok((db, s))))
            .headless_runtime((640., 480.), rune::Env::default());
        rt.frame(0.);
        let click = |rt: &mut rune::Runtime<App>, key: &str| {
            let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
            assert!(x > 0. && x < 640. && y > 0. && y < 480., "{key} {x} {y}");
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.3);
        };
        click(&mut rt, "t-database");
        click(&mut rt, "discover-statistics");
        click(&mut rt, "statistics-period-1");
        assert_eq!(rt.state.statistics.as_ref().unwrap().period, 1);
        click(&mut rt, "statistics-period-0");
        click(&mut rt, "statistics-tab-1");
        rt.update(|_, tx| tx.scroll_into_view("statistics-missing-1"));
        rt.frame(0.3);
        click(&mut rt, "statistics-missing-1");
        click(&mut rt, "statistics-back");
        click(&mut rt, "statistics-tab-2");
        click(&mut rt, "statistics-tab-3");
        assert_eq!(rt.state.statistics.as_ref().unwrap().tab, 3);
        rt.key(KeyEvent {
            key: Key::Escape,
            mods: Mods::default(),
        });
        rt.frame(0.3);
        assert!(rt.state.statistics.is_none());
        assert!(rt.find("discover-statistics").is_some());
    }

    #[test]
    fn statistics_count_a_matched_recording_only_once() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("stats.sqlite");
        catalog::seed_user_tracks(&path, &[1, 2]).unwrap();
        let (db, _) = catalog::open(&path).unwrap();
        let recording = db.tracks.iter().find(|t| !t.is_cortina).unwrap();
        let mut files = DiscoveryMap::new();
        files.insert(
            recording.id,
            DiscoveryFiles {
                all_restored: false,
                tracks: vec![1, 2],
            },
        );
        let result = coverage(&db, Some(&files), Language::French);
        assert!(result.lines[0].value.starts_with("1 / "));
        let first = &result.lines[1];
        assert_eq!(first.label, recording.primary);
        assert_eq!(
            first.missing.len() + 1,
            db.tracks
                .iter()
                .filter(|t| !t.is_cortina && t.primary == recording.primary)
                .count()
        );
    }

    #[test]
    fn statistics_separate_cortinas_and_count_each_tanda_once() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("stats.sqlite");
        catalog::seed_user_tracks(&path, &[1, 2, 3]).unwrap();
        let (_, s) = catalog::open(&path).unwrap();
        s.db.execute_batch(
            "UPDATE tracks SET is_local=1, play_count=id, is_cortina=(id=3);
            BEGIN;
            INSERT INTO tandas(id,title,primary_orchestra_id,musical_type_id)
              SELECT 50,'T',primary_orchestra_id,musical_type_id FROM tracks WHERE id=1;
            INSERT INTO tanda_tracks(tanda_id,position,track_id) VALUES(50,1,1),(50,2,2);
            COMMIT;",
        )
        .unwrap();
        drop(s);
        let (db, s) = catalog::open(&path).unwrap();
        let r = Report::load(&db, &s, Some(&DiscoveryMap::new()), Language::French, 0).unwrap();
        assert_eq!(r.count, 2);
        assert_eq!(r.tabs[0][0].lines[0].track, Some(2));
        assert_eq!(r.tabs[0][3].lines[0].track, Some(3));
        assert_eq!(r.tabs[2][0].lines[0].value, "1");
        assert_eq!(r.tabs[2][4].lines[0].track, Some(1));
        assert_eq!(r.tabs[2][5].lines[0].track, Some(2));
        s.db.execute_batch(
            "INSERT INTO broadcast_plays(track_id,group_position,group_size,played_at)
            VALUES(1,1,2,unixepoch('now','-31 days')),(2,2,2,unixepoch('now','-31 days')),
                  (2,2,2,unixepoch()),(1,1,2,unixepoch()),(2,2,2,unixepoch());",
        )
        .unwrap();
        let (recent, played) = history(&s, 1, &r.tandas, Language::French).unwrap();
        assert_eq!(recent[&1], 1);
        assert_eq!(recent[&2], 2);
        assert_eq!(played.lines[0].value, "1");
        assert_eq!(
            history(&s, 2, &r.tandas, Language::French).unwrap().1.lines[0].value,
            "2"
        );
    }
}
