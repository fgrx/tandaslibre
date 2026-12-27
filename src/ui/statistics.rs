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
}

fn time(d: Duration, l: Language) -> String {
    let s = d.as_secs();
    let mut parts = Vec::new();
    for (n, one, many) in [
        (
            s / 86400,
            l.tr("day", "jour", "día"),
            l.tr("days", "jours", "días"),
        ),
        (
            s / 3600 % 24,
            l.tr("hour", "heure", "hora"),
            l.tr("hours", "heures", "horas"),
        ),
        (
            s / 60 % 60,
            l.tr("minute", "minute", "minuto"),
            l.tr("minutes", "minutes", "minutos"),
        ),
        (
            s % 60,
            l.tr("second", "seconde", "segundo"),
            l.tr("seconds", "secondes", "segundos"),
        ),
    ] {
        if n > 0 {
            parts.push(format!("{n} {}", if n == 1 { one } else { many }));
        }
    }
    let Some(last) = parts.pop() else {
        return l.tr("0 seconds", "0 seconde", "0 segundos").into();
    };
    if parts.is_empty() {
        return last;
    }
    format!("{} {} {last}", parts.join(", "), l.tr("and", "et", "y"))
}

fn known(name: &str) -> bool {
    !name
        .trim()
        .eq_ignore_ascii_case(crate::library::UNKNOWN_ORCHESTRA)
}

fn included(t: &Track) -> bool {
    known(if t.is_cortina { t.credit() } else { &t.primary }) && known(&t.title)
}

