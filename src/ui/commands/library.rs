use super::*;
use crate::catalog::Settings;
const KEY: &str = "command_palette_v1";

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Preferences {
    pub recent: Vec<String>,
    pub tandas: Vec<i64>,
    pub commands: Vec<Action>,
    pub usage: HashMap<Action, u32>,
    pub visits: HashMap<i64, u32>,
}

impl Preferences {
    pub fn load(s: Option<&Settings>) -> Self {
        s.and_then(|s| {
            s.db.query_row("SELECT value FROM settings WHERE key=?1", [KEY], |r| {
                r.get::<_, String>(0)
            })
            .ok()
        })
        .and_then(|v| serde_json::from_str(&v).ok())
        .unwrap_or_default()
    }

    pub fn pinned(&self, choice: Choice) -> bool {
        match choice {
            Choice::Command(a) => self.commands.contains(&a),
            Choice::Result(Item::Tanda(id)) => self.tandas.contains(&id),
            _ => false,
        }
    }
}

pub(super) fn save(app: &mut App) {
    if let Ok((_, s)) = &app.catalog {
        if let Err(e) = s.write(KEY, &serde_json::to_string(&app.commands.prefs).unwrap()) {
            app.error = Some((Palette.name(app.language()), e.to_string()));
        }
    }
}

pub(super) fn remember(app: &mut App, a: Option<Action>, item: Option<Item>) {
    let Some(p) = app.commands.popup.as_ref() else {
        return;
    };
    let q = p.query.text.trim();
    let prefs = &mut app.commands.prefs;
    if !q.is_empty() && q.len() <= 256 && ![">", "t:", "ta:", "c:", "d:"].contains(&q) {
        prefs.recent.retain(|v| v != q);
        prefs.recent.insert(0, q.to_owned());
        prefs.recent.truncate(8);
    }
    if let Some(a) = a {
        let n = prefs.usage.entry(a).or_default();
        *n = n.saturating_add(1);
    }
    if let Some(Item::Track(id, _)) = item {
        let n = prefs.visits.entry(id).or_default();
        *n = n.saturating_add(1);
        if prefs.visits.len() > 512 {
            prefs.visits.retain(|_, v| {
                *v /= 2;
                *v > 0
            });
        }
    }
    save(app);
}

fn toggle<T: PartialEq>(list: &mut Vec<T>, value: T) {
    if let Some(i) = list.iter().position(|v| v == &value) {
        list.remove(i);
    } else {
        list.insert(0, value);
    }
}

pub(super) fn pin(app: &mut App, choice: Choice) {
    let prefs = &mut app.commands.prefs;
    match choice {
        Choice::Command(a) => toggle(&mut prefs.commands, a),
        Choice::Result(Item::Tanda(id)) => toggle(&mut prefs.tandas, id),
        _ => return,
    }
    save(app);
    if let Some(p) = &mut app.commands.popup {
        if p.item.is_none() {
            p.previous = p.index.and_then(|i| p.rows.get(i)).map(|r| r.choice);
            p.last = None;
        }
    }
    refresh(app);
}

pub(super) fn play_history(s: &Settings) -> HashMap<i64, (i64, String)> {
    let mut result = HashMap::new();
    for table in ["tracks", "builtin_tracks"] {
        let sql = format!(
            "SELECT id, unixepoch(last_played_at), datetime(last_played_at,'localtime')
                           FROM {table} WHERE last_played_at IS NOT NULL"
        );
        let Ok(mut statement) = s.db.prepare(&sql) else {
            continue;
        };
        if let Ok(rows) = statement.query_map([], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?)))) {
            result.extend(rows.flatten());
        };
    }
    result
}

impl Popup {
    pub fn track<'a>(&self, db: &'a Catalog, id: i64, tab: Tab) -> Option<&'a Track> {
        if tab == Tab::Database {
            db.tracks.get(*self.discovery.get(&id)?)
        } else {
            db.music_tracks.get(*self.tracks.get(&id)?)
        }
        .filter(|t| t.id == id)
    }
    pub fn selected(&self) -> Option<Choice> {
        self.index.and_then(|i| self.rows.get(i)).map(|r| r.choice)
    }
}

pub(super) fn split(query: &str) -> (Option<Tab>, &str) {
    let query = query.trim_start();
    for tab in SOURCES.into_iter().chain([Tab::Broadcast]) {
        let n = prefix(tab).len();
        if query
            .get(..n)
            .is_some_and(|s| s.eq_ignore_ascii_case(prefix(tab)))
        {
            return (Some(tab), &query[n..]);
        }
    }
    (None, query)
}

#[derive(Default)]
pub(super) struct Query {
    pub words: Vec<String>,
    filters: Vec<Filter>,
    phrase: String,
}
enum Filter {
    Years(i32, i32),
    Bpm(f64, f64),
    Genre(String),
    Singer(String),
    Tag(String),
    Favourites,
    Before(i64),
    Length(char, f64),
    Instrumental,
    Invalid,
}

