//! Saved queries are kept separate from editable playlist entries and queue positions.
use super::*;
use chrono::{Datelike, Days, Months, NaiveDate};
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

mod editor;
pub(crate) use editor::{dialog, edit_button, sidebar};

fn slot(tab: Tab) -> usize {
    match tab {
        Tab::Tandas => 2,
        Tab::Cortinas => 1,
        _ => 0,
    }
}
fn title(l: Language, tab: Tab) -> &'static str {
    if tab == Tab::Tandas {
        return l.tr("Smart folders", "Dossiers intelligents", "Carpetas inteligentes");
    }
    l.tr(
        "Smart playlists",
        "Playlists intelligentes",
        "Listas inteligentes",
    )
}

macro_rules! labels {
    ($name:ident {$($v:ident: $en:literal,$fr:literal,$es:literal;)*})=>{
        #[derive(Clone,Copy,Debug,Serialize,Deserialize,PartialEq,Eq,Hash)]
        enum $name { $($v,)* }
        impl $name {
            fn label(self,l:Language)->&'static str {
                match self {$(Self::$v=>l.tr($en,$fr,$es),)*}
            }
        }
    }
}
labels!(Field {
    All:"All conditions","Toutes les conditions","Todas las condiciones";
    Any:"Any condition","Au moins une condition","Alguna condición";
    Orchestra:"Orchestra","Orchestre","Orquesta";
    Artist:"Artist","Artiste","Artista";
    Singer:"Singer","Chanteur","Cantante";
    Voice:"Vocals","Voix","Voz";
    Genre:"Genre","Genre","Género";
    MusicalType:"Type","Type","Tipo";
    Year:"Recording year","Année d’enregistrement","Año de grabación";
    Rating:"Rating","Note musicale","Valoración";
    Quality:"Sound quality","Qualité sonore","Calidad de sonido";
    Bpm:"BPM","BPM","BPM";
    Duration:"Duration (s)","Durée (s)","Duración (s)";
    Tag:"Tag","Tag","Etiqueta";
    Added:"Date added","Date d’ajout","Fecha de adición";
    Played:"Last played","Dernière diffusion","Última reproducción";
    Plays:"Play count","Nombre de diffusions","Reproducciones";
    Playlist:"Classic playlist","Playlist classique","Lista clásica";
    InTanda:"Tanda membership","Présence dans une tanda","En una tanda";
    Count:"Track count","Nombre de morceaux","Número de temas";
    Average:"Average rating","Note moyenne","Valoración media";
    Main:"Main orchestra","Orchestre principal","Orquesta principal";
    TandaGenre:"Tanda genre","Genre de la tanda","Género de la tanda";
    TandaTag:"Tanda tag","Tag de la tanda","Etiqueta de tanda";
    TandaVoice:"Tanda vocals","Voix de la tanda","Voz de la tanda";
    Created:"Creation date","Date de création","Fecha de creación";
    Name:"Title","Titre","Título";
    Date:"Recording date","Date d’enregistrement","Fecha de grabación";
    Random:"Shuffle","Aléatoire","Aleatorio";
});
use Field::Duration;
use Field::*;
#[cfg(test)]
mod tests;
labels!(Op {
    Is:"is","est","es";
    Not:"is not","n’est pas","no es";
    Min:"at least","au moins","al menos";
    Max:"at most","au plus","como máximo";
    Between:"between","entre","entre";
    Empty:"is empty","non renseigné","sin datos";
    Present:"is set","renseigné","con datos";
    Since:"within","depuis","desde";
    Before:"before","avant","antes de";
    After:"on or after","à partir du","a partir del";
    Older:"not within","pas depuis","no desde";
});
impl Field {
    fn group(self) -> bool {
        matches!(self, All | Any)
    }
    fn choices(self) -> bool {
        matches!(
            self,
            Orchestra
                | Artist
                | Singer
                | Voice
                | Genre
                | MusicalType
                | Tag
                | Playlist
                | Main
                | TandaGenre
                | TandaTag
                | TandaVoice
        )
    }
    fn date(self) -> bool {
        matches!(self, Added | Created | Played)
    }
    fn ops(self) -> &'static [Op] {
        use Op::*;
        if self.date() {
            &[Since, Older, After, Before, Empty, Present]
        } else if self == InTanda {
            &[Present, Empty]
        } else if self.choices() {
            &[Is, Not, Empty, Present]
        } else {
            &[Is, Not, Min, Max, Between, Empty, Present]
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
struct Rule {
    field: Field,
    op: Op,
    values: Vec<String>,
    children: Vec<Rule>,
}
impl Rule {
    fn rows(&self) -> usize {
        1 + usize::from(self.field.group()) + self.children.iter().map(Self::rows).sum::<usize>()
    }
    fn uses(&self, field: Field) -> bool {
        self.field == field || self.children.iter().any(|r| r.uses(field))
    }
    fn new(field: Field, op: Op, values: &[&str]) -> Self {
        Self {
            field,
            op,
            values: values.iter().map(|s| s.to_string()).collect(),
            children: vec![],
        }
    }
    fn group(children: Vec<Self>) -> Self {
        Self {
            children,
            ..Self::new(All, Op::Is, &[])
        }
    }
    fn needs_value(&self) -> bool {
        !matches!(self.op, Op::Empty | Op::Present)
    }
    fn valid(&self) -> bool {
        if self.field.group() {
            return !self.children.is_empty() && self.children.iter().all(Self::valid);
        }
        if !self.needs_value() {
            return true;
        }
        let Some(a) = self.values.first() else {
            return false;
        };
        if self.field.choices() {
            return true;
        }
        if self.field.date() {
            return match self.op {
                Op::Since | Op::Older => {
                    period(a, NaiveDate::from_ymd_opt(2000, 1, 1).unwrap()).is_some()
                }
                _ => date(a).is_some(),
            };
        }
        let number = |x: &String| x.parse::<f64>().ok().filter(|v| v.is_finite() && *v >= 0.);
        number(a).is_some_and(|n| {
            self.op != Op::Between || self.values.get(1).and_then(number).is_some_and(|b| b >= n)
        })
    }
    fn matches(&self, item: &Item, tracks: &HashMap<i64, Item>, today: NaiveDate) -> bool {
        match self.field {
            All => self.children.iter().all(|r| r.matches(item, tracks, today)),
            Any => self.children.iter().any(|r| r.matches(item, tracks, today)),
            f if item.members.is_some()
                && matches!(
                    f,
                    Orchestra
                        | Singer
                        | Voice
                        | Genre
                        | MusicalType
                        | Tag
                        | Year
                        | Quality
                        | Bpm
                        | Playlist
                ) =>
            {
                item.members
                    .iter()
                    .flatten()
                    .filter_map(|id| tracks.get(id))
                    .any(|t| self.test(t, today))
            }
            _ => self.test(item, today),
        }
    }
    fn test(&self, item: &Item, today: NaiveDate) -> bool {
        use Op::*;
        let values = item.values(self.field);
        let a = self.values.first().map_or("", String::as_str);
        match self.op {
            Empty => values.is_empty(),
            Present => !values.is_empty(),
            Since | Older | Before | After => {
                let cutoff = if matches!(self.op, Since | Older) {
                    period(a, today)
                } else {
                    date(a)
                };
                let at = values.first().and_then(|s| date(s));
                if self.op == Older && at.is_none() {
                    return true;
                }
                at.zip(cutoff).is_some_and(|(d, c)| {
                    if matches!(self.op, Before | Older) {
                        d < c
                    } else {
                        d >= c
                    }
                })
            }
            _ if self.field.choices() => {
                values.iter().any(|v| self.values.contains(v)) != (self.op == Not)
            }
            _ => {
                let Some(v) = values.first().and_then(|s| s.parse::<f64>().ok()) else {
                    return false;
                };
                let Ok(n) = a.parse::<f64>() else {
                    return false;
                };
                match self.op {
                    Min => v >= n,
                    Max => v <= n,
                    Is => v == n,
                    Not => v != n,
                    Between => {
                        v >= n
                            && self
                                .values
                                .get(1)
                                .and_then(|s| s.parse::<f64>().ok())
                                .is_some_and(|b| v <= b)
                    }
                    _ => false,
                }
            }
        }
    }
    fn describe(&self, l: Language, data: &Data) -> String {
        if self.field.group() {
            let join = if self.field == All {
                " – "
            } else {
                l.tr(" or ", " ou ", " o ")
            };
            return self
                .children
                .iter()
                .map(|r| {
                    let name = r.describe(l, data);
                    if r.field.group() && r.children.len() > 1 && r.field != self.field {
                        format!("({name})")
                    } else {
                        name
                    }
                })
                .collect::<Vec<_>>()
                .join(join);
        }
        let label = self.field.label(l);
        match (self.field, self.op) {
            (InTanda, Op::Empty) => {
                return l.tr("Outside tandas", "Hors tanda", "Sin tanda").into()
            }
            (InTanda, Op::Present) => {
                return l.tr("In a tanda", "Dans une tanda", "En una tanda").into()
            }
            (Rating, Op::Empty) => return l.tr("Unrated", "Sans note", "Sin valoración").into(),
            (Played, Op::Empty) => {
                return l
                    .tr("Never played", "Jamais diffusés", "Nunca reproducidos")
                    .into()
            }
            _ => {}
        }
        if !self.needs_value() {
            return format!("{label} {}", self.op.label(l));
        }
        let v = self
            .values
            .iter()
            .map(|s| data.label(self.field, s, l))
            .collect::<Vec<_>>()
            .join(if self.op == Op::Between { "–" } else { ", " });
        if self.field.choices() && self.op == Op::Is || self.op == Op::Between && self.field == Year
        {
            v
        } else if self.field == Rating && self.op == Op::Min {
            format!("{v}★+")
        } else {
            format!("{label} {} {v}", self.op.label(l))
        }
    }
}
fn date(s: &str) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(s.get(..10)?, "%Y-%m-%d").ok()
}
fn period(s: &str, today: NaiveDate) -> Option<NaiveDate> {
    if s == "year" {
        return today.with_ordinal(1);
    }
    if let Some(n) = s.strip_suffix('m') {
        return today.checked_sub_months(Months::new(n.parse().ok()?));
    }
    let days = s.parse::<u64>().ok()?.checked_sub(1)?;
    today.checked_sub_days(Days::new(days))
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
struct Query {
    root: Rule,
    sort: Field,
    desc: bool,
    template: Option<usize>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Entry {
    id: u64,
    parent: u64,
    name: String,
    query: Option<Query>,
}
impl Entry {
    fn label(&self, l: Language, data: &Data) -> String {
        if !self.name.is_empty() {
            return self.name.clone();
        }
        let Some(q) = &self.query else {
            return String::new();
        };
        if let Some(n) = q.template {
            return match n {
                0 => l.tr("My favorites", "Mes favoris", "Mis favoritos"),
                1 => l.tr("Recently added", "Ajouts récents", "Añadidos recientemente"),
                2 => l.tr("Never played", "Jamais diffusés", "Nunca reproducidos"),
                3 => l.tr(
                    "Not played in 6 months",
                    "Non diffusés depuis 6 mois",
                    "Sin reproducir en 6 meses",
                ),
                4 => l.tr("Outside tandas", "Morceaux hors tanda", "Temas sin tanda"),
                _ => l.tr("Unrated", "Sans note", "Sin valoración"),
            }
            .into();
        }
        q.root.describe(l, data)
    }
}
fn defaults(i: usize) -> Vec<Entry> {
    use Op::*;
    let added = if i == 2 { Created } else { Added };
    [
        (Rating, Min, "4"),
        (added, Since, "30"),
        (Plays, Is, "0"),
        (Played, Older, "6m"),
        (InTanda, Empty, ""),
        (Rating, Empty, ""),
    ]
    .into_iter()
    .enumerate()
    .filter(|(n, _)| *n != 4 || i == 0)
    .map(|(n, (f, op, v))| Entry {
        id: n as u64 + 1,
        parent: 0,
        name: String::new(),
        query: Some(Query {
            root: Rule::group(vec![Rule::new(f, op, &[v])]),
            sort: added,
            desc: true,
            template: Some(n),
        }),
    })
    .collect()
}

#[derive(Default)]
struct Item {
    fields: HashMap<Field, Vec<String>>,
    members: Option<Vec<i64>>,
}
impl Item {
    fn put(&mut self, f: Field, s: impl ToString) {
        let v = s.to_string();
        if !v.is_empty() {
            self.fields.entry(f).or_default().push(v)
        }
    }
    fn values(&self, f: Field) -> &[String] {
        self.fields.get(&f).map_or(&[], Vec::as_slice)
    }
    fn first(&self, f: Field) -> &str {
        self.values(f).first().map_or("", String::as_str)
    }
}
#[derive(Default)]
struct Data {
    tracks: HashMap<i64, Item>,
    tandas: HashMap<i64, Item>,
    playlists: BTreeMap<String, String>,
    today: NaiveDate,
    timings: Option<u64>,
}
impl Data {
    fn label(&self, f: Field, s: &str, l: Language) -> String {
        match (f, s) {
            (Voice | TandaVoice, "i") => {
                l.tr("Instrumental", "Instrumental", "Instrumental").into()
            }
            (Voice | TandaVoice, "v") => l.tr("Vocal", "Chanté", "Cantado").into(),
            (TandaVoice, "mix") => l.tr("Mixed", "Mixte", "Mixto").into(),
            (Playlist, _) => self
                .playlists
                .get(s)
                .cloned()
                .unwrap_or_else(|| format!("#{s}")),
            (Added | Created | Played, "year") => {
                l.tr("This year", "Cette année", "Este año").into()
            }
            (Added | Created | Played, "1") => l.tr("Today", "Aujourd’hui", "Hoy").into(),
            (Added | Created | Played, _) if s.ends_with('m') => format!(
                "{} {}",
                s.trim_end_matches('m'),
                l.tr("months", "mois", "meses")
            ),
            (Added | Created | Played, _) if !s.contains('-') => {
                format!("{s} {}", l.tr("days", "jours", "días"))
            }
            _ => s.into(),
        }
    }
    fn items(&self, tab: Tab) -> &HashMap<i64, Item> {
        if tab == Tab::Tandas {
            &self.tandas
        } else {
            &self.tracks
        }
    }
    fn read(app: &App) -> rusqlite::Result<Self> {
        let (catalog, settings) = app.catalog.as_ref().unwrap();
        let db = &settings.db;
        let tab = app.active_tab;
        let cortina = tab == Tab::Cortinas;
        let mut data = Self::default();
        let today: String = db.query_row("SELECT date('now','localtime')", [], |r| r.get(0))?;
        data.today = date(&today).unwrap();
        for t in catalog
            .music_tracks
            .iter()
            .filter(|t| t.is_cortina == cortina)
        {
            let x = data.tracks.entry(t.id).or_default();
            x.put(Name, &t.title);
            x.put(Date, &t.date);
            for name in &t.orchestra_names {
                x.put(Orchestra, name)
            }
            for s in &t.singers {
                x.put(Singer, s)
            }
            for tag in &t.tags {
                x.put(Tag, tag)
            }
            if let Some(a) = &t.artist {
                x.put(Artist, a)
            }
            x.put(Voice, if t.instrumental { "i" } else { "v" });
            x.put(MusicalType, &t.track_type);
            if let Some(g) = &t.genre {
                x.put(Genre, g)
            }
            if let Some(y) = t.year {
                x.put(Year, y)
            }
            if let Some(n) = t.rating {
                x.put(Rating, n)
            }
            if let Some(n) = t.bpm {
                x.put(Bpm, n)
            }
        }
        let mut stmt = db.prepare(
            "SELECT t.id, t.play_count, datetime(t.last_played_at,'localtime'),
                    v.quality, datetime(t.added_at,'localtime')
             FROM tracks t LEFT JOIN version_notes v ON v.path=t.file_path
             WHERE t.is_local AND t.is_cortina=?",
        )?;
        let mut rows = stmt.query([cortina])?;
        while let Some(row) = rows.next()? {
            if let Some(x) = data.tracks.get_mut(&row.get::<_, i64>(0)?) {
                x.put(Plays, row.get::<_, i64>(1)?);
                if let Some(d) = row.get::<_, Option<String>>(2)? {
                    x.put(Played, d)
                }
                if let Some(q) = row.get::<_, Option<u8>>(3)? {
                    x.put(Quality, q)
                }
                if let Some(d) = row.get::<_, Option<String>>(4)? {
                    x.put(Added, d)
                }
            }
        }
        for p in app.music.playlists_for(cortina) {
            data.playlists.insert(p.id.to_string(), p.name.clone());
            for t in &p.tracks {
                if let Some(x) = data.tracks.get_mut(&t.track) {
                    x.put(Playlist, p.id)
                }
            }
        }
        if tab == Tab::Music {
            let mut stmt = db.prepare("SELECT DISTINCT track_id FROM tanda_tracks")?;
            for id in stmt.query_map([], |r| r.get::<_, i64>(0))? {
                if let Some(x) = data.tracks.get_mut(&id?) {
                    x.put(InTanda, "1")
                }
            }
        }
        if tab == Tab::Tandas {
            let history = sequences(db)?;
            for t in &app.music.tandas {
                let x = data.tandas.entry(t.id()).or_default();
                x.members = Some(t.tracks().to_vec());
                x.put(Name, t.title.as_deref().unwrap_or(""));
                x.put(Main, t.orchestra().unwrap_or(""));
                x.put(TandaGenre, t.musical_type());
                x.put(Count, t.tracks().len());
                for tag in &t.tags {
                    x.put(TandaTag, tag)
                }
                if let Some(n) = t.rating {
                    x.put(Rating, n)
                }
                if let Some(d) = &t.created_at {
                    x.put(Created, d)
                }
                let members = || t.tracks().iter().filter_map(|id| data.tracks.get(id));
                let ratings: Vec<_> = members()
                    .filter_map(|m| m.first(Rating).parse::<f64>().ok())
                    .collect();
                if !ratings.is_empty() {
                    x.put(Average, ratings.iter().sum::<f64>() / ratings.len() as f64)
                }
                if let Some(first) = members().next() {
                    x.put(
                        TandaVoice,
                        if members().all(|m| m.first(Voice) == first.first(Voice)) {
                            first.first(Voice)
                        } else {
                            "mix"
                        },
                    );
                }
                if let Some((count, last)) = history.get(t.tracks()) {
                    x.put(Plays, count);
                    x.put(Played, last)
                } else {
                    x.put(Plays, 0)
                }
            }
        }
        Ok(data)
    }
    fn update_times(
        &mut self,
        catalog: &catalog::Catalog,
        audio: &crate::audio_ui::AudioUi,
    ) -> bool {
        if self.timings == Some(audio.durations_revision) {
            return false;
        }
        self.timings = Some(audio.durations_revision);
        for t in &catalog.music_tracks {
            let Some(x) = self.tracks.get_mut(&t.id) else {
                continue;
            };
            if x.values(Duration).is_empty() {
                if let Some(d) = audio.track_duration(t) {
                    x.put(Duration, d.as_secs())
                }
            }
        }
        if self.tandas.is_empty() {
            return true;
        }
        let index: HashMap<_, _> = catalog.music_tracks.iter().map(|t| (t.id, t)).collect();
        for x in self.tandas.values_mut() {
            if !x.values(Duration).is_empty() {
                continue;
            }
            let tracks = x.members.iter().flatten().map(|id| index.get(id).copied());
            if let Some(d) = audio.tanda_duration(tracks) {
                x.put(Duration, d.as_secs())
            }
        }
        true
    }
    fn evaluate(&self, tab: Tab, q: &Query, seed: u64) -> Vec<i64> {
        let items = self.items(tab);
        let mut ids: Vec<_> = items
            .iter()
            .filter(|(_, x)| q.root.matches(x, &self.tracks, self.today))
            .map(|(&id, _)| id)
            .collect();
        ids.sort_unstable();
        if q.sort == Random {
            fastrand::Rng::with_seed(seed).shuffle(&mut ids);
            return ids;
        }
        ids.sort_by_cached_key(|id| {
            let x = &items[id];
            let v = x.first(q.sort);
            // Partial dates (year only) must sort alongside full recording dates.
            match q.sort {
                Rating | Average | Quality | Bpm | Plays | Duration | Count => (
                    v.parse::<f64>().unwrap_or_default().to_bits(),
                    String::new(),
                ),
                Date | Added | Created | Played => (0, v.to_owned()),
                _ => (0, catalog::key(v)),
            }
        });
        if q.desc {
            ids.reverse()
        }
        ids.sort_by_key(|id| items[id].values(q.sort).is_empty());
        ids
    }
}

// A tanda play is an uninterrupted ordered sequence, as in DJ statistics.
fn sequences(db: &Connection) -> rusqlite::Result<HashMap<Vec<i64>, (usize, String)>> {
    let mut result = HashMap::<Vec<i64>, (usize, String)>::new();
    let mut stmt = db.prepare(
        "SELECT track_id, group_position, group_size, played_at,
                datetime(played_at,'unixepoch','localtime')
         FROM broadcast_plays ORDER BY id",
    )?;
    let mut rows = stmt.query([])?;
    let (mut seq, mut expected, mut last) = (vec![], 0, 0i64);
    while let Some(r) = rows.next()? {
        let (pos, size, at) = (
            r.get::<_, usize>(1)?,
            r.get::<_, usize>(2)?,
            r.get::<_, i64>(3)?,
        );
        if pos == 1 || expected != size || at < last || at.abs_diff(last) > 3600 {
            seq.clear();
            expected = size
        }
        last = at;
        if size < 2 || pos != seq.len() + 1 {
            seq.clear();
            continue;
        }
        seq.push(r.get(0)?);
        if pos == size {
            let entry = result.entry(std::mem::take(&mut seq)).or_default();
            entry.0 += 1;
            entry.1 = r.get(4)?;
        }
    }
    Ok(result)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Builtin {
    Orphans,
    WithoutTanda,
    Duplicates,
    Karaoke,
    Restored,
}
impl Builtin {
    fn for_tab(tab: Tab) -> &'static [Self] {
        use Builtin::*;
        match tab {
            Tab::Music => &[Orphans, WithoutTanda, Duplicates, Karaoke, Restored],
            Tab::Cortinas => &[Orphans, Duplicates, Restored],
            _ => &[],
        }
    }

    fn label(self, l: Language) -> &'static str {
        match self {
            Self::Orphans => l.tr("Without a playlist", "Sans playlist", "Sin lista"),
            Self::WithoutTanda => l.tr("Without a tanda", "Sans tanda", "Sin tanda"),
            Self::Duplicates => l.tr("Show duplicates", "Voir les doublons", "Ver duplicados"),
            Self::Karaoke => "Karaokes",
            Self::Restored => l.tr("Restored", "Restaurés", "Restaurados"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Selection {
    Builtin(Builtin),
    Saved(u64),
}

const KEY: &str = "smart_playlists_v1";
type Library = [Vec<Entry>; 3];
#[derive(Default)]
pub(crate) struct State {
    minute: u64,
    lists: Library,
    loaded: bool,
    selected: [Option<Selection>; 3],
    expanded: HashSet<(usize, u64)>,
    data: Data,
    stamp: Option<(Tab, u64)>,
    ranks: HashMap<i64, usize>,
    seed: u64,
    edit: Option<editor::Edit>,
}
impl State {
    pub(super) fn builtin(&self, tab: Tab) -> Option<Builtin> {
        match self.selected[slot(tab)] {
            Some(Selection::Builtin(kind)) => Some(kind),
            _ => None,
        }
    }
    pub(super) fn saved(&self, tab: Tab) -> Option<u64> {
        match self.selected[slot(tab)] {
            Some(Selection::Saved(id)) => Some(id),
            _ => None,
        }
    }
    pub(crate) fn selected(&self, tab: Tab) -> bool {
        self.selected[slot(tab)].is_some()
    }
    pub(crate) fn clear(&mut self, tab: Tab) -> bool {
        self.selected[slot(tab)].take().is_some()
    }
    pub(crate) fn rank(&self, id: i64) -> usize {
        self.ranks.get(&id).copied().unwrap_or(usize::MAX)
    }
    pub(crate) fn includes(&self, tab: Tab, id: i64) -> bool {
        !self.selected(tab) || self.ranks.contains_key(&id)
    }
    pub(crate) fn heading(&self, tab: Tab, l: Language) -> Option<String> {
        if let Some(kind) = self.builtin(tab) {
            return Some(kind.label(l).into());
        }
        let i = slot(tab);
        self.lists[i]
            .iter()
            .find(|e| Some(e.id) == self.saved(tab))
            .map(|e| e.label(l, &self.data))
    }
    pub(super) fn close(&mut self) {
        self.edit = None
    }
    pub(super) fn sync_playlists(&mut self, playlists: &Playlists) {
        self.data.playlists = playlists
            .items
            .iter()
            .map(|p| (p.id.to_string(), p.name.clone()))
            .collect();
    }
}
pub(super) fn load(app: &mut App) {
    if app.music.smart.loaded {
        return;
    }
    let Ok((_, s)) = &app.catalog else { return };
    let result =
        s.db.query_row("SELECT value FROM settings WHERE key=?", [KEY], |r| {
            r.get::<_, String>(0)
        })
        .optional();
    let lists = match result {
        Ok(None) => std::array::from_fn(defaults),
        Ok(Some(json)) => match serde_json::from_str::<Library>(&json) {
            Ok(lists) => lists,
            Err(e) => {
                app.error = Some((title(app.language(), app.active_tab), e.to_string()));
                return;
            }
        },
        Err(e) => {
            playlist_error(app, e);
            return;
        }
    };
    app.music.smart.lists = lists;
    app.music.smart.loaded = true;
}
fn commit(app: &mut App, lists: Library) -> bool {
    let Ok((_, s)) = &app.catalog else {
        return false;
    };
    let Ok(json) = serde_json::to_string(&lists) else {
        return false;
    };
    if let Err(e) = s.write(KEY, &json) {
        playlist_error(app, e);
        return false;
    }
    let state = &mut app.music.smart;
    state.lists = lists;
    state.stamp = None;
    state.close();
    true
}
fn select(app: &mut App, selection: Selection, tx: &mut Tx) {
    let tab = app.active_tab;
    if tab == Tab::Tandas {
        app.music.tanda_folders.show_created(None);
        app.music.tanda_filters = Default::default();
        tx.scroll_to_instant(tandas::TANDAS_SCROLL, 0., 0.);
    } else {
        app.music.select(None);
        app.music.clear_selection();
        let search = app.music.search_mut(tab);
        search.filters.reset(None);
        search.query.clear();
        app.music.invalidate();
        tx.scroll_to_instant(TRACK_SCROLL, 0., 0.);
    }
    let state = &mut app.music.smart;
    state.selected[slot(tab)] = Some(selection);
    state.seed = fastrand::u64(..);
    state.stamp = None;
}
pub(crate) fn refresh(app: &mut App, tx: &mut Tx) -> bool {
    let tab = app.active_tab;
    let lang = app.language();
    if !tab.is_music_library() && tab != Tab::Tandas {
        return false;
    }
    let i = slot(tab);
    let state = &app.music.smart;
    if state.edit.is_none() && state.saved(tab).is_none() {
        if app.music.smart.stamp.take().is_some() {
            app.music.smart.data = Data::default();
            app.music.smart.sync_playlists(&app.music.playlists);
            app.music.smart.ranks.clear();
        }
        return false;
    }
    let Ok((catalog, s)) = &app.catalog else {
        return false;
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let stamp = (tab, s.db.total_changes());
    let rebuild =
        state.stamp != Some(stamp) || (tab.is_music_library() && app.music.scope.is_none());
    if rebuild {
        let data = match Data::read(app) {
            Ok(d) => d,
            Err(e) => {
                playlist_error(app, e);
                return false;
            }
        };
        let state = &mut app.music.smart;
        state.data = data;
        state.stamp = Some(stamp);
    }
    let state = &mut app.music.smart;
    let active = state.lists[i]
        .iter()
        .find(|e| Some(e.id) == state.saved(tab))
        .and_then(|e| e.query.as_ref());
    let needs_times = active.is_some_and(|q| q.sort == Duration || q.root.uses(Duration));
    let timed = (needs_times || state.edit.as_ref().is_some_and(|e| e.entry.query.is_some()))
        && state.data.update_times(catalog, &app.audio);
    let mut changed = rebuild;
    let minute = now / 60;
    tx.wake_after(std::time::Duration::from_secs(60 - now % 60));
    if minute != state.minute {
        state.minute = minute;
        if let Ok(d) = s.db.query_row("SELECT date('now','localtime')", [], |r| {
            r.get::<_, String>(0)
        }) {
            if let Some(day) = date(&d) {
                changed |= day != state.data.today;
                state.data.today = day
            }
        }
    }
    if changed || timed && needs_times {
        if let Some(q) = active {
            let ids = state.data.evaluate(tab, q, state.seed);
            let ranks = ids.into_iter().enumerate().map(|(i, id)| (id, i)).collect();
            if state.ranks != ranks {
                state.ranks = ranks;
                if tab.is_music_library() {
                    app.music.scope = None;
                }
                changed = true;
            }
        }
    }
    if let Some(edit) = &mut state.edit {
        if edit.dirty
            || changed
            || timed
                && edit
                    .entry
                    .query
                    .as_ref()
                    .is_some_and(|q| q.sort == Duration || q.root.uses(Duration))
        {
            edit.sync_name(lang, &state.data);
            edit.preview = edit
                .entry
                .query
                .as_ref()
                .filter(|q| q.root.valid())
                .map(|q| state.data.evaluate(tab, q, state.seed))
                .unwrap_or_default();
            if edit.dirty || edit.page * 10 >= edit.preview.len() {
                edit.page = 0;
            }
            edit.dirty = false;
            return true;
        }
    }
    changed || timed
}