impl Timing {
    fn measure(db: &Catalog, audio: &AudioUi, report: &Report, l: Language) -> Self {
        let mut total = Duration::ZERO;
        let mut played = Duration::ZERO;
        let mut known = 0;
        for t in &db.music_tracks {
            if t.is_cortina || !included(t) {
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
        Self {
            revision: Some(audio.durations_revision),
            collection: duration(total),
            played: duration(played),
        }
    }
}

struct Report {
    tabs: [Vec<Group>; 4],
    count: usize,
    plays: HashMap<i64, u64>,
    summary: String,
    favourite: Option<(String, u64)>,
    shares: [(&'static str, u64, u64); 3],
}

struct Group {
    name: &'static str,
    lines: Vec<Line>,
}

struct Line {
    label: String,
    credit: Option<String>,
    orchestra: Option<i64>,
    rank: Option<usize>,
    value: String,
    bar: Option<f32>,
    track: Option<i64>,
    missing: Vec<String>,
}

impl Line {
    fn new(label: impl Into<String>, value: impl ToString) -> Self {
        Self {
            label: label.into(),
            credit: None,
            orchestra: None,
            rank: None,
            value: value.to_string(),
            bar: None,
            track: None,
            missing: vec![],
        }
    }

    fn recording(t: &Track, value: impl ToString) -> Self {
        let mut line = Self::new(&t.title, value);
        let artist = if t.is_cortina { t.credit() } else { &t.primary };
        line.credit = Some(
            [artist, &t.date]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" · "),
        );
        line.orchestra = (!t.is_cortina).then_some(t.primary_orchestra_id);
        line
    }
}

type Counts = HashMap<String, u64>;
fn add(counts: &mut Counts, key: &str, n: u64) {
    if n > 0 && !key.is_empty() && known(key) {
        *counts.entry(key.to_owned()).or_default() += n;
    }
}

fn pct(a: u64, b: u64) -> String {
    if b == 0 {
        "—".into()
    } else {
        let value = format!("{:.1}", 100. * a as f64 / b as f64);
        format!("{} %", value.trim_end_matches(".0"))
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
                let mut line = Line::new(k, n);
                line.rank = Some(i + 1);
                line.bar = Some(n as f32 / max as f32);
                line
            })
            .collect(),
    }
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
                let mut line = Line::recording(t, n);
                line.rank = Some(i + 1);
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
    for t in db.tracks.iter().filter(|t| !t.is_cortina && included(t)) {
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
        line.bar = Some(a as f32 / b.max(1) as f32);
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
        let tracks: HashMap<_, _> = db
            .tracks
            .iter()
            .chain(&db.music_tracks)
            .filter(|t| included(t))
            .map(|t| (t.id, t))
            .collect();
        let mut tandas = crate::tandas::read(&s.db, None)?;
        tandas.retain(|t| {
            t.orchestra().is_none_or(known)
                && t.membership_label(l).split('·').all(known)
                && t.tracks().iter().all(|id| tracks.contains_key(id))
        });
        let (plays, played_tandas) = history(s, period, &tandas, l)?;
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
            for singer in t.singers.iter().filter(|s| known(s)) {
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
        for tanda in &tandas {
            let items = tanda.tracks();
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
        }
        let mut collection = HashMap::<&str, [u64; 2]>::new();
        let mut artists = HashSet::new();
        let mut dates = Counts::new();
        let mut count = 0;
        let mut explored = 0;
        let mut versions = 0;
        for t in db
            .music_tracks
            .iter()
            .filter(|t| !t.is_cortina && included(t))
        {
            let played = plays.contains_key(&t.id);
            count += 1;
            explored += played as u64;
            versions += (!t.alternate_files.is_empty()) as u64;
            let row = collection.entry(&t.primary).or_default();
            row[0] += 1;
            row[1] += played as u64;
            artists.extend(t.singers.iter().filter(|s| known(s)));
            if let Some(y) = t.year {
                add(&mut dates, &y.to_string(), 1);
            }
        }
        let favourite = orchestras
            .iter()
            .max_by(|a, b| a.1.cmp(b.1).then(b.0.cmp(a.0)))
            .map(|(name, &n)| (name.clone(), n));
        let mut facts = vec![];
        for (label, counts) in [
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
                facts.push(Line::new(label, format!("{name} · {}", play_count(l, *n))));
            }
        }
        if let Some((name, [all, played])) = collection
            .iter()
            .max_by_key(|(name, v)| (v[0] - v[1], **name))
            .filter(|(_, v)| v[0] > v[1])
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
        let most = top(
            l.tr("Top 50 · Tracks", "Top 50 · Morceaux", "Top 50 · Temas"),
            &tracks,
            &plays,
            false,
        );
        let share: u64 = most.lines.iter().filter_map(|r| plays.get(&r.track?)).sum();
        let summary = format!(
            "{count} {}    ·    {} {}    ·    {} tandas    ·    {total} {}",
            l.tr("tracks", "morceaux", "temas"),
            collection.len(),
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
        let cortinas = top("Cortinas", &tracks, &plays, true);
        Ok(Self {
            favourite,
            shares: [
                (
                    l.tr(
                        "Collection explored",
                        "Collection explorée",
                        "Colección explorada",
                    ),
                    explored,
                    count,
                ),
                (
                    l.tr(
                        "Pre-1960 recordings",
                        "Enregistrements avant 1960",
                        "Grabaciones anteriores a 1960",
                    ),
                    before,
                    dated,
                ),
                (
                    l.tr("Top 50 share", "Part du top 50", "Peso del top 50"),
                    share,
                    total,
                ),
            ],
            summary,
            count: count as usize,
            plays,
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
                ],
                vec![Group {
                    name: l.tr("My habits", "Mes habitudes", "Mis hábitos"),
                    lines: facts,
                }],
            ],
        })
    }
}

const PAGE: usize = 10;

fn progress(kit: &Kit, fraction: f32) -> El {
    row()
        .w_full()
        .h(5.)
        .radius(2.5)
        .fill(kit.c.layer_01.mix(kit.c.text_base, 0.12))
        .child(
            el().h(5.)
                .radius(2.5)
                .grow(fraction)
                .fill(kit.c.text_accent),
        )
        .child(el().grow(1. - fraction))
}

fn play_count(l: Language, n: u64) -> String {
    let unit = if n == 1 {
        l.tr("play", "diffusion", "difusión")
    } else {
        l.tr("plays", "diffusions", "difusiones")
    };
    format!("{n} {unit}")
}