fn bounds<T: std::str::FromStr>(s: &str) -> Option<(T, T)> {
    let (a, b) = s.split_once('-').unwrap_or((s, s));
    Some((a.parse().ok()?, b.parse().ok()?))
}

fn length(v: &str) -> Option<Filter> {
    let op = v
        .chars()
        .next()
        .filter(|c| matches!(c, '<' | '>'))
        .unwrap_or('=');
    let v = v.trim_start_matches(['<', '>', '=']);
    let seconds = if let Some((m, s)) = v.split_once(':') {
        m.parse::<f64>().ok()? * 60. + s.parse::<f64>().ok()?
    } else {
        v.trim_end_matches(['s', 'm']).parse::<f64>().ok()?
            * if v.ends_with('m') { 60. } else { 1. }
    };
    Some(Filter::Length(op, seconds))
}

impl Query {
    pub fn parse(raw: &str) -> Self {
        use Filter::*;
        let mut q = Self::default();
        for token in raw.to_lowercase().split_whitespace() {
            let (field, value) = token.split_once(':').unwrap_or((token, ""));
            let k = catalog::key(value);
            let f = match catalog::key(field).as_str() {
                "favoris" | "favorites" | "favoritos" => Favourites,
                "instrumental" | "instru" => Instrumental,
                "genre" | "genero" if token.contains(':') => Genre(k),
                "chanteur" | "singer" | "cantor" if token.contains(':') => Singer(k),
                "tag" | "etiqueta" if token.contains(':') => Tag(k),
                "bpm" if token.contains(':') => {
                    bounds(value).map(|(a, b)| Bpm(a, b)).unwrap_or(Invalid)
                }
                "duree" | "duration" | "duracion" if token.contains(':') => {
                    length(value).unwrap_or(Invalid)
                }
                "nonjoue" | "unplayed" | "sinreproducir" if token.contains(':') => {
                    let now = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_secs() as i64;
                    value
                        .trim_end_matches(['j', 'd'])
                        .parse::<u32>()
                        .ok()
                        .map(|n| Before(now - i64::from(n) * 86400))
                        .unwrap_or(Invalid)
                }
                _ if token.len() == 9
                    && token.as_bytes()[4] == b'-'
                    && bounds::<i32>(token).is_some() =>
                {
                    let (a, b) = bounds(token).unwrap();
                    Years(a, b)
                }
                _ if token.len() == 4
                    && token
                        .parse::<i32>()
                        .is_ok_and(|v| (1800..=2100).contains(&v)) =>
                {
                    let y = token.parse().unwrap();
                    Years(y, y)
                }
                _ => {
                    q.words.extend(catalog::search_words(token));
                    continue;
                }
            };
            q.filters.push(f);
        }
        q.phrase = q.words.concat();
        q
    }
    pub fn filtered(&self) -> bool {
        !self.filters.is_empty()
    }
    pub fn duration(&self) -> bool {
        self.filters.iter().any(|f| matches!(f, Filter::Length(..)))
    }
    fn accepts(&self, app: &App, p: &Popup, t: &Track, fav: bool) -> bool {
        use Filter::*;
        self.filters.iter().all(|f| match f {
            Years(a, b) => t.year.is_some_and(|y| (*a..=*b).contains(&y)),
            Bpm(a, b) => t.bpm.is_some_and(|v| (*a..=*b).contains(&v)),
            Genre(v) => [t.track_type.as_str(), t.genre.as_deref().unwrap_or("")]
                .iter()
                .any(|s| catalog::key(s).contains(if v == "valse" { "vals" } else { v })),
            Singer(v) => t.singers.iter().any(|s| catalog::key(s).contains(v)),
            Tag(v) => t.tags.iter().any(|s| catalog::key(s).contains(v)),
            Favourites => fav,
            Instrumental => t.is_instrumental(),
            Before(cutoff) => p.played.get(&t.id).is_none_or(|(time, _)| time < cutoff),
            Length(op, s) => app.audio.track_duration(t).is_some_and(|d| match op {
                '<' => d.as_secs_f64() < *s,
                '>' => d.as_secs_f64() > *s,
                _ => d.as_secs() == *s as u64,
            }),
            Invalid => false,
        })
    }
    fn rank(&self, t: &Track, title: &str) -> u8 {
        if self.phrase.is_empty() || title == self.phrase {
            0
        } else if title.starts_with(&self.phrase) {
            1
        } else if title.contains(&self.phrase) {
            2
        } else if catalog::key(&t.primary).contains(&self.phrase)
            || t.singers
                .iter()
                .any(|s| catalog::key(s).contains(&self.phrase))
        {
            3
        } else {
            4
        }
    }
}