fn curiosities(app: &App, kit: &Kit, report: &Report, timing: &Timing, narrow: bool) -> El {
    let l = app.language();
    let mut body = col().w_full().gap(16.);
    if let Some((name, n)) = &report.favourite {
        let portrait = app
            .catalog
            .as_ref()
            .ok()
            .and_then(|(db, _)| db.orchestras.iter().find(|o| o.name == *name))
            .map(|o| orchestra_portrait(app, o, kit, if narrow { 56. } else { 84. }));
        body = body.child(
            row().w_full().center_y().gap(16.).children(portrait).child(
                col()
                    .grow(1.)
                    .min_w(0.)
                    .gap(3.)
                    .child(
                        text(l.tr(
                            "Favourite orchestra",
                            "Mon orchestre fétiche",
                            "Mi orquesta favorita",
                        ))
                        .font(kit.ty.body_medium)
                        .color(kit.c.text_muted),
                    )
                    .child(
                        text(name)
                            .font(TextStyle::new(if narrow { 21. } else { 27. }, 680.))
                            .color(kit.c.text_base)
                            .wrap(),
                    )
                    .child(
                        text(play_count(l, *n))
                            .font(kit.ty.body_medium)
                            .color(kit.c.text_accent),
                    ),
            ),
        );
    }
    let mut metrics = if narrow { col() } else { row() }.w_full().gap(16.);
    for (name, n, total) in report.shares {
        if total == 0 {
            continue;
        }
        let meter = col()
            .gap(6.)
            .child(
                text(pct(n, total))
                    .font(TextStyle::new(21., 650.))
                    .color(kit.c.text_base),
            )
            .child(progress(kit, n as f32 / total as f32))
            .child(text(name).font(kit.ty.ui).color(kit.c.text_muted).wrap());
        metrics = metrics.child(if narrow {
            meter.w_full()
        } else {
            meter.w(0.).grow(1.).min_w(0.)
        });
    }
    if report.shares.iter().any(|s| s.2 > 0) {
        body = body.child(metrics);
    }
    let duration = Line::new(
        l.tr(
            "My endless milonga",
            "Ma milonga sans fin",
            "Mi milonga sin fin",
        ),
        &timing.collection,
    );
    let mut facts = col().w_full().gap(2.);
    for line in report.tabs[3][0]
        .lines
        .iter()
        .chain((timing.collection != "—").then_some(&duration))
    {
        facts = facts.child(display_line(app, kit, line, 0, narrow));
    }
    if report.favourite.is_none() {
        facts = facts.child(copy(
            l.tr(
                "Play tracks in Broadcast to discover your favourite orchestra.",
                "Diffusez des morceaux pour découvrir votre orchestre fétiche.",
                "Difunde temas para descubrir tu orquesta favorita.",
            ),
            kit,
        ));
    }
    body.child(facts)
}

fn display_line(app: &App, kit: &Kit, line: &Line, index: usize, narrow: bool) -> El {
    let l = app.language();
    let mut row_view = row().w_full().center_y().gap(10.).py(5.);
    if let Some(rank) = line.rank {
        row_view = row_view.child(
            text(format!("{rank:02}"))
                .w(28.)
                .font(kit.ty.ui)
                .color(kit.c.text_muted),
        );
    }
    if let Some(o) = line.orchestra.and_then(|id| {
        app.catalog
            .as_ref()
            .ok()?
            .0
            .orchestras
            .iter()
            .find(|o| o.id == id)
    }) {
        row_view = row_view.child(orchestra_portrait(app, o, kit, 40.));
    }
    let mut actions = row().center_y().gap(4.);
    if let Some(id) = line.track {
        let preview = PreviewTrack {
            id,
            playlist_entry: None,
            as_cortina: false,
        };
        let listen = l.tr("Preview", "Préécouter", "Escuchar");
        let (glyph, label, help) =
            app.audio
                .preview_action(PreviewSource::Track(preview), l, listen, listen);
        actions = actions.child(
            IconButton::new(glyph)
                .label(label)
                .help(help)
                .variant(IconButtonVariant::Neutral)
                .on_press(move |app: &mut App| {
                    if let Ok((db, s)) = &app.catalog {
                        if let Some(t) = db.find_track(id) {
                            app.audio.search(s, db, t, PlaybackMode::Preview, None);
                        }
                    }
                })
                .build(kit)
                .key(format!("statistics-preview-{id}")),
        );
    }
    let mut label = col().grow(1.).min_w(0.).gap(4.).child(
        text(&line.label)
            .font(if line.credit.is_some() {
                kit.ty.body_medium
            } else {
                kit.ty.body
            })
            .color(kit.c.text_base)
            .wrap(),
    );
    if let Some(credit) = line.credit.as_ref().filter(|s| !s.is_empty()) {
        label = label.child(text(credit).font(kit.ty.ui).color(kit.c.text_muted).wrap());
    }
    if let Some(fraction) = line.bar {
        label = label.child(progress(kit, fraction));
    }
    let number = text(&line.value)
        .font(kit.ty.body_medium)
        .color(kit.c.text_accent)
        .wrap();
    if line.value.is_empty() {
        row_view = row_view.child(label);
    } else if narrow || line.value.chars().count() > 23 {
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
    if line.credit.is_some() {
        row_view = row_view.child(actions);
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
    let mut body = col().w_full().gap(5.);
    let mut header = row()
        .w_full()
        .gap(6.)
        .center_y()
        .child(heading(kit, name).grow(1.).min_w(0.));
    if pages > 1 {
        let go = |name: &str, target: usize, previous: bool| {
            const LEFT: Icon = Icon::svg(
                "stats-left",
                r#"<svg viewBox="0 0 24 24"><path d="M15 5l-7 7 7 7" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/></svg>"#,
            );
            const RIGHT: Icon = Icon::svg(
                "stats-right",
                r#"<svg viewBox="0 0 24 24"><path d="M9 5l7 7-7 7" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/></svg>"#,
            );
            IconButton::new(if previous { &LEFT } else { &RIGHT })
                .label(name)
                .help(name)
                .disabled(target == page)
                .variant(IconButtonVariant::Ghost)
                .on_press(move |app: &mut App| {
                    if let Some(s) = &mut app.statistics {
                        s.pages.insert(key, target);
                    }
                })
                .build(kit)
                .key(format!("statistics-page-{key}-{previous}"))
        };
        header = header.child(
            row()
                .gap(6.)
                .center_y()
                .child(go(
                    l.tr("Previous", "Précédent", "Anterior"),
                    page.saturating_sub(1),
                    true,
                ))
                .child(
                    text(format!("{} / {pages}", page + 1))
                        .font(kit.ty.body)
                        .color(kit.c.text_muted),
                )
                .child(go(
                    l.tr("Next", "Suivant", "Siguiente"),
                    (page + 1).min(pages - 1),
                    false,
                )),
        );
    }
    body = body.child(header);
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
            _ => None,
        };
        if let Some((label, value)) = timing_line {
            content = content.child(display_line(app, kit, &Line::new(label, value), 0, narrow));
        }
        for (i, g) in report.tabs[state.tab].iter().enumerate() {
            if state.tab == 3 && i == 0 {
                content = content.child(curiosities(app, kit, report, timing, narrow));
                continue;
            }
            if i > 0 {
                content = content.child(app.divider(kit, Divider::horizontal()));
            }
            content = content.child(list(app, kit, state, i, g.name, &g.lines, narrow));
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
    let panel = col()
        .grow(1.)
        .min_h(0.)
        .w_full()
        .child(kit.scroll_bar(viewport).grow(1.).min_h(0.).shrink())
        .children(app.audio.tanda_preview(app).map(|player| {
            col()
                .key("statistics-player")
                .w_full()
                .child(app.divider(kit, Divider::horizontal()))
                .child(player.px(16.).py(8.))
        }));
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
            panel,
        ))
        .on_close(|s: &mut App| s.statistics = None)
        .build(kit, layers);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn statistics_curiosities_paginate_in_wide_and_compact_windows() {
        for w in [900., 540.] {
            let tmp = tempfile::tempdir().unwrap();
            let path = tmp.path().join("stats.sqlite");
            catalog::seed_user_tracks(&path, &[]).unwrap();
            let (db, mut s) = catalog::open(&path).unwrap();
            s.set_language(Language::French).unwrap();
            s.db.execute(
                "UPDATE builtin_tracks SET play_count=6 WHERE id BETWEEN 1 AND 13",
                [],
            )
            .unwrap();
            let mut rt = rune::App::new(spec())
                .init(move || App::new(Ok((db, s))))
                .headless_runtime((w, 820.), rune::Env::default());
            rt.frame(0.);
            rt.update(|app, _| {
                open(app);
                app.statistics.as_mut().unwrap().tab = 3;
            });
            rt.frame(0.3);
            rt.frame(0.3);
            assert!(rt
                .elements()
                .iter()
                .any(|e| e.text.as_deref() == Some("Mon orchestre fétiche") && e.visible[3] > 0.));
            rt.update(|app, _| app.statistics.as_mut().unwrap().tab = 0);
            rt.frame(0.3);
            for (key, page) in [
                ("statistics-page-0-false", 1),
                ("statistics-page-0-true", 0),
            ] {
                let (x, y) = rt.find(key).unwrap();
                assert!(x > 0. && x < w);
                rt.pointer_down(x, y);
                rt.pointer_up(x, y);
                rt.frame(0.3);
                assert_eq!(rt.state.statistics.as_ref().unwrap().pages[&0], page);
            }
        }
    }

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
    fn statistics_duration_in_words() {
        assert_eq!(
            time(
                Duration::from_secs(6 * 86400 + 5 * 3600 + 57 * 60 + 55),
                Language::French
            ),
            "6 jours, 5 heures, 57 minutes et 55 secondes"
        );
        assert_eq!(
            time(Duration::from_secs(86401), Language::French),
            "1 jour et 1 seconde"
        );
    }

    #[test]
    fn statistics_exclude_unknown_orchestras() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("stats.sqlite");
        catalog::seed_user_tracks(&path, &[1]).unwrap();
        let (_, s) = catalog::open(&path).unwrap();
        s.db.execute("UPDATE tracks SET is_local=1, play_count=20 WHERE id=1", [])
            .unwrap();
        drop(s);
        let (mut db, s) = catalog::open(&path).unwrap();
        db.music_tracks[0].primary = " Unknown ".into();
        db.tracks[0].primary = "UNKNOWN".into();
        let report =
            Report::load(&db, &s, Some(&DiscoveryMap::new()), Language::French, 0).unwrap();
        assert_eq!(report.count, 0);
        assert!(report.favourite.is_none());
        assert!(report.tabs[0][0].lines.is_empty());
        assert_eq!(report.tabs[3].len(), 1);
        for line in report.tabs.iter().flatten().flat_map(|group| &group.lines) {
            assert!(!line.label.to_lowercase().contains("unknown"));
            assert!(!line.value.to_lowercase().contains("unknown"));
        }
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
        assert_eq!(r.tabs[1].len(), 3);
        assert_eq!(r.tabs[2].len(), 3);
        let tandas = crate::tandas::read(&s.db, None).unwrap();
        s.db.execute_batch(
            "INSERT INTO broadcast_plays(track_id,group_position,group_size,played_at)
            VALUES(1,1,2,unixepoch('now','-31 days')),(2,2,2,unixepoch('now','-31 days')),
                  (2,2,2,unixepoch()),(1,1,2,unixepoch()),(2,2,2,unixepoch());",
        )
        .unwrap();
        let (recent, played) = history(&s, 1, &tandas, Language::French).unwrap();
        assert_eq!(recent[&1], 1);
        assert_eq!(recent[&2], 2);
        assert_eq!(played.lines[0].value, "1");
        assert_eq!(
            history(&s, 2, &tandas, Language::French).unwrap().1.lines[0].value,
            "2"
        );
    }
}