pub(super) fn completions(raw: &str, l: Language) -> Vec<Row> {
    let last = raw.split_whitespace().last().unwrap_or("");
    if last.len() < 2 || raw.ends_with(char::is_whitespace) || catalog::key(last).is_empty() {
        return vec![];
    }
    let fields = [
        ("genre:", "genre:tango"),
        ("bpm:", "bpm:60-65"),
        ("tag:", "tag:energia"),
        (l.tr("singer:", "chanteur:", "cantor:"), "Echagüe"),
        (l.tr("duration:", "duree:", "duracion:"), "<3m"),
        (l.tr("unplayed:", "nonjoue:", "sinreproducir:"), "30d"),
        (l.tr("favorites", "favoris", "favoritos"), "★"),
    ];
    fields
        .into_iter()
        .filter(|(s, _)| {
            catalog::key(s).starts_with(&catalog::key(last)) && *s != last && !last.contains(':')
        })
        .map(|(s, example)| Row {
            label: s.into(),
            detail: example.into(),
            choice: Choice::Complete(s),
        })
        .collect()
}

pub(super) fn results(app: &App, p: &Popup, q: &Query, tab: Tab, limit: usize) -> Vec<Row> {
    let Ok((db, _)) = &app.catalog else {
        return vec![];
    };
    let prefs = &app.commands.prefs;
    let detail = tab_label(tab, app.language());
    let mut rows = Vec::new();
    if tab == Tab::Tandas {
        let excluded = p.append.as_ref().map(|target| {
            app.music.tandas.iter()
                .filter(|t| t.tracks().contains(&target.track))
                .map(|t| t.id())
                .collect::<HashSet<_>>()
        });
        let mut found = p
            .tandas
            .iter()
            .filter(|(id, _, s)| {
                !excluded.as_ref().is_some_and(|ids| ids.contains(id))
                    && matches(&q.words, s)
                    && q.filters.iter().all(|f| match f {
                        Filter::Favourites => prefs.tandas.contains(id),
                        Filter::Tag(v) => s.contains(v),
                        Filter::Genre(v) => s.contains(if v == "valse" { "vals" } else { v }),
                        _ => tandas::track_order(app, Some(*id)).is_some_and(|tracks| {
                            tracks.iter().any(|i| {
                                p.track(db, *i, Tab::Music).is_some_and(|track| {
                                    q.accepts(app, p, track, prefs.tandas.contains(id))
                                })
                            })
                        }),
                    })
            })
            .collect::<Vec<_>>();
        found.sort_by_cached_key(|(id, name, _)| {
            (
                !catalog::key(name).starts_with(&q.phrase),
                !prefs.tandas.contains(id),
            )
        });
        for (id, name, _) in found.into_iter().take(limit + 1) {
            rows.push(Row {
                label: name.clone(),
                detail: detail.into(),
                choice: Choice::Result(Item::Tanda(*id)),
            });
        }
    } else {
        let tracks = if tab == Tab::Database {
            &db.tracks
        } else {
            &db.music_tracks
        };
        let mut found = Vec::new();
        for t in tracks {
            if tab != Tab::Database && t.is_cortina != (tab == Tab::Cortinas) {
                continue;
            }
            if !q.words.is_empty() && !t.matches_search(&q.words) && !matches(&q.words, &t.search) {
                continue;
            }
            let fav = db.liked_tracks.contains(&t.id);
            if !q.accepts(app, p, t, fav) {
                continue;
            }
            let title = catalog::key(&t.title);
            let local = tab != Tab::Database || app.discovery_has_file(t.id);
            let visits = prefs.visits.get(&t.id).copied().unwrap_or(0);
            let rank = (q.rank(t, &title), !local, !fav, std::cmp::Reverse(visits));
            found.push((rank, title, t, rank));
        }
        // Keep versions adjacent and give each title the rank of its best match.
        let mut best = HashMap::new();
        for (rank, title, _, _) in &found {
            let old = best.entry(title.clone()).or_insert(*rank);
            *old = (*old).min(*rank);
        }
        for (_, title, _, group) in &mut found {
            *group = best[title.as_str()];
        }
        let compare = |a: &(_, String, &Track, _), b: &(_, String, &Track, _)| {
            (a.3, &a.1, a.0, &a.2.date, a.2.id).cmp(&(b.3, &b.1, b.0, &b.2.date, b.2.id))
        };
        if found.len() > limit + 1 {
            found.select_nth_unstable_by(limit, compare);
            found.truncate(limit + 1);
        }
        found.sort_unstable_by(compare);
        for (_, _, t, _) in found {
            rows.push(Row {
                label: t.title.clone(),
                detail: detail.into(),
                choice: Choice::Result(Item::Track(t.id, tab)),
            });
        }
    }
    if rows.len() > limit {
        rows.pop();
        rows.push(Row {
            label: app
                .language()
                .tr(
                    "Show more results",
                    "Afficher plus de résultats",
                    "Mostrar más resultados",
                )
                .into(),
            detail: detail.into(),
            choice: Choice::More(tab),
        });
    }
    rows
}
