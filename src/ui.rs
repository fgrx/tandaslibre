use crate::{
    audio_ui::{export_log_button, AudioUi, PreviewSource, PreviewTrack, PAUSE_ICON},
    broadcast_ui,
    catalog::{self, Catalog, Orchestra, PlaybackMode, Settings, Tab, Track},
    i18n::Language,
    music_ui::{self, MusicUi},
    track_import,
};
use rune::{
    col, el, icon, row, text, Align, AppSpec, Color, ColorScheme, Cursor, Cx, El, GrowthSpec, Icon,
    Image, ImageCache, Key, KeyEvent, Live, Mods, ScrollPos, ScrollSpec, Span, SurfaceFit,
    TextEdit, TextStyle, Tx, Waker,
};
use rune_kit::{
    shell::{TabDragState, TabItem, TabOrientation, TabStrip},
    ButtonVariant, Card, Checkbox, ControlSize, Dialog, Divider,
    IconButtonVariant, Kit, NumberField, NumberFieldState, Placement,
    Select as RuneSelect, SelectAppearance, TextInput,
};
use crate::appearance::{Button, IconButton, Palette, Role};
use std::{
    borrow::Cow,
    cell::{Cell, RefCell},
    collections::{BTreeSet, HashMap, HashSet},
    rc::Rc,
    sync::mpsc,
    time::{Duration, Instant},
};

mod about;
pub(crate) mod commands;
pub(crate) mod drag_cards;
mod likes;
pub(crate) use likes::toggle as like_button;
mod release_notes;
mod review;
mod search_select;
mod statistics;
mod support;
pub(crate) mod tour;
pub(crate) mod updates;
pub(crate) use search_select::{search_name_select, search_select, search_select_with_state};

pub(crate) const PORTRAITS: &[(i64, &[u8])] = include!("../assets/portraits.rs");
pub(crate) const CLASSIC_NAMED_PORTRAITS: &[(&str, &[u8])] = &[
    ("Fulvio Salamanca", include_bytes!("../assets/fulvio-salamanca.jpg")),
    ("Juan Cambareri", include_bytes!("../assets/juan-cambareri.jpg")),
    ("Julio Pollero", include_bytes!("../assets/julio-pollero.jpg")),
    ("Manuel Pizarro", include_bytes!("../assets/manuel-pizarro.jpg")),
    ("Miguel Villasboas", include_bytes!("../assets/miguel-villasboas.jpg")),
    ("Quintin Verdu", include_bytes!("../assets/quintin-verdu.jpg")),
    ("Rafael Canaro", include_bytes!("../assets/rafael-canaro.jpg")),
];
pub(crate) const MODERN_PORTRAITS: &[(&str, &[u8])] = include!("../assets/modern-orchestras/portraits.rs");
const BANDONEON: &[u8] = include_bytes!("../assets/modern-orchestras/bandoneon.jpg");
pub(crate) const CREDITS: &str = include_str!("../assets/credits.tsv");

#[derive(Clone, Copy)]
enum Credits {
    Photos,
    Data,
}

fn data_source_label(lang: Language) -> &'static str {
    lang.tr("Data sources", "Source des données", "Fuentes de los datos")
}
const GALLERY: &str = "gallery-scroll";
const RESULTS: &str = "results-scroll";
const TAB_STRIP: &str = "main-tabs";
pub(crate) const TAB_CONTENT_INSET: f32 = 16.0;
pub(crate) const TRACK_ROW_HEIGHT: f32 = 72.0;
pub(crate) const TRACK_ROW_PADDING: f32 = 10.0;
pub(crate) const NOTIFICATION_DURATION: Duration = Duration::from_secs(3);

pub(crate) const BRAIN_ICON: Icon = Icon::svg(
    "smart-brain",
    r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M12 5a3 3 0 0 0-6 0v1a4 4 0 0 0-2.7 6.2A4 4 0 0 0 5 19a3.6 3.6 0 0 0 7-.6V5Zm0 0a3 3 0 0 1 6 0v1a4 4 0 0 1 2.7 6.2A4 4 0 0 1 19 19a3.6 3.6 0 0 1-7-.6M6 6a3 3 0 0 0 2 3m10-3a3 3 0 0 1-2 3M5 19a3.5 3.5 0 0 1 3-4m11 4a3.5 3.5 0 0 0-3-4m-4-5a3 3 0 0 1-3 3m3-3a3 3 0 0 0 3 3"/></svg>"#,
);

const EXPLORE_TAB_ICON: Icon = Icon::svg(
    "tangodb-tab-explore",
    r#"<svg viewBox="0 0 24 24">
        <g fill="none" stroke="currentColor" stroke-width="1.8" stroke-linejoin="round">
            <circle cx="12" cy="12" r="9"/>
            <path d="m15.5 8.5-2 5-5 2 2-5Z"/>
        </g>
    </svg>"#,
);
const MUSIC_TAB_ICON: Icon = Icon::svg(
    "tangodb-tab-music",
    r#"<svg viewBox="0 0 24 24">
        <g fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">
            <path d="M9 17V6l11-3v11M9 10l11-3"/>
            <ellipse cx="6" cy="17" rx="3" ry="2.5"/>
            <ellipse cx="17" cy="14" rx="3" ry="2.5"/>
        </g>
    </svg>"#,
);
pub(crate) const TANDAS_TAB_ICON: Icon = Icon::svg(
    "tangodb-tab-tandas",
    r#"<svg viewBox="0 0 24 24">
        <g fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">
            <path d="M4 6h15M4 12h15M4 18h7m4-2.5 5 2.5-5 2.5Z"/>
        </g>
    </svg>"#,
);
const WARNING_ICON: Icon = Icon::svg(
    "broadcast-duplicate-warning-icon",
    r#"<svg viewBox="0 0 24 24"><path d="M10.3 4.7 2.8 18a1.8 1.8 0 0 0 1.6 2.7h15.2a1.8 1.8 0 0 0 1.6-2.7L13.7 4.7a2 2 0 0 0-3.4 0zM12 9v4m0 3v.2" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/></svg>"#,
);
pub(crate) const BROADCAST_TAB_ICON: Icon = Icon::svg(
    "tangodb-tab-broadcast",
    r#"<svg viewBox="0 0 24 24">
        <path d="M5 5a10 10 0 0 0 0 14M19 5a10 10 0 0 1 0 14M8 8a5.7 5.7 0 0 0 0 8m8-8a5.7 5.7 0 0 1 0 8" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"/>
        <circle cx="12" cy="12" r="2" fill="currentColor"/>
    </svg>"#,
);

pub(crate) const BACK_ICON: Icon = Icon::svg(
    "tangodb-back",
    r#"<svg viewBox="0 0 24 24">
        <path d="M20 12H4m7-7-7 7 7 7" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/>
    </svg>"#,
);
pub(crate) const SETTINGS_ICON: Icon = Icon::svg(
    "tangodb-settings",
    r#"<svg viewBox="0 0 24 24">
        <g fill="none" stroke="currentColor" stroke-width="1.8" stroke-linejoin="round">
            <path d="M10 2h4l.6 3.1 1.7.9 3-1 2 3.5-2.3 2.1v2.8l2.3 2.1-2 3.5-3-1-1.7.9L14 22h-4l-.6-3.1-1.7-.9-3 1-2-3.5L5 13.4v-2.8L2.7 8.5l2-3.5 3 1 1.7-.9Z"/>
            <circle cx="12" cy="12" r="3"/>
        </g>
    </svg>"#,
);
const FULL_SCREEN_ICON: Icon = Icon::svg(
    "tangodb-full-screen",
    r#"<svg viewBox="0 0 24 24">
        <path d="M9 4H4v5m11-5h5v5M4 15v5h5m11-5v5h-5" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/>
    </svg>"#,
);
const EXIT_FULL_SCREEN_ICON: Icon = Icon::svg(
    "tangodb-exit-full-screen",
    r#"<svg viewBox="0 0 24 24">
        <path d="M4 9h5V4m6 0v5h5M9 20v-5H4m16 0h-5v5" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/>
    </svg>"#,
);
pub(crate) const HEADPHONES_ICON: Icon = Icon::svg(
    "tangodb-headphones",
    r#"<svg viewBox="0 0 24 24">
        <g fill="none" stroke="currentColor" stroke-width="2">
            <path d="M3 15v-3a9 9 0 0 1 18 0v3"/>
            <rect x="3" y="13" width="5" height="8" rx="2"/>
            <rect x="16" y="13" width="5" height="8" rx="2"/>
        </g>
    </svg>"#,
);
pub(crate) const YOUTUBE_ICON: Icon = Icon::svg(
    "tangodb-youtube",
    r#"<svg viewBox="0 0 24 24">
        <path d="M5 4h14a4 4 0 0 1 4 4v8a4 4 0 0 1-4 4H5a4 4 0 0 1-4-4V8a4 4 0 0 1 4-4Z M10 8v8l7-4Z" fill="currentColor" fill-rule="evenodd"/>
    </svg>"#,
);
pub(crate) const SPOTIFY_ICON: Icon = Icon::svg(
    "tangodb-spotify",
    r#"<svg viewBox="0 0 24 24">
        <path fill="currentColor" fill-rule="evenodd" d="M12 1a11 11 0 1 0 0 22 11 11 0 0 0 0-22ZM6.2 8.3a.9.9 0 0 1 .6-1.1c3.7-1 8.1-.5 11.5 1.5a.9.9 0 0 1-.9 1.5C14.4 8.5 10.5 8 7.3 9a.9.9 0 0 1-1.1-.7Zm.8 3.5a.75.75 0 0 1 .5-.9c3.2-.9 6.8-.4 9.5 1.2a.75.75 0 0 1-.8 1.3c-2.3-1.4-5.6-1.8-8.3-1.1a.75.75 0 0 1-.9-.5Zm.8 3.3a.6.6 0 0 1 .4-.7c2.8-.7 5.4-.4 7.7.9a.6.6 0 0 1-.6 1c-2-1.1-4.3-1.4-6.8-.8a.6.6 0 0 1-.7-.4Z"/>
    </svg>"#,
);

#[derive(Default, PartialEq, Clone)]
enum Voice {
    #[default]
    All,
    Instrumental,
    Singer(String),
}

#[derive(Clone, Default, PartialEq)]
pub(crate) struct Filters {
    orchestra: Option<i64>,
    pub query: String,
    track_type: Option<String>,
    tag: Option<String>,
    voice: Voice,
    years: (i32, i32),
    bpm_range: [Option<f64>; 2],
    pub stars: Option<u8>,
    pub quality: Option<u8>,
}

impl Filters {
    fn matches(&self, t: &Track, words: &[String], full_period: (i32, i32)) -> bool {
        self.orchestra.is_none_or(|o| t.orchestras.contains(&o))
            && self.track_type.as_ref().is_none_or(|ty| ty == &t.track_type)
            && self.tag.as_ref().is_none_or(|tag| t.tags.contains(tag))
            && self.stars.is_none_or(|stars| stars == t.rating.unwrap_or(0))
            && (self.years == full_period
                || t.year
                    .is_some_and(|y| (self.years.0..=self.years.1).contains(&y)))
            && self.matches_bpm(t)
            && match &self.voice {
                Voice::All => true,
                Voice::Instrumental => t.is_instrumental(),
                Voice::Singer(s) => t.singers.contains(s),
            }
            && t.matches_search(words)
    }

    fn matches_bpm(&self, track: &Track) -> bool {
        let [min, max] = self.bpm_range;
        if min.is_none() && max.is_none() {
            return true;
        }
        playback_bpm(track.bpm, track.audio.speed).is_some_and(|bpm| {
            let bpm = bpm.round();
            min.is_none_or(|min| bpm >= min) && max.is_none_or(|max| bpm <= max)
        })
    }
}

#[derive(Default)]
struct FilterOptions {
    types: Vec<String>,
    singers: Vec<String>,
    tags: Vec<String>,
    ratings: Option<BTreeSet<u8>>,
}

#[derive(Default)]
pub(crate) struct TrackFilters {
    pub values: Filters,
    year_fields: [NumberFieldState; 2],
    bpm_fields: [NumberFieldState; 2],
    bounds: Option<(i32, i32)>,
    bpm_defaults: [Option<f64>; 2],
    options: FilterOptions,
}

impl TrackFilters {
    pub(crate) fn reset(&mut self, orchestra: Option<i64>) {
        self.values.orchestra = orchestra;
        self.values.track_type = None;
        self.values.tag = None;
        self.values.voice = Voice::All;
        self.values.stars = None;
        self.values.bpm_range = [None; 2];
        for (field, default) in self.bpm_fields.iter_mut().zip(self.bpm_defaults) {
            field.set_value(default);
        }
        self.set_years(self.bounds.unwrap_or_default());
    }

    fn set_years(&mut self, years: (i32, i32)) {
        self.values.years = years;
        self.year_fields[0].set_value(self.bounds.map(|_| f64::from(years.0)));
        self.year_fields[1].set_value(self.bounds.map(|_| f64::from(years.1)));
    }

    pub(crate) fn set_scope<'a>(
        &mut self,
        tracks: impl Iterator<Item = &'a Track>,
        words: &[String],
    ) {
        let mut types = BTreeSet::new();
        let mut singers = BTreeSet::new();
        let mut tags = BTreeSet::new();
        let mut bounds: Option<(i32, i32)> = None;
        let searching = !words.is_empty();
        let mut ratings = searching.then(BTreeSet::new);
        let mut bpm_defaults: [Option<f64>; 2] = [None; 2];
        for track in tracks.filter(|track| track.matches_search(words)) {
            types.insert(&track.track_type);
            singers.extend(track.singers.iter());
            tags.extend(&track.tags);
            if let Some(year) = track.year {
                bounds = Some(bounds.map_or((year, year), |(lo, hi)| (lo.min(year), hi.max(year))));
            }
            if let Some(ratings) = &mut ratings {
                ratings.insert(track.rating.unwrap_or(0));
                if let Some(bpm) = playback_bpm(track.bpm, track.audio.speed).map(f64::round) {
                    bpm_defaults[0] = Some(bpm_defaults[0].map_or(bpm, |min| min.min(bpm)));
                    bpm_defaults[1] = Some(bpm_defaults[1].map_or(bpm, |max| max.max(bpm)));
                }
            }
        }
        if !searching {
            self.values.track_type = self.values.track_type.take().filter(|ty| types.contains(ty));
            self.values.tag = self.values.tag.take().filter(|tag| tags.contains(tag));
            if matches!(&self.values.voice, Voice::Singer(s) if !singers.contains(s)) {
                self.values.voice = Voice::All;
            }
        }
        self.options = FilterOptions {
            types: types.into_iter().cloned().collect(),
            singers: singers.into_iter().cloned().collect(),
            tags: tags.into_iter().cloned().collect(),
            ratings,
        };
        // Show the available tempo range without filtering out tracks of unknown tempo.
        for (index, default) in bpm_defaults.into_iter().enumerate() {
            if self.values.bpm_range[index].is_none() {
                self.bpm_fields[index].set_value(default);
            }
        }
        self.bpm_defaults = bpm_defaults;
        let mut years = bounds.unwrap_or_default();
        if let (Some(old), Some((min, max))) = (self.bounds, bounds) {
            let selected = self.values.years;
            let first = if selected.0 == old.0 {
                min
            } else {
                selected.0.max(min)
            };
            let last = if selected.1 == old.1 {
                max
            } else {
                selected.1.min(max)
            };
            if first <= last {
                years = (first, last);
            }
        }
        if self.bounds != bounds || self.values.years != years {
            self.bounds = bounds;
            self.set_years(years);
        }
    }

    pub(crate) fn is_constrained(&self) -> bool {
        self.values.orchestra.is_some()
            || self.values.track_type.is_some()
            || self.values.tag.is_some()
            || self.values.voice != Voice::All
            || self.values.stars.is_some()
            || self.values.years != self.bounds.unwrap_or_default()
            || self.values.bpm_range != [None; 2]
    }

    pub(crate) fn matches(&self, track: &Track, words: &[String]) -> bool {
        self.values
            .matches(track, words, self.bounds.unwrap_or_default())
    }
}

pub struct App {
    pub(crate) commands: commands::State,
    pub(crate) karaoke: crate::karaoke::Session,
    pub(crate) secondary_display: crate::secondary_display::Session,
    pub(crate) catalog: Result<(Catalog, Settings), String>,
    pub(crate) audio: AudioUi,
    pub(crate) open_select: Option<&'static str>,
    search_select: rune_kit::ComboboxState,
    pub(crate) active_tab: Tab,
    tab_drag: TabDragState,
    tanda_tab_rect: Live<[f32; 4]>,
    broadcast_tab_rect: Live<[f32; 4]>,
    last_tab: Tab,
    gallery_visible: bool,
    tab_offsets: Rc<RefCell<HashMap<(&'static str, &'static str), [f32; 2]>>>,
    pub(crate) kit: Kit,
    pub(crate) broadcast_colors: crate::appearance::BroadcastColors,
    pub(crate) music: MusicUi,
    pub(crate) track_import: Option<track_import::State>,
    logo: Option<Image>,
    portraits: HashMap<i64, Image>,
    named_portraits: HashMap<String, Image>,
    photo_credits: Option<String>,
    bandoneon: Option<Image>,
    query: TextEdit,
    filters: TrackFilters,
    discovery_advanced: bool,
    review: review::State,
    liked_only: bool,
    liked_feedback: Option<(i64, Instant)>,
    browsed_orchestra: Option<i64>,
    last: Option<Filters>,
    results_dirty: bool,
    results: Vec<usize>,
    results_revision: u64,
    discovery_files: Option<DiscoveryMap>,
    discovery_matches: Option<Vec<DiscoveryMatch>>,
    discovery_pending: Option<mpsc::Receiver<DiscoveryResult>>,
    credits: Option<Credits>,
    support: support::State,
    tour: Option<tour::Tour>,
    about_open: bool,
    statistics: Option<statistics::State>,
    release_notes: Option<release_notes::Page>,
    #[cfg(target_os = "macos")]
    menu_handle: Option<rune::AppHandle<App>>,
    pub(crate) error: Option<(&'static str, String)>,
    scope: Option<Option<i64>>,
    #[cfg(target_os = "macos")]
    windowed: Option<crate::fullscreen_macos::WindowedState>,
    updates: Option<updates::Updates>,
}

type DiscoveryMap = HashMap<i64, DiscoveryFiles>;
type DiscoveryResult = rusqlite::Result<(Vec<DiscoveryMatch>, DiscoveryMap)>;

#[derive(PartialEq)]
struct DiscoveryFiles {
    all_restored: bool,
    tracks: Vec<i64>,
}

struct DiscoveryMatch {
    recording: i64,
    track: i64,
    restored: bool,
    path: std::path::PathBuf,
}

fn index_discovery_files(
    path: &std::path::Path,
    directory: Option<&std::path::Path>,
) -> rusqlite::Result<Vec<DiscoveryMatch>> {
    let db = catalog::connect(path)?;
    let tracks = catalog::read_tracks(&db, true)?;
    let restored: HashSet<_> = tracks.iter().filter(|t| t.version.restored()).map(|t| t.id).collect();
    let matches = crate::library::matching_files(&db, directory, &tracks)?;
    Ok(matches.map(|(recording, track, path)| DiscoveryMatch {
        recording,
        track,
        restored: restored.contains(&track),
        path: path.to_owned(),
    }).collect())
}

fn available_discovery_files(matches: &[DiscoveryMatch]) -> DiscoveryMap {
    let mut files = DiscoveryMap::new();
    for item in matches {
        if !crate::audio::local_file_available(&item.path) {
            continue;
        }
        let entry = files.entry(item.recording).or_insert_with(|| DiscoveryFiles {
            all_restored: true,
            tracks: Vec::new(),
        });
        entry.all_restored &= item.restored;
        entry.tracks.push(item.track);
    }
    files
}

#[derive(Default)]
pub(crate) struct OperationNotices {
    next_id: u64,
    visible: Vec<OperationNotice>,
}

const NOTICE_RADIUS: f32 = 12.0;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum NoticeKind {
    Success,
    Warning,
    Error,
    Info,
}

impl NoticeKind {
    pub(crate) fn kit(self, app: &App) -> Kit {
        let background = rune::color::hex(match self {
            Self::Success => "#65D995",
            Self::Warning => "#FFA047",
            Self::Error => "#B42332",
            Self::Info => "#FFE69C",
        }).unwrap();
        let mut kit = app.surface_kit(background);
        kit.c.layer_01 = background;
        kit
    }
}

struct OperationNotice {
    id: u64,
    title: String,
    detail: Option<String>,
    expires: Instant,
    kind: NoticeKind,
}

impl OperationNotices {
    pub(crate) fn push(&mut self, title: impl Into<String>, detail: Option<String>) {
        self.push_notice(title.into(), detail, NoticeKind::Success);
    }

    pub(crate) fn warn_duplicate(&mut self, title: String) {
        self.visible.retain(|notice| notice.kind != NoticeKind::Warning);
        self.push_notice(title, None, NoticeKind::Warning);
    }

    pub(crate) fn push_notice(&mut self, title: String, detail: Option<String>, kind: NoticeKind) {
        if self.visible.len() == 3 {
            self.visible.remove(0);
        }
        self.next_id += 1;
        self.visible.push(OperationNotice {
            id: self.next_id,
            title,
            detail,
            expires: Instant::now() + NOTIFICATION_DURATION,
            kind,
        });
    }

    fn poll(&mut self, tx: &mut Tx) -> bool {
        let now = Instant::now();
        let previous = self.visible.len();
        self.visible.retain(|notice| notice.expires > now);
        if let Some(notice) = self.visible.first() {
            tx.wake_after(notice.expires - now);
        }
        self.visible.len() != previous
    }

    fn toasts<'a>(&'a self, lang: Language, app: &'a App) -> impl Iterator<Item = El> + 'a {
        self.visible.iter().map(move |notice| {
            let id = notice.id;
            let (key, glyph) = if notice.kind == NoticeKind::Warning {
                ("broadcast-duplicate-warning".to_owned(), Some(&WARNING_ICON))
            } else {
                (format!("operation-{id}"), (notice.kind == NoticeKind::Success).then_some(app.kit.glyph.check))
            };
            notification_card(
                key,
                &notice.title,
                notice.detail.as_deref(),
                lang,
                &notice.kind.kit(app),
                glyph,
                move |app: &mut App| {
                    app.audio.operation_notices.visible.retain(|notice| notice.id != id);
                },
            )
        })
    }
}

pub(crate) fn notification_card(
    key: impl Into<String>,
    title: &str,
    detail: Option<&str>,
    lang: Language,
    kit: &Kit,
    leading_icon: Option<&'static Icon>,
    on_close: impl Fn(&mut App) + 'static,
) -> El {
    let content = col()
        .min_w(0.0)
        .grow(1.0)
        .gap(3.0)
        .inert()
        .a11y_hidden()
        .child(
            text(title)
                .key("title")
                .font(kit.ty.body_medium)
                .color(kit.c.text_base)
                .w_full()
                .wrap(),
        )
        .children(detail.map(|detail| {
            text(detail)
                .key("description")
                .font(kit.ty.body)
                .color(kit.c.text_muted)
                .w_full()
                .wrap()
                .max_lines(2)
        }));
    let card = col()
        .key(key.into())
        .role("status")
        .label(title)
        .description(detail.unwrap_or_default())
        .w_full()
        .max_w(420.0)
        .radius(NOTICE_RADIUS)
        .fill(kit.c.layer_01)
        .border(1.0, kit.c.text_base.alpha(0.65))
        .padding(12.0)
        .child(
            row()
                .key("top")
                .w_full()
                .items_center()
                .gap(12.0)
                .children(leading_icon.map(|glyph| {
                    crate::motion::feedback(icon(glyph, 22.0).color(kit.c.text_base).a11y_hidden(), false)
                }))
                .child(content)
                .child(
                    IconButton::new(kit.glyph.close)
                        .variant(IconButtonVariant::Ghost)
                        .label(lang.close())
                        .on_press(on_close)
                        .build(kit)
                        .key("close"),
                ),
        );
    kit.elevate(card, &kit.elevation.floating)
}

pub(crate) struct DragViewport {
    pub(crate) rect: Live<[f32; 4]>,
    pub(crate) scroll: Rc<Cell<ScrollPos>>,
}

impl Default for DragViewport {
    fn default() -> Self {
        Self {
            rect: Live::new([0.0; 4]),
            scroll: Rc::default(),
        }
    }
}

impl DragViewport {
    pub fn bind(&self, viewport: El) -> El {
        let scroll = self.scroll.clone();
        viewport
            .drawn_rect_into(&self.rect)
            .chain_scroll_offset(move |position| scroll.set(position))
    }

    pub fn scroll_near_edge(&self, key: &str, [x, y]: [f32; 2], tx: &mut Tx) {
        let [left, top, width, height] = self.rect.get();
        if !(left..=left + width).contains(&x) || !(top..=top + height).contains(&y) {
            return;
        }
        let band = 22.0_f32.min(height / 2.0);
        let delta = if y < top + band {
            y - (top + band)
        } else {
            (y - (top + height - band)).max(0.0)
        };
        let scroll = self.scroll.get();
        let offset = (scroll.offset[1] + delta * 0.4).clamp(0.0, scroll.max[1]);
        if offset != scroll.offset[1] {
            tx.scroll_to_instant(key, 0.0, offset);
            tx.drag_repeat_after(Duration::from_micros(16_667));
        }
    }
}

pub fn spec() -> AppSpec<App> {
    AppSpec {
        min_size: Some((640.0, 480.0)),
        setup: Some(App::setup),
        poll: Some(App::poll),
        on_key: Some(App::shortcut),
        ..AppSpec::new(
            crate::APP_NAME,
            (1080.0, 740.0),
            || App::new(catalog::load(None)).with_libraries(),
            view,
        )
    }
}

impl App {
    pub(crate) fn notify(&mut self, title: impl Into<String>) {
        self.audio.operation_notices.push(title, None);
    }

    pub(crate) fn notify_tracks_saved(&mut self, count: usize) {
        let lang = self.language();
        if count == 1 {
            self.notify(lang.tr("Track saved", "Morceau enregistré", "Tema guardado"));
        } else if count > 1 {
            let label = lang.tr("tracks saved", "morceaux enregistrés", "temas guardados");
            self.notify(format!("{count} {label}"));
        }
    }

    pub fn new(catalog: Result<(Catalog, Settings), Box<dyn std::error::Error>>) -> Self {
        let years = catalog.as_ref().map(|(db, _)| db.years).unwrap_or_default();
        let (kit, broadcast_colors) =
            appearance(catalog.as_ref().ok().map(|(_, settings)| settings));
        let mut audio = AudioUi::default();
        if let Ok((_, settings)) = &catalog {
            audio.broadcast.load(settings);
        }
        let mut app = Self {
            tour: catalog.as_ref().ok().filter(|(_, s)| s.first_launch)
                .map(|_| tour::Tour::new(Tab::default())),
            release_notes: catalog.as_ref().ok()
                .filter(|(_, settings)| settings.upgraded && release_notes::has_current())
                .map(|_| release_notes::Page::Current),
            karaoke: catalog.as_ref().map(|(_,s)|crate::karaoke::Session::load(s)).unwrap_or_default(),
            commands: commands::State::load(catalog.as_ref().ok().map(|(_, s)| s)),
            catalog: catalog.map_err(|e| e.to_string()),
            audio,
            open_select: None,
            search_select: Default::default(),
            active_tab: Tab::default(),
            tab_drag: TabDragState::default(),
            tanda_tab_rect: Live::new([0.0; 4]),
            broadcast_tab_rect: Live::new([0.0; 4]),
            last_tab: Tab::default(),
            gallery_visible: false,
            tab_offsets: Rc::default(),
            kit,
            broadcast_colors,
            music: MusicUi::default(),
            track_import: None,
            logo: None,
            secondary_display: Default::default(),
            portraits: HashMap::new(),
            named_portraits: HashMap::new(),
            photo_credits: None,
            bandoneon: None,
            query: TextEdit::default(),
            filters: TrackFilters {
                bounds: Some(years),
                values: Filters {
                    years,
                    ..Filters::default()
                },
                year_fields: [years.0, years.1]
                    .map(|year| NumberFieldState::new(Some(f64::from(year)))),
                ..TrackFilters::default()
            },
            discovery_advanced: false,
            review: review::State::default(),
            liked_only: false,
            liked_feedback: None,
            browsed_orchestra: None,
            last: None,
            results_dirty: false,
            results: Vec::new(),
            results_revision: 0,
            discovery_files: None,
            discovery_matches: None,
            discovery_pending: None,
            credits: None,
            support: Default::default(),
            about_open: false,
            statistics: None,
            #[cfg(target_os = "macos")]
            menu_handle: None,
            error: None,
            scope: None,
            #[cfg(target_os = "macos")]
            windowed: None,
            updates: None,
        };
        music_ui::load_playlists(&mut app);
        app
    }

    fn setup(&mut self, waker: Waker) {
        self.language().apply_to_toolkit();
        self.audio.waker = Some(waker.clone());
        if self.updates.is_some() {
            waker();
        }
        if let Ok((_, settings)) = &self.catalog {
            let database = settings.database_path().to_owned();
            if let Err(error) = std::thread::Builder::new()
                .name("audio-fingerprints".into())
                .spawn(move || {
                    if let Err(error) = crate::library_repair::backfill(&database) {
                        crate::diagnostics::failure("library", "Could not index audio files", &error);
                    }
                })
            {
                crate::diagnostics::failure("library", "Could not start audio indexing", &error);
            }
        }
        let cache = ImageCache::new(waker);
        self.logo = Some(cache.load(crate::APP_LOGO));
        self.portraits = PORTRAITS
            .iter()
            .map(|&(id, bytes)| (id, cache.load(bytes)))
            .collect();
        self.named_portraits = MODERN_PORTRAITS
            .iter()
            .chain(CLASSIC_NAMED_PORTRAITS)
            .map(|&(name, bytes)| (name.to_owned(), cache.load(bytes)))
            .collect();
        if let Ok((catalog, settings)) = &self.catalog {
            if let Ok(Some((credits, photos))) = catalog::distribution::artwork(&settings.db) {
                self.photo_credits = Some(credits);
                self.portraits.clear();
                self.named_portraits.clear();
                for (name, bytes) in photos {
                    let image = cache.load(bytes);
                    if let Some(o) = catalog.orchestras.iter().find(|o| o.name == name) {
                        self.portraits.insert(o.id, image.clone());
                    }
                    self.named_portraits.insert(name, image);
                }
            }
        }
        self.bandoneon = Some(cache.load(BANDONEON));
    }

    pub(crate) fn language(&self) -> Language {
        self.catalog
            .as_ref()
            .map(|(_, settings)| settings.language())
            .unwrap_or_default()
    }

    pub(crate) fn player_artwork(&self, orchestra_id: i64, cortina: bool) -> Option<El> {
        let (fit, vertical_anchor) = if cortina {
            (SurfaceFit::Fit, Align::Center)
        } else {
            (SurfaceFit::Fill, Align::Start)
        };
        Some(
            el().pixels_fit(self.player_artwork_image(orchestra_id, cortina)?.pixels(), fit)
                .surface_anchor(Align::Center, vertical_anchor)
                .a11y_hidden(),
        )
    }

    pub(crate) fn player_artwork_image(&self, orchestra_id: i64, cortina: bool) -> Option<&Image> {
        let image = if cortina {
            self.logo.as_ref()
        } else {
            self.portraits.get(&orchestra_id).or_else(|| {
                let (catalog, _) = self.catalog.as_ref().ok()?;
                let orchestra = catalog
                    .orchestras
                    .iter()
                    .find(|orchestra| orchestra.id == orchestra_id && !orchestra.is_modern)?;
                self.named_portraits.get(orchestra.name.as_str())
            })
        };
        image.filter(|image| image.error().is_none())
    }

    pub(crate) fn language_changed(&mut self) {
        self.language().apply_to_toolkit();
        #[cfg(target_os = "macos")]
        self.update_app_menu();
        if let Ok((_,settings)) = &self.catalog {self.audio.broadcast.refresh(settings);}
        self.results_revision += 1;
        self.music.revision += 1;
    }

    pub(crate) fn color_scheme(&self) -> ColorScheme {
        if self.kit.dark {
            ColorScheme::Dark
        } else {
            ColorScheme::Light
        }
    }

    pub(crate) fn appearance_changed(&mut self, tx: &mut Tx) {
        let previous_scheme = self.color_scheme();
        (self.kit, self.broadcast_colors) =
            appearance(self.catalog.as_ref().ok().map(|(_, settings)| settings));
        self.results_revision += 1;
        self.music.revision += 1;
        if self.color_scheme() != previous_scheme {
            tx.set_color_scheme(self.color_scheme());
        }
    }

    pub(crate) fn palette(&self) -> Palette {
        self.catalog
            .as_ref()
            .map(|(_, settings)| settings.palette())
            .unwrap_or_else(|_| Palette::default().with_defaults(false))
    }

    pub(crate) fn surface_kit(&self, background: Color) -> Kit {
        self.palette().on_surface(&self.kit, background)
    }

    pub(crate) fn track_color(
        &self,
        assigned: Option<crate::track_color::TrackColor>,
        musical_type: &str,
        cortina: bool,
    ) -> Option<Color> {
        let (_, settings) = self.catalog.as_ref().ok()?;
        settings.show_track_colors().then(|| match assigned {
            Some(color) => color.color(),
            None if cortina => self.broadcast_colors.cortina,
            None => self
                .palette()
                .track_background(Role::for_musical_type(musical_type), self.kit.dark),
        })
    }

    fn tab_background(&self) -> Color {
        self.palette().color(Role::Tabs).unwrap_or(self.kit.c.page)
    }

    pub(crate) fn main_title_color(&self) -> Color {
        self.palette()
            .text_color(Role::MainTitles, self.tab_background(), self.kit.c.text_base)
    }

    pub(crate) fn panel_kit(&self, role: Role) -> Kit {
        let background = self.palette().color(role).unwrap_or(self.kit.c.layer_01);
        let mut kit = self.surface_kit(background);
        kit.c.layer_01 = background;
        kit
    }

    pub(crate) fn dialog_kit(&self) -> Kit {
        let background = self.tab_background();
        let mut kit = self.surface_kit(background);
        kit.c.layer_01 = background;
        kit.c.border_base = crate::appearance::contrasting_tint(
            kit.c.border_base.alpha(1.0),
            background,
            3.0,
        );
        kit.c.border_strong = kit.c.text_base;
        kit
    }

    pub(crate) fn field_kit(&self, kit: &Kit, role: Role) -> Kit {
        let fallback = if role == Role::Search {
            self.kit.c.layer_01
        } else {
            kit.c.bg_base
        };
        let background = self.palette().color(role).unwrap_or(fallback);
        self.palette().on_field(kit, background)
    }

    pub(crate) fn divider(&self, kit: &Kit, divider: Divider) -> El {
        let color = self.palette().color(Role::Separator).unwrap_or(kit.c.border_base);
        divider.build(kit).fill(color)
    }

    pub(crate) fn menu_kit(&self) -> Kit {
        // The player uses Surface too. Contrast the entire menu with it.
        let surface = self.palette().color(Role::Surface).unwrap_or(self.kit.c.layer_01);
        let background = crate::appearance::readable_ink(self.tab_background(), surface);
        let mut kit = self.surface_kit(background);
        kit.c.layer_01 = background;
        kit.elevation.floating.push(rune::Shadow {
            spread: 1.0,
            color: crate::appearance::contrasting_tint(surface, background, 3.0),
            ..rune::Shadow::default()
        });
        if let Some(separator) = self.palette().color(Role::Separator) {
            kit.c.border_muted = crate::appearance::contrasting_tint(separator, background, 3.0);
            kit.c.border_weak = kit.c.border_muted;
        }
        kit
    }

    fn browser_error(&mut self, message: String) {
        let heading = self.language().tr(
            "Browser unavailable",
            "Navigateur indisponible",
            "Navegador no disponible",
        );
        self.error = Some((heading, message));
    }

    pub(crate) fn open_in_browser(&mut self, url: &url::Url) {
        if let Err(error) = webbrowser::open(url.as_str()) {
            self.browser_error(error.to_string());
        }
    }

    fn shortcut(&mut self, event: &KeyEvent, tx: &mut Tx) -> bool {
        if self.tour.is_some() {
            return tour::key(self, event, tx);
        }
        if crate::audio_ui::folders::required(self) {return false;}
        if commands::global(self, event, tx) {
            return true;
        }
        tx.focused().is_none() && self.page_shortcut(event, tx)
    }

    pub(crate) fn history_shortcut(&mut self, event: &KeyEvent, tx: &mut Tx) -> bool {
        if !tx.text_focused() {
            let redo = match event.edit_command() {
                Some('z') => Some(event.mods.shift),
                Some('y') if !cfg!(target_os = "macos") => Some(true),
                _ => None,
            };
            if let Some(redo) = redo {
                if !tx.key_repeat() {
                    self.apply_history(redo);
                }
                return true;
            }
        }
        false
    }

    fn page_shortcut(&mut self, event: &KeyEvent, tx: &mut Tx) -> bool {
        if self.audio.organization_open() {
            return false;
        }
        if self.history_shortcut(event, tx) {
            return true;
        }
        if commands::page(self, event, tx) {
            return true;
        }
        // Prevent Space from pressing a focused Broadcast transport button.
        matches!(&event.key, Key::Text(key) if key == " ") && tx.focus_within(broadcast_ui::TRANSPORT_CONTROLS)
    }

    fn apply_history(&mut self, redo: bool) {
        use crate::history::Action::*;
        let Ok((_, settings)) = &self.catalog else { return };
        let next = settings.history.borrow().next(redo);
        if let Some(form) = &self.music.tanda_form {
            if !crate::tandas::allows_history(form, next) {
                return;
            }
        }
        let lang = settings.language();
        if matches!(next, Some(QueueClear | QueueLoad))
            && !matches!(self.audio.broadcast.transport, crate::broadcast::Transport::Idle)
        {
            self.notify(lang.tr(
                "Stop playback before replacing the queue.",
                "Arrêtez la lecture avant de remplacer la file de diffusion.",
                "Detén la reproducción antes de reemplazar la cola.",
            ));
            return;
        }
        let result = settings.history.borrow_mut().apply(
            &settings.db, redo, self.audio.broadcast.current(),
        );
        match result {
            Ok(Some(action)) => {
                match action {
                    CreateTanda | DeleteTanda | EditTanda | TandaTracks(_) | Transfer | TandaFolder => {
                        crate::tandas::load(self);
                        crate::tandas::sync_editor_tracks(self);
                    }
                    CreateList | DeleteList | EditList | ListFolder | Add | Remove | Move => {
                        music_ui::load_playlists(self);
                    }
                    QueueAdd | QueueRemove | QueueMove | QueueChoice | QueueCortina | QueueLoad | QueueClear => {
                        if matches!(action, QueueLoad | QueueClear) {
                            self.audio.broadcast.reset_queue();
                        }
                        self.audio.broadcast.pending_removal = None;
                        self.audio.broadcast.drag = None;
                        self.audio.broadcast.refresh(settings);
                    }
                }
                let verb = if redo {
                    lang.tr("Redone", "Rétabli", "Rehecho")
                } else {
                    lang.tr("Undone", "Annulé", "Deshecho")
                };
                self.notify(format!("{verb} : {}", action.label(lang)));
            }
            Ok(None) => {}
            Err(error) => {
                crate::diagnostics::error("history", error);
                self.notify(lang.tr(
                    "Cannot apply this edit. Check playback and the affected tracks.",
                    "Opération impossible. Vérifiez la lecture et les morceaux concernés.",
                    "No se pudo aplicar el cambio. Revisa la reproducción y los temas afectados.",
                ));
            }
        }
    }

    pub(crate) fn open_settings(&mut self) {
        self.open_settings_section(None);
    }

    pub(crate) fn open_settings_section(
        &mut self,
        section: Option<crate::reference_ui::SettingsSection>,
    ) {
        self.credits = None;
        self.error = None;
        self.open_select = None;
        crate::track_edit::close(self);
        self.music.close_dialog();
        self.audio.broadcast.pending_removal = None;
        self.audio.broadcast.history.preview_path = None;
        self.audio.broadcast.drag = None;
        self.audio.settings(section);
    }

    fn gallery_active(&self) -> bool {
        !self.liked_only && !self.filters.is_constrained() && self.query.text.trim().is_empty()
    }

    fn reset_filters(&mut self) {
        self.filters.reset(self.browsed_orchestra);
    }

    pub(crate) fn catalog_rating_changed(&mut self) {
        self.results_revision += 1;
        if self.filters.values.stars.is_some() || !self.query.text.is_empty() {
            self.results_dirty = true;
        }
    }

    pub(crate) fn listening_services_changed(&mut self) {
        self.results_revision += 1;
    }

    pub(crate) fn discovery_files_changed(&mut self) {
        self.discovery_files = None;
        self.discovery_matches = None;
        // A worker started before an edit must never overwrite the new index.
        self.discovery_pending = None;
    }

    fn poll_discovery_files(&mut self, tx: &mut Tx) -> bool {
        if self.active_tab != Tab::Database && self.statistics.is_none() && !self.commands.palette_open() && self.discovery_pending.is_none() {
            return false;
        }
        let Ok((db, settings)) = &self.catalog else { return false };
        // Keep the last index visible while checking for externally moved files.
        if self.discovery_pending.is_none()
            && (self.discovery_files.is_none()
                || (self.active_tab == Tab::Database && self.last_tab != Tab::Database))
        {
            if db.music_tracks.is_empty() {
                self.discovery_files = Some(DiscoveryMap::new());
                return true;
            }
            let path = settings.database_path().to_owned();
            let directory = settings.music_directory().map(ToOwned::to_owned);
            let cached = self.discovery_matches.take();
            let wake = self.audio.waker.clone();
            let (send, receive) = mpsc::channel();
            self.discovery_pending = Some(receive);
            std::thread::spawn(move || {
                let result = cached
                    .map_or_else(|| index_discovery_files(&path, directory.as_deref()), Ok)
                    .map(|matches| {
                        let files = available_discovery_files(&matches);
                        (matches, files)
                    });
                if send.send(result).is_ok() {
                    if let Some(wake) = wake {
                        wake();
                    }
                }
            });
        }
        let Some(pending) = &self.discovery_pending else { return false };
        let result = match pending.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => {
                if self.audio.waker.is_none() {
                    tx.wake_after(Duration::from_millis(50));
                }
                return false;
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                self.discovery_pending = None;
                self.discovery_files.get_or_insert_with(DiscoveryMap::new);
                return false;
            }
        };
        self.discovery_pending = None;
        match result {
            Ok((matches, files)) => {
                self.discovery_matches = Some(matches);
                if self.discovery_files.as_ref() == Some(&files) {
                    return false;
                }
                self.discovery_files = Some(files);
                self.results_revision += 1;
                true
            }
            Err(error) => {
                crate::diagnostics::failure("library", "Could not match local recordings", &error);
                self.discovery_files.get_or_insert_with(DiscoveryMap::new);
                false
            }
        }
    }

    pub(crate) fn discovery_has_file(&self, id: i64) -> bool {
        self.discovery_files
            .as_ref()
            .is_some_and(|files| files.contains_key(&id))
    }

    pub(crate) fn track_scheduled(&self, track: &Track) -> bool {
        let queue = &self.audio.broadcast;
        queue.is_scheduled(track.id, track.playback_path())
            || self.discovery_files.as_ref().and_then(|files| files.get(&track.id))
                .is_some_and(|files| files.tracks.iter().any(|&id| queue.is_scheduled(id, None)))
    }

    fn poll(&mut self, now: f64, tx: &mut Tx) -> bool {
        music_ui::poll_drag(self, now, tx);
        let libraries_changed = crate::audio_ui::folders::poll(self, tx);
        let import_changed = track_import::poll(self, tx);
        let versions_changed = crate::versions::panel::poll(self, tx);
        let playlist_import_changed = music_ui::poll_import(self);
        let restoration_changed = crate::track_edit::restore::poll(self,tx);
        let eq_diagnostic_changed = crate::track_edit::eq_diagnostic::poll(self);
        let notices_changed = self.audio.operation_notices.poll(tx) | self.audio.addition.poll(tx);
        let notices_changed = updates::poll(self, tx) | crate::ball::poll(self) | notices_changed;
        let track_details_changed = self.music.poll_track_details(now, tx);
        let Ok((db, settings)) = &mut self.catalog else {
            return notices_changed;
        };
        let audio_changed = self.audio.poll(db, settings, tx);
        // The two windows share one broadcast decoder. The secondary window
        // keeps it running when the DJ switches away from the broadcast tab.
        let large = self.secondary_display.is_open();
        let video_changed = if self.active_tab == Tab::Broadcast {
            self.audio.poll_broadcast_video(large, tx)
        } else {
            !large && self.audio.broadcast_video.take().is_some()
        };
        let broadcast = &mut self.audio.broadcast;
        let monitoring_changed = broadcast.monitor.poll(
            self.active_tab == Tab::Broadcast,
            &broadcast.playback, settings, tx,
        );
        let preview_changed = self.music.sync_preview(self.audio.active_preview(), db);
        let scan_changed = self.audio.poll_library_scan(settings, db);
        let bpm_scan_changed = self.audio.poll_bpm_scan(settings, db, tx);
        let metadata_scan_changed = self.audio.poll_metadata_scan(settings, db);
        let repair_finished = self.audio.repair.poll(settings, db);
        let organized = self.audio.poll_organization(settings, db);
        if scan_changed == Some(true)
            || repair_finished == Some(true)
            || organized == Some(true)
            || metadata_scan_changed == Some(true)
        {
            self.audio.broadcast.refresh(settings);
            self.audio.invalidate_durations();
            self.discovery_files = None;
            self.discovery_matches = None;
            self.discovery_pending = None;
            self.music.invalidate();
        }
        if bpm_scan_changed == Some(true) {
            self.results_revision += 1;
            self.results_dirty = true;
            self.music.invalidate();
        }
        let lyrics_changed = crate::track_edit::lyrics::poll(self) | crate::karaoke::poll(self, tx);
        let smart_changed = music_ui::smart::refresh(self,tx);
        let music_changed = self.active_tab.is_music_library()
            && self.catalog.as_ref().is_ok_and(|(db, settings)| match self.music.refresh_results(
                &db.music_tracks,
                &settings.db,
                self.active_tab,
                &self.karaoke,
                tx,
            ) {
                Ok(changed) => changed,
                Err(error) => {
                    self.error = Some((
                        settings.language().tr(
                            "Could not filter tracks without a tanda",
                            "Impossible de filtrer les morceaux sans tanda",
                            "No se pudieron filtrar los temas sin tanda",
                        ),
                        error.to_string(),
                    ));
                    true
                }
            });
        if self.secondary_display.is_open() || self.audio.secondary_display_settings_open() {
            crate::secondary_display::refresh(self);
        }
        let files_changed = self.poll_discovery_files(tx);
        let statistics_changed = statistics::refresh(self, files_changed);
        let files_changed = files_changed | commands::refresh(self);
        if organized == Some(true) {
            self.music.clear_selection();
            music_ui::load_playlists(self);
            crate::tandas::load(self);
        }
        let discovery_changed = self.refresh_results(tx);
        let review_changed = review::sync_search(self, tx);
        let tab_changed = self.last_tab != self.active_tab;
        let gallery_visible =
            self.active_tab == Tab::Database && !self.review.open && self.gallery_active();
        let gallery_shown = gallery_visible && !self.gallery_visible;
        self.gallery_visible = gallery_visible;
        if tab_changed || gallery_shown {
            self.last_tab = self.active_tab;
            // Restore after refreshing the destination's results, which may request a reset.
            for (&(tab, viewport), &[x, y]) in self.tab_offsets.borrow().iter() {
                if tab == self.active_tab.id() && (tab_changed || viewport == GALLERY) {
                    tx.scroll_to_instant(viewport, x, y);
                }
            }
        }
        tab_changed
            || smart_changed
            || statistics_changed
            || libraries_changed
            || monitoring_changed
            || restoration_changed
            || eq_diagnostic_changed
            || lyrics_changed
            || discovery_changed
            || review_changed
            || music_changed
            || files_changed
            || audio_changed
            || video_changed
            || preview_changed
            || scan_changed.is_some()
            || bpm_scan_changed.is_some()
            || metadata_scan_changed.is_some()
            || repair_finished.is_some()
            || organized.is_some()
            || import_changed
            || versions_changed
            || playlist_import_changed
            || track_details_changed
            || notices_changed
    }

    pub(crate) fn tab_scroll(&self, key: &'static str, viewport: El) -> El {
        self.tab_scroll_for(self.active_tab, key, viewport)
    }

    pub(crate) fn tab_scroll_for(&self, tab: Tab, key: &'static str, viewport: El) -> El {
        let viewport = viewport.key(key).scroll(ScrollSpec::default());
        if tab != self.active_tab {
            return viewport;
        }
        let offsets = self.tab_offsets.clone();
        viewport.chain_scroll_offset(move |position| {
            offsets.borrow_mut().insert((tab.id(), key), position.offset);
        })
    }

    pub(crate) fn forget_tab_scroll(&self, tab: Tab, key: &'static str) {
        self.tab_offsets.borrow_mut().remove(&(tab.id(), key));
    }

    pub(crate) fn tracks_imported(&mut self) {
        self.audio.invalidate_durations();
        self.invalidate_catalog_track_results();
        self.music.invalidate();
    }

    pub(crate) fn tracks_updated(&mut self) {
        self.invalidate_catalog_track_results();
        self.music.invalidate_track_scope();
    }

    fn invalidate_catalog_track_results(&mut self) {
        self.results_dirty = true;
        self.results_revision += 1;
        self.discovery_files_changed();
    }

    pub(crate) fn database_restored(&mut self, tx: &mut Tx) {
        let Ok((catalog, settings)) = &self.catalog else {
            return;
        };
        let years = catalog.years;
        self.audio.database_restored(settings);
        self.commands = commands::State::load(Some(settings));
        if self.karaoke.idle() { self.karaoke=crate::karaoke::Session::load(settings); }
        self.secondary_display.database_restored();
        self.audio.invalidate_durations();
        self.open_select = None;
        self.error = None;
        self.query.clear();
        self.review = review::State::default();
        self.statistics = None;
        self.liked_only = false;
        self.browsed_orchestra = None;
        self.filters = TrackFilters {
            bounds: Some(years),
            ..TrackFilters::default()
        };
        self.reset_filters();
        self.results.clear();
        self.music.reset_library();
        self.tracks_imported();
        music_ui::load_playlists(self);
        if self.active_tab == Tab::Tandas {
            crate::tandas::load(self);
        }
        self.language_changed();
        self.appearance_changed(tx);
    }

    pub(crate) fn over_tab(&self, tab: Tab, [x, y]: [f32; 2]) -> bool {
        let [left, top, width, height] = match tab {
            Tab::Tandas => self.tanda_tab_rect.get(),
            Tab::Broadcast => self.broadcast_tab_rect.get(),
            _ => return false,
        };
        (left..left + width).contains(&x) && (top..top + height).contains(&y)
    }

    pub(crate) fn select_tab(&mut self, tab: Tab) {
        if self.active_tab != tab {
            self.commands.track_range = None;
            if self.music.track_form.is_some() {
                crate::track_edit::close(self);
            }
            self.music.close_dialog();
            if self.active_tab == Tab::Tandas {
                self.music.clear_tanda_selection();
            }
            self.audio.broadcast.pending_removal = None;
            self.audio.broadcast.history.preview_path = None;
            self.audio.broadcast.drag = None;
            self.active_tab = tab;
            if tab.is_music_library() {
                music_ui::load_playlists(self);
            }
            if tab == Tab::Tandas {
                self.commands.tanda = None;
                crate::tandas::load(self);
            }
            if let (Tab::Broadcast, Ok((_, settings))) = (tab, &self.catalog) {
                self.commands.queue_card = None;
                self.commands.queue_track = None;
                self.audio.broadcast.refresh(settings);
            }
        }
        self.open_select = None;
    }

    pub(crate) fn reference_data_changed(&mut self, updated: Catalog) {
        let Ok((catalog, settings)) = &mut self.catalog else {
            return;
        };
        let missing_orchestra = |id| !updated.orchestras.iter().any(|orchestra| orchestra.id == id);
        if self.browsed_orchestra.is_some_and(missing_orchestra) {
            self.browsed_orchestra = None;
        }
        if self.filters.values.orchestra.is_some_and(missing_orchestra) {
            self.filters.values.orchestra = None;
        }
        if self
            .filters
            .values
            .track_type
            .as_ref()
            .is_some_and(|name| !updated.tracks.iter().any(|track| &track.track_type == name))
        {
            self.filters.values.track_type = None;
        }
        *catalog = updated;
        self.audio.broadcast.refresh(settings);
        self.tracks_imported();
        if self.active_tab == Tab::Tandas {
            crate::tandas::load(self);
        }
    }

    fn refresh_results(&mut self, tx: &mut Tx) -> bool {
        let Ok((db, _)) = &self.catalog else {
            return false;
        };

        let scope = self.browsed_orchestra;
        let included = |t: &Track| !self.liked_only || db.liked_tracks.contains(&t.id);
        let scope_changed = self.scope != Some(scope);
        let query_changed = self.filters.values.query != self.query.text;
        let criteria_changed =
            scope_changed || query_changed || self.last.as_ref() != Some(&self.filters.values);
        let results_dirty = std::mem::take(&mut self.results_dirty);
        if criteria_changed || results_dirty {
            self.commands.discovery_track = None;
        }
        if scope_changed
            || query_changed
            || results_dirty
            || (self.last.is_none() && !self.gallery_active())
        {
            self.filters.values.query.clone_from(&self.query.text);
            let words = catalog::search_words(&self.query.text);
            self.filters.set_scope(
                db.tracks
                    .iter()
                    .filter(|t| included(t) && scope.is_none_or(|o| t.orchestras.contains(&o))),
                &words,
            );
            self.scope = Some(scope);
        }
        if self.gallery_active() {
            if self.last.take().is_some() {
                self.reset_filters();
                self.results.clear();
                self.music.close_catalog_menu();
                return true;
            }
            return scope_changed || results_dirty;
        }
        if !criteria_changed && !results_dirty {
            return false;
        }
        let words = catalog::search_words(&self.filters.values.query);
        self.results = db
            .tracks
            .iter()
            .enumerate()
            .filter(|(_, t)| included(t) && self.filters.matches(t, &words))
            .map(|(index, _)| index)
            .collect();
        self.last = Some(self.filters.values.clone());
        self.music.close_catalog_menu();
        self.results_revision += 1;
        if criteria_changed {
            tx.scroll_to_instant(RESULTS, 0.0, 0.0);
        }
        true
    }
}

fn appearance(settings: Option<&Settings>) -> (Kit, crate::appearance::BroadcastColors) {
    let (mut kit, colors) = settings
        .map(Settings::palette)
        .unwrap_or_else(|| Palette::default().with_defaults(false))
        .build(settings.is_some_and(Settings::dark_mode));
    settings.map(|s| s.animations).unwrap_or_default().configure(&mut kit);
    (kit, colors)
}

pub(crate) fn copy(label: impl Into<String>, kit: &Kit) -> El {
    text(label.into())
        .font(kit.ty.body.lh(20.0))
        .color(kit.c.text_muted)
        .wrap()
        .w_full()
}

pub(crate) const SECTION_WIDTH: f32 = 166.0;
pub(crate) const COMPACT_SECTION_WIDTH: f32 = 52.0;

pub(crate) fn compact_sections(cx: &Cx<App>) -> bool {
    cx.layout_size("app-page").is_some_and(|[width, _]| width < 560.0)
}

pub(crate) const SIDEBAR_ROWS: &str = "sidebar-rows";

pub(crate) fn sidebar_row() -> El {
    row()
        .focus_group()
        // Scoped arrow traversal uses Tab stops even with macOS Keyboard Navigation off.
        .tab_always(true)
        .focus_group_axis(rune::FocusGroupAxis::Horizontal)
        .focus_group_wrap(false)
}

pub(crate) fn section_list(key: &'static str, label: &str, width: f32) -> El {
    col()
        .key(key)
        .role("tablist")
        .label(label)
        .focus_group()
        .gap(3.0)
        .w(width)
        .padding(8.0)
}

pub(crate) fn section_button(
    kit: &Kit,
    label: &str,
    icon: &'static Icon,
    active: bool,
    compact: bool,
    select: impl Fn(&mut App) + 'static,
) -> El {
    use rune_kit::State;
    let button = if compact {
        IconButton::new(icon)
            .label(label)
            .help(label)
            .variant(if active { IconButtonVariant::Neutral } else { IconButtonVariant::Ghost })
            .on_press(select)
            .build(kit)
    } else {
        Button::new(label)
            .icon(icon)
            .control_size(ControlSize::Large)
            .variant(ButtonVariant::Ghost)
            .state(if active { State::Pressed } else { State::Rest })
            .on_press(select)
            .build(kit)
            .w_full()
            .justify_start()
            .px(8.0)
    };
    button.role("tab").focus_selected(active)
}

pub(crate) fn section_layout(
    app: &App,
    kit: &Kit,
    height: f32,
    width: f32,
    scroll_key: &'static str,
    list: El,
    content: El,
) -> El {
    let navigation = col()
        .key(scroll_key)
        .w(width)
        .min_h(0.0)
        .scroll(ScrollSpec::default())
        .child(list);
    row()
        .w_full()
        .h(height)
        .shrink()
        .min_h(0.0)
        .child(kit.scroll_bar(navigation))
        .child(app.divider(kit, Divider::vertical()))
        .child(col().grow(1.0).min_w(0.0).min_h(0.0).child(content))
}

pub(crate) fn action(label: &str) -> Button {
    Button::new(label).control_size(ControlSize::Large)
}

pub(crate) struct Select {
    inner: RuneSelect,
    palette: Palette,
    appearance: SelectAppearance,
}

impl Select {
    pub fn appearance(mut self, appearance: SelectAppearance) -> Self {
        self.inner = self.inner.appearance(appearance);
        self.appearance = appearance;
        self
    }

    pub fn width(mut self, width: f32) -> Self {
        self.inner = self.inner.width(width);
        self
    }

    pub fn menu_width(mut self, width: f32) -> Self {
        self.inner = self.inner.menu_width(width);
        self
    }

    pub fn fill(mut self) -> Self {
        self.inner = self.inner.fill();
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.inner = self.inner.disabled(disabled);
        self
    }

    pub fn build(self, kit: &Kit, layers: &mut Vec<El>) -> El {
        if self.appearance == SelectAppearance::Field {
            let background = self.palette.color(Role::Form).unwrap_or(kit.c.bg_base);
            let mut field = self.palette.on_field(kit, background);
            field.c.layer_01 = background;
            self.inner.build(&field, layers)
        } else {
            self.inner.build(kit, layers)
        }
    }
}

pub(crate) fn select(
    app: &App,
    key: &'static str,
    label: &str,
    options: Vec<String>,
    selected: Option<usize>,
    placeholder: &str,
    choose: impl Fn(&mut App, usize) + Clone + 'static,
) -> Select {
    select_tx(
        app,
        key,
        label,
        options,
        selected,
        placeholder,
        move |app, index, _| choose(app, index),
    )
}

pub(crate) fn select_tx(
    app: &App,
    key: &'static str,
    label: &str,
    mut options: Vec<String>,
    selected: Option<usize>,
    placeholder: &str,
    choose: impl Fn(&mut App, usize, &mut Tx) + Clone + 'static,
) -> Select {
    // Select identifies choices by label. Keep distinct catalog values/devices selectable.
    let mut seen = HashSet::new();
    for option in &mut options {
        let original = option.clone();
        let mut suffix = 2;
        while !seen.insert(option.clone()) {
            *option = format!("{original} ({suffix})");
            suffix += 1;
        }
    }
    let current = selected.map(|index| options[index].as_str());
    let inner = RuneSelect::new(key, &options)
        .current(current)
        .placeholder(placeholder)
        .label(label)
        .placement(Placement::BottomStart)
        .open(app.open_select == Some(key))
        .on_toggle(move |s: &mut App| {
            s.open_select = (s.open_select != Some(key)).then_some(key);
        })
        .on_close(|s: &mut App| s.open_select = None)
        .on_choose(move |s: &mut App, option, tx| {
            s.open_select = None;
            if let Some(index) = options.iter().position(|label| label == option) {
                choose(s, index, tx);
            }
        });
    Select {
        inner,
        palette: app.palette(),
        appearance: SelectAppearance::Inline,
    }
}

fn view(app: &App, cx: &mut Cx<App>) -> El {
    let mode = crate::motion::mode(app);
    mode.apply(cx);
    let configuring = crate::audio_ui::folders::required(app);
    if let Ok((_, settings)) = &app.catalog {
        cx.zoom(f32::from(settings.interface_zoom()) / 100.0);
    }
    let kit = &app.kit;
    let lang = app.language();
    let mut layers = Vec::new();
    let mut toast_bottom = 24.0;
    let base = match &app.catalog {
        Ok((db, settings)) => {
            let content = if app.active_tab == Tab::Database && app.review.open {
                review::view(app, db)
            } else if app.active_tab == Tab::Database {
                col()
                    .grow(1.0)
                    .min_h(0.0)
                    .pt(16.0)
                    .gap(12.0)
                    .child(discovery_search(app, &mut layers).px(24.0))
                    .child(if app.gallery_active() {
                        gallery(app, db, cx)
                    } else {
                        repertoire(app, db)
                    })
            } else if app.active_tab.is_music_library() {
                app.music.versions.width.set(cx.layout_size("app-page").map_or(0., |size| size[0]));
                music_ui::view(app, &mut layers)
            } else if app.active_tab == Tab::Broadcast {
                broadcast_ui::view(app, cx, &mut layers)
            } else {
                crate::tandas::view(app, cx, &mut layers)
            };
            let content = match app.active_tab {
                Tab::Database if !app.review.open => content.key("discovery-page"),
                Tab::Tandas => content.key("tandas-page"),
                _ => content,
            };
            let window_size = cx.layout_size("app-page");
            music_ui::track_overlays(app, cx, &mut layers);
            crate::ball::dialog(app, &mut layers);
            let preview = app.audio.preview_player(app, cx, &mut layers);
            let content = if preview.is_some()
                && (app.active_tab.is_music_library() || app.active_tab == Tab::Broadcast)
            {
                content.pb(0.0)
            } else {
                content
            };
            let mut page = col()
                .key("app-page")
                .min_h(0.0)
                .on_key(App::page_shortcut)
                .child(header(app, settings, cx))
                // Rune cancels pointer capture when the pressed card leaves the tree.
                // Keep its virtual list mounted offscreen only until this drag ends.
                .children(((app.active_tab == Tab::Broadcast && app.music.tanda_folders.dragging_card())
                    || (matches!(app.active_tab, Tab::Broadcast | Tab::Tandas) && app.music.dragging_tracks())).then(|| {
                    let (key, source) = if app.music.dragging_tracks() {
                        (app.music.library_tab().id(), music_ui::view(app, &mut Vec::new()))
                    } else {
                        ("tandas-page", crate::tandas::view(app, cx, &mut Vec::new()))
                    };
                    let [width, height] = cx.layout_size(key)
                        .or(window_size).unwrap_or([1000.0, 700.0]);
                    source.key(key)
                        .absolute(-width - 16.0, 0.0)
                        .size(width, height)
                        .a11y_hidden()
                        .instant_changes()
                }))
                .child(
                    crate::motion::fade(content, 0.14)
                        .fill(app.tab_background())
                        .role("tabpanel")
                        .label(tab_label(app.active_tab, lang)),
                );
            if let Some(player) = preview {
                // Reserve space even on the first frame, before the player is measured.
                let player_height = cx.layout_size("preview-player").map_or(64.0, |size| size[1]);
                toast_bottom = 16.0 + player_height;
                if let Some(panel) = crate::track_edit::lyrics::panel(app, window_size, player_height) {
                    layers.insert(0, panel);
                }
                page = page.child(crate::motion::rise(player.key("preview-player"), 18.));
            }
            if let Some(state) = &app.statistics {
                statistics::dialog(app, state, window_size, &mut layers);
            }
            app.audio.dialog(app, settings, window_size, &mut layers);
            crate::karaoke::dialog(app, &mut layers);
            if app.support.open && !configuring {
                support::dialog(app, &mut layers);
            }
            if let Some(page) = app.credits {
                credits(
                    page, &app.dialog_kit(), lang, &mut layers,
                    app.photo_credits.as_deref().unwrap_or(CREDITS),
                );
            }
            page
        }
        Err(error) => col()
            .padding(28.0)
            .gap(12.0)
            .child(
                text("Could not open the catalog")
                    .font(TextStyle::new(24.0, 650.0))
                    .color(kit.c.text_accent),
            )
            .child(copy(error, kit))
            .child(row().child(export_log_button(lang, kit))),
    };
    music_ui::smart::dialog(app, &mut layers, cx.layout_size("app-page"));
    if app.about_open {
        about::dialog(app, &mut layers);
    }
    if let Some(page) = app.release_notes.filter(|_| !configuring) {
        release_notes::dialog(app, page, &mut layers);
    }
    if configuring && app.tour.is_none() && app.error.is_none() {
        crate::audio_ui::folders::dialog(app, &mut layers);
    }
    crate::versions::panel::dialog(app,&mut layers);
    if let Some((heading, message)) = &app.error {
        Dialog::new("app-error", *heading)
            .open(true)
            .fit()
            .description(message)
            .close_label(lang.close())
            .on_close(|s: &mut App| s.error = None)
            .build(&app.dialog_kit(), &mut layers);
    }
    track_import::view(app, &mut layers);
    if layers.is_empty() && app.tour.is_none() {
        app.audio.video_component.dialog(app, &mut layers);
    }
    if let Some(tour) = &app.tour {
        // Suspend existing dialogs and leave their drafts intact. Do not offer
        // navigation away from a dialog until it has been closed by the user.
        let root = rune_kit::root(base.fill(kit.c.page), vec![tour.view(app, cx, layers.is_empty())]);
        return if mode == crate::motion::Mode::Off { root.instant_changes() } else { root };
    }
    app.commands.blocked.set(!layers.is_empty());
    if layers.is_empty() {
        commands::palette(app, cx.layout_size("app-page"), &mut layers);
    }
    let toasts = app
        .audio
        .bpm_scan_toast(lang, app)
        .into_iter()
        .chain(app.audio.operation_notices.toasts(lang, app));
    let toasts = toasts.chain(updates::notice(app));
    let toasts = toasts.collect::<Vec<_>>();
    if !toasts.is_empty() {
        layers.push(
            col()
                .key("toast-region")
                .role("region")
                .label(lang.tr("Notifications", "Notifications", "Notificaciones"))
                .pin(Some(16.0), None, Some(16.0), Some(toast_bottom))
                .items_center()
                .gap(8.0)
                .children(toasts.into_iter().map(|toast| crate::motion::rise(toast, 8.))),
        );
    }
    layers.extend(cx.layout_size("app-page").and_then(|size| {
        music_ui::drag_preview(app, size)
            .or_else(|| crate::tandas::folders::drag_preview(app, size))
            .or_else(|| broadcast_ui::drag_preview(app, size))
    }));
    if mode != crate::motion::Mode::Off {
        crate::motion::overlays(&mut layers);
        layers.extend(app.audio.addition.flight(app, cx));
    }
    let root = rune_kit::root(base.fill(kit.c.page), layers);
    let root = if mode == crate::motion::Mode::Off { root.instant_changes() } else { root };
    root
        .on_drop_files(track_import::drop_files)
        .accepts_files(track_import::accepts)
}

fn tab_label(tab: Tab, lang: Language) -> &'static str {
    match tab {
        Tab::Database => lang.tr("Discover", "Découverte", "Descubrir"),
        Tab::Music => "Tangos",
        Tab::Cortinas => "Cortinas",
        Tab::Tandas => "Tandas",
        Tab::Broadcast => lang.tr("Broadcast", "Diffusion", "Difusión"),
    }
}

fn tab_icon(tab: Tab) -> &'static Icon {
    match tab {
        Tab::Database => &EXPLORE_TAB_ICON,
        Tab::Music => &MUSIC_TAB_ICON,
        Tab::Cortinas => &PAUSE_ICON,
        Tab::Tandas => &TANDAS_TAB_ICON,
        Tab::Broadcast => &BROADCAST_TAB_ICON,
    }
}

fn header(app: &App, settings: &Settings, cx: &Cx<App>) -> El {
    let palette = app.palette();
    let background = palette.color(Role::Tabs).unwrap_or(app.kit.c.layer_01);
    let selected_background = app.tab_background();
    let kit = &app.surface_kit(background);
    let selected_kit = app.surface_kit(selected_background);
    let lang = settings.language();
    let native_full_screen = cx.is_full_screen();
    let full_screen = native_full_screen;
    #[cfg(target_os = "macos")]
    let full_screen = full_screen || app.windowed.is_some();
    let (full_screen_icon, full_screen_label) = if full_screen {
        (
            &EXIT_FULL_SCREEN_ICON,
            lang.tr(
                "Exit full screen",
                "Quitter le plein écran",
                "Salir de pantalla completa",
            ),
        )
    } else {
        (
            &FULL_SCREEN_ICON,
            lang.tr("Full screen", "Plein écran", "Pantalla completa"),
        )
    };
    let compact = cx.layout_size("app-page").is_some_and(|[w, _]| w < 840.0);
    let tab_font = TextStyle::new(if compact { 13.0 } else { 16.0 }, 600.0);
    let mut tab_kit = kit.clone();
    tab_kit.c.pressed = selected_background;
    tab_kit.c.icon_base = selected_kit.c.icon_base;
    // The kit reserves room for a close button in selected tabs. Draw our labels in the
    // available space while keeping the strip's accessible titles and gestures.
    tab_kit.c.text_base = Color::TRANSPARENT;
    tab_kit.c.text_faint = Color::TRANSPARENT;
    if compact {
        tab_kit.c.border_muted = Color::TRANSPARENT;
    }
    if let Some(separator) = palette.color(Role::Separator) {
        tab_kit.c.layer_02 = separator;
        tab_kit.c.layer_03 = separator;
    }
    let accent = selected_kit.c.text_accent;
    let drop_border = kit.c.bg_icon_button_contrast;
    let selected_ink =
        palette.text_color(Role::TabTitles, selected_background, selected_kit.c.text_base);
    let inactive_ink = palette.text_color(Role::TabTitles, background, kit.c.text_muted);
    let tabs = TabStrip::new(TAB_STRIP, TabOrientation::Horizontal)
        .tabs(settings.tab_order().map(|tab| {
            let label = tab_label(tab, lang);
            let count = app.audio.broadcast.entries.len();
            let title = if tab == Tab::Broadcast && count > 0 {
                Cow::Owned(format!("{label} ({count})"))
            } else {
                Cow::Borrowed(label)
            };
            let active = tab == app.active_tab;
            let drop_rect = match tab {
                Tab::Tandas => Some(app.tanda_tab_rect.clone()),
                Tab::Broadcast => Some(app.broadcast_tab_rect.clone()),
                _ => None,
            };
            let destination = match tab {
                Tab::Tandas => app.music.dragging_tracks(),
                Tab::Broadcast => app.music.dragging_tracks() || app.music.tanda_folders.dragging_card(),
                _ => false,
            };
            let ink = if destination { accent } else if active { selected_ink } else { inactive_ink };
            let label = text(title.to_string()).font(tab_font).color(ink)
                .motion(kit.motion.control).w_full().truncate();
            let label = if tab == Tab::Broadcast && !cx.is_reduced_motion() {
                app.audio.addition.pulse(label)
            } else { label };
            let item = TabItem::new(tab.id(), title).closable(false);
            let item = if compact {
                item
            } else {
                item.icon(tab_icon(tab))
            };
            item.decorate(move |item, _| {
                let item = if let Some(rect) = &drop_rect {
                    item.drawn_rect_into(rect)
                } else { item };
                let item = item.children(destination.then(|| {
                    el().pin(Some(1.0), Some(1.0), Some(1.0), Some(1.0))
                        .radius(6.0).border(2.0, drop_border).inert().a11y_hidden()
                }));
                item.animate_layout().frame_motion(crate::motion::ease(0.18)).child(
                    row()
                        .key(if tab == Tab::Broadcast { "broadcast-destination" } else { "tab-caption" })
                        .pin(
                            Some(if compact { 8.0 } else { 28.0 }),
                            Some(0.0),
                            Some(4.0),
                            Some(0.0),
                        )
                        .center_y()
                        .child(label)
                        .a11y_hidden()
                        .inert(),
                )
                .children(active.then(|| {
                    el().pin(Some(4.0), None, Some(4.0), Some(0.0))
                        .matched("main-tab-indicator")
                        .matched_motion(crate::motion::ease(0.2))
                        .h(2.0)
                        .radius(1.0)
                        .fill(accent)
                        .a11y_hidden()
                        .inert()
                }))
            })
        }))
        .active(Some(app.active_tab.id()))
        .label(lang.tr("Main tabs", "Onglets principaux", "Pestañas principales"))
        .viewport_width(cx.layout_size(TAB_STRIP).map(|size| size[0]))
        .row_height(40.0)
        .gap(4.0)
        .fill(background)
        .drag_state(&app.tab_drag, |s: &mut App| &mut s.tab_drag)
        .on_select(|s, id, _| {
            if let Some(tab) = Tab::from_id(id) {
                s.select_tab(tab);
            }
        })
        .on_reorder(|s, change, _| {
            if let (Some(tab), Ok((_, settings))) = (Tab::from_id(&change.id), &mut s.catalog) {
                if let Err(error) = settings.move_tab(tab, change.to) {
                    s.error = Some((
                        settings.language().tr(
                            "Could not save the tab order",
                            "Impossible d’enregistrer l’ordre des onglets",
                            "No se pudo guardar el orden de las pestañas",
                        ),
                        error.to_string(),
                    ));
                }
            }
        })
        .build(&tab_kit);
    row()
        .w_full()
        .center_y()
        .px(if compact { 12.0 } else { 24.0 })
        .pt(8.0)
        .gap(8.0)
        .fill(background)
        .children(app.logo.iter().map(|logo| {
            el().size(36.0, 36.0)
                .pixels_fit(logo.pixels(), SurfaceFit::Fill)
                .key("about")
                .role("button")
                .label(about::title(lang))
                .focusable(true)
                .cursor(Cursor::Pointer)
                .on_press(about::open)
        }))
        .child(tabs)
        .child(support::button(lang, kit, background))
        .children(crate::karaoke::status(app,kit))
        .child(
            IconButton::new(&SETTINGS_ICON)
                .control_size(ControlSize::Large)
                .label(lang.settings())
                .shortcut(app.commands.label(commands::Action::Settings))
                .on_press(App::open_settings)
                .build(kit)
                .key("settings"),
        )
        .child({
            let active = app.secondary_display.is_open();
            let label = if active {
                lang.tr(
                    "Close secondary display",
                    "Fermer l’écran secondaire",
                    "Cerrar pantalla secundaria",
                )
            } else {
                lang.tr(
                    "Open secondary display",
                    "Ouvrir l’écran secondaire",
                    "Abrir pantalla secundaria",
                )
            };
            IconButton::new(&crate::secondary_display::ICON)
                .control_size(ControlSize::Large)
                .variant(if active { IconButtonVariant::Submit } else { IconButtonVariant::Neutral })
                .label(label)
                .help(label)
                .disabled(app.catalog.is_err())
                .on_press_tx(crate::secondary_display::toggle)
                .build(kit)
                .key("secondary-display-toggle")
        })
        .child(
            IconButton::new(full_screen_icon)
                .control_size(ControlSize::Large)
                .label(full_screen_label)
                .on_press_tx(move |_app: &mut App, tx| {
                    #[cfg(target_os = "macos")]
                    if !native_full_screen {
                        crate::fullscreen_macos::toggle(&mut _app.windowed);
                        return;
                    }
                    tx.toggle_full_screen();
                })
                .build(kit)
                .key("full-screen"),
        )
}

fn track_search(app: &App, music: bool) -> El {
    let lang = app.language();
    let edit: fn(&mut App) -> &mut TextEdit;
    let (key, query, label) = if music {
        edit = |s| &mut s.music.search_mut(s.active_tab).query;
        (
            "music-search",
            &app.music.search(app.active_tab).query,
            lang.tr("Track search", "Recherche de morceaux", "Búsqueda de temas"),
        )
    } else {
        edit = |s| &mut s.query;
        (
            "search",
            &app.query,
            lang.tr(
                "Catalog search",
                "Recherche dans le catalogue",
                "Búsqueda en el catálogo",
            ),
        )
    };
    let placeholder = lang.tr("Search tracks…", "Rechercher…", "Buscar temas…");
    search_bar(app, key, query, label, placeholder, edit)
}

pub(crate) fn search_bar(
    app: &App,
    key: &'static str,
    query: &TextEdit,
    label: &str,
    placeholder: &str,
    edit: fn(&mut App) -> &mut TextEdit,
) -> El {
    let kit = &app.kit;
    let lang = app.language();
    let clear_label = lang.tr("Clear", "Effacer", "Borrar");
    let field_kit = app.field_kit(kit, Role::Search);
    let clear = move |s: &mut App, tx: &mut Tx| {
        edit(s).clear();
        tx.focus(key, true);
    };
    let mut input = TextInput::new(query)
        .label(label)
        .placeholder(placeholder)
        .leading_icon(kit.glyph.search)
        .height(40.0)
        .width(None)
        .on_edit(edit);
    if !query.text.is_empty() {
        input = input.trailing(
            IconButton::new(kit.glyph.clear)
                .label(clear_label)
                .help(clear_label)
                .on_press_tx(clear)
                .build(&field_kit)
                .key("clear-search"),
        );
    }
    input.build(&field_kit).key(key)
}

fn gallery(app: &App, db: &Catalog, cx: &Cx<App>) -> El {
    let kit = &app.kit;
    let lang = app.language();
    let visible: Rc<[usize]> = db
        .orchestras
        .iter()
        .enumerate()
        .filter_map(|(i, o)| (o.count > 0).then_some(i))
        .collect();
    let orchestras = visible.len();
    let tracks = db.tracks.len();
    let orchestra_unit = if orchestras == 1 {
        lang.tr("orchestra", "orchestre", "orquesta")
    } else {
        lang.tr("orchestras", "orchestres", "orquestas")
    };
    let available = cx
        .layout_size("app-page")
        .map_or(1032.0, |[w, _]| w - 48.0);
    let columns = ((available + 12.0) / 194.0).floor().max(1.0);
    let width = ((available + 12.0) / columns - 12.0).floor().max(1.0);
    let card_kit = app.panel_kit(Role::Cards);
    let keys = visible.clone();
    let cards = col()
        .key("orchestra-grid")
        .w_full()
        .gap(12.0)
        .growth(GrowthSpec::default())
        .virtual_grid(
            orchestras,
            (width, 173.0), // Estimated card height, refined by Rune after layout.
            move |app: &App, i| {
                let orchestra = &app.catalog.as_ref().unwrap().0.orchestras[keys[i]];
                Cow::Owned(format!("orchestra-{}", orchestra.id))
            },
            move |app: &App, i| {
                let orchestra = &app.catalog.as_ref().unwrap().0.orchestras[visible[i]];
                orchestra_card(app, orchestra, &card_kit).w(width)
            },
        )
        .virtual_overscan(0.75, 0.5);
    let viewport = col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .child(
            col()
                .gap(12.0)
                .px(24.0)
                .pb(24.0)
                .child(copy(
                    format!(
                        "{orchestras} {orchestra_unit}  ·  {tracks} {}",
                        recording_unit(lang, tracks)
                    ),
                    kit,
                ))
                .child(cards)
                .child(
                    row()
                        .gap(4.0)
                        .child(
                            action(lang.tr("Photo credits", "Crédits photo", "Créditos de fotos"))
                                .variant(ButtonVariant::Ghost)
                                .on_press(|s: &mut App| s.credits = Some(Credits::Photos))
                                .build(kit)
                                .key("photo-credits"),
                        )
                        .child(
                            action(data_source_label(lang))
                                .variant(ButtonVariant::Ghost)
                                .on_press(|s: &mut App| s.credits = Some(Credits::Data))
                                .build(kit)
                                .key("data-sources"),
                        ),
                ),
        );
    let viewport = app.tab_scroll(GALLERY, viewport);
    kit.scroll_bar(viewport).grow(1.0).min_h(0.0)
}

fn orchestra_portrait(app: &App, orchestra: &Orchestra, kit: &Kit, size: f32) -> El {
    let initials: String = orchestra
        .name
        .split_whitespace()
        .take(2)
        .filter_map(|word| word.chars().next())
        .collect();
    const PORTRAIT_BORDER: f32 = 2.0;
    let portrait = el()
        .size(size, size)
        .radius(size / 2.0)
        .center()
        .a11y_hidden();
    let image = app
        .named_portraits
        .get(orchestra.name.as_str())
        .filter(|image| image.error().is_none())
        .or_else(|| {
            if orchestra.is_modern {
                app.bandoneon.as_ref()
            } else {
                app.portraits.get(&orchestra.id)
            }
        });
    if let Some(image) = image.filter(|image| image.error().is_none()) {
        let image_size = size - 2.0 * PORTRAIT_BORDER;
        portrait.border(PORTRAIT_BORDER, kit.c.bg_accent).child(
            el().size(image_size, image_size)
                .radius(image_size / 2.0)
                .pixels_fit(image.pixels(), SurfaceFit::Fill)
                .surface_anchor(Align::Center, Align::Start),
        )
    } else {
        portrait.border(1.0, kit.c.border_muted).child(
            text(initials)
                .font(TextStyle::new(size / 3.0, 700.0))
                .color(kit.c.text_accent),
        )
    }
}

fn orchestra_card(app: &App, orchestra: &Orchestra, kit: &Kit) -> El {
    let lang = app.language();
    let id = orchestra.id;
    let count = orchestra.count;
    let unit = if count == 1 {
        lang.tr("track", "morceau", "tema")
    } else {
        lang.tr("tracks", "morceaux", "temas")
    };
    col()
        .padding(12.0)
        .gap(4.0)
        .items_center()
        .radius(kit.radius.md)
        .child(orchestra_portrait(app, orchestra, kit, 96.0).mb(4.0))
        .child(
            text(&orchestra.name)
                .w_full()
                .font(kit.ty.body_medium)
                .color(kit.c.text_base)
                .align(Align::Center)
                .truncate(),
        )
        .child(
            text(format!("{count} {unit}"))
                .font(kit.ty.ui)
                .color(kit.c.text_muted),
        )
        .fill(kit.c.layer_01)
        .border(1.0, kit.c.border_muted)
        .hover_border(kit.c.border_focus)
        .role("button")
        .label(&orchestra.name)
        .focusable(true)
        .cursor(Cursor::Pointer)
        .on_press(move |s: &mut App| {
            s.browsed_orchestra = Some(id);
            s.filters.values.orchestra = Some(id);
        })
}

pub(crate) fn recording_unit(lang: Language, count: usize) -> &'static str {
    if count == 1 {
        lang.tr("recording", "enregistrement", "grabación")
    } else {
        lang.tr("recordings", "enregistrements", "grabaciones")
    }
}

fn repertoire(app: &App, db: &Catalog) -> El {
    let kit = &app.kit;
    let lang = app.language();
    let count = app.results.len();
    let unit = recording_unit(lang, count);
    let orchestra = db
        .orchestras
        .iter()
        .find(|o| Some(o.id) == app.browsed_orchestra);
    let title = if app.liked_only {
        likes::title(app)
    } else {
        orchestra.map_or(
            lang.tr(
                "Catalog search",
                "Recherche dans le catalogue",
                "Búsqueda en el catálogo",
            ),
            |o| o.name.as_str(),
        )
    };
    let back = IconButton::new(&BACK_ICON)
        .variant(IconButtonVariant::Ghost)
        .help(lang.tr(
            "Back to orchestras",
            "Retour aux orchestres",
            "Volver a las orquestas",
        ))
        .control_size(ControlSize::Large)
        .on_press(|s: &mut App| s.show_liked_tracks(false))
        .build(kit)
        .key("back-to-orchestras");
    let title = row().center_y().gap(8.0).shrink().child(back).child(
        text(title)
            .font(TextStyle::new(30.0, 670.0).tracking(-0.75))
            .color(app.main_title_color())
            .min_w(0.0)
            .shrink()
            .truncate(),
    );
    let heading = col().grow(1.0).min_w(0.0).gap(12.0).child(title).child(
        text(format!("{count} {unit}"))
            .font(kit.ty.body)
            .color(kit.c.text_muted),
    );
    let header = row()
        .w_full()
        .items_start()
        .gap(12.0)
        .child(heading)
        .children(orchestra.map(|o| crate::ball::profile_button(app, o.id)))
        .children(
            orchestra.map(|o| orchestra_portrait(app, o, kit, 72.0).key("repertoire-portrait")),
        );
    let mut view = col()
        .key("repertoire")
        .grow(1.0)
        .min_h(0.0)
        .px(24.0)
        .pb(24.0)
        .gap(12.0)
        .child(header)
        .child(app.divider(kit, Divider::horizontal()));
    if app.results.is_empty() {
        let kit = &app.panel_kit(Role::Cards);
        if app.liked_only && db.liked_tracks.is_empty() {
            return view.child(likes::empty(app, kit));
        }
        return view.child(
            Card::new()
                .accent(kit.c.bg_accent)
                .title(
                    lang.tr(
                        "No tracks found",
                        "Aucun morceau trouvé",
                        "No se encontraron temas",
                    ),
                    None,
                )
                .description(lang.tr(
                    "Expand the date range or clear a filter to see more results.",
                    "Élargissez la période ou retirez un filtre pour voir plus de résultats.",
                    "Amplía el intervalo de fechas o elimina un filtro para ver más resultados.",
                ))
                .build(kit)
                .fill(kit.c.layer_01),
        );
    }
    view = view.child(track_list(
        app,
        kit,
        RESULTS,
        |viewport| viewport,
        app.results.len(),
        app.results_revision + app.audio.broadcast.schedule_revision,
        |s: &App, index| Cow::Owned(format!("track-{}", s.results[index])),
        |s: &App, index| track_row(s, s.results[index], None),
    ));
    view
}

pub(crate) fn track_list(
    app: &App,
    kit: &Kit,
    scroll_key: &'static str,
    configure_viewport: impl FnOnce(El) -> El,
    count: usize,
    revision: u64,
    key: impl for<'a> Fn(&'a App, usize) -> Cow<'a, str> + 'static,
    render: impl Fn(&App, usize) -> El + 'static,
) -> El {
    let viewport = col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .child(
            col()
                .key("track-list")
                .w_full()
                .growth(GrowthSpec::default())
                .virtual_rows(count, TRACK_ROW_HEIGHT, key, render)
                .virtual_rows_version(revision),
        );
    let tab = if scroll_key == music_ui::TRACK_SCROLL { app.music.library_tab() } else { app.active_tab };
    let viewport = app.tab_scroll_for(tab, scroll_key, configure_viewport(viewport));
    kit.scroll_bar(viewport).grow(1.0).min_h(0.0)
}

const BROOM_ICON: Icon = Icon::svg(
    "tangodb-reset-track-filters",
    r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="m14 10 6-7M7 11l6 5m-5-6 6 0 3 4-5 7-9-6Zm1 5-3 3"/></svg>"#,
);

const ADVANCED_SEARCH_ICON: Icon = Icon::svg(
    "music-advanced-search",
    r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"><path d="M4 6h6m4 0h6M4 12h10m4 0h2M4 18h2m4 0h10M10 4v4m8 2v4M6 16v4"/></svg>"#,
);

pub(crate) fn advanced_search_button(
    app: &App,
    expanded: bool,
    constrained: bool,
    on_toggle: impl Fn(&mut App) + 'static,
) -> El {
    let lang = app.language();
    let label = lang.tr("Advanced search", "Recherche avancée", "Búsqueda avanzada");
    Button::new(label)
        .icon(&ADVANCED_SEARCH_ICON)
        .variant(if expanded || constrained {
            ButtonVariant::Contrast
        } else {
            ButtonVariant::Outline
        })
        .help(if constrained {
            lang.tr("Filters active", "Filtres actifs", "Filtros activos")
        } else {
            label
        })
        .on_press(move |s: &mut App| {
            on_toggle(s);
            s.open_select = None;
        })
        .build(&app.kit)
        .expanded(expanded)
}

pub(crate) fn filter_field(kit: &Kit, label: &str, control: El) -> El {
    col()
        .gap(4.0)
        .child(text(label).font(kit.ty.ui).color(kit.c.text_muted).a11y_hidden())
        .child(control)
}

pub(crate) fn instrumentals_checkbox(
    kit: &Kit,
    lang: Language,
    checked: bool,
    on_toggle: impl Fn(&mut App) + 'static,
) -> El {
    Checkbox::new(checked)
        .label(lang.tr("Instrumentals", "Instrumentaux", "Instrumentales"))
        .on_toggle(on_toggle)
        .build(kit)
}

fn instrumental_track_filter(
    app: &App,
    state: &TrackFilters,
    edit: fn(&mut App) -> &mut TrackFilters,
) -> El {
    let checked = state.values.voice == Voice::Instrumental;
    instrumentals_checkbox(&app.kit, app.language(), checked, move |s| {
        edit(s).values.voice = if checked {
            Voice::All
        } else {
            Voice::Instrumental
        };
    })
}

pub(crate) fn reset_filters_button(app: &App, on_reset: impl Fn(&mut App) + 'static) -> El {
    let lang = app.language();
    Button::new(lang.tr("Reset", "Réinitialiser", "Restablecer"))
        .icon(&BROOM_ICON)
        .variant(ButtonVariant::Ghost)
        .help(lang.tr("Reset filters", "Réinitialiser les filtres", "Restablecer los filtros"))
        .on_press(on_reset)
        .build(&app.kit)
}

pub(crate) fn music_track_filters(app: &App, layers: &mut Vec<El>) -> El {
    let kit = &app.kit;
    let lang = app.language();
    let active_search = app.music.search(app.active_tab);
    let state = &active_search.filters;
    let edit: fn(&mut App) -> &mut TrackFilters = |s| &mut s.music.search_mut(s.active_tab).filters;
    let expanded = active_search.advanced;
    let search = col().w_full().gap(8.0).child(
        row()
            .w_full()
            .center_y()
            .flex_wrap()
            .gap(8.0)
            .child(
                row()
                    .w(360.0)
                    .grow(1.0)
                    .min_w(0.0)
                    .shrink()
                    .center_y()
                    .flex_wrap()
                    .gap(8.0)
                    .child(track_search(app, true).grow(1.0).min_w(120.0).shrink())
                    .child(
                        instrumental_track_filter(app, state, edit).key("music-instrumentals-filter"),
                    )
                    .child(
                        advanced_search_button(app, expanded, state.is_constrained(), |s| {
                            let search = s.music.search_mut(s.active_tab);
                            search.advanced = !search.advanced;
                        })
                        .key("music-advanced-search"),
                    ),
            )
            .child(
                Button::new(if app.active_tab == Tab::Cortinas {
                    "Cortinas"
                } else {
                    lang.tr("Tracks", "Morceaux", "Temas")
                })
                    .control_size(ControlSize::Large)
                    .icon(&music_ui::ADD_ICON)
                    .variant(ButtonVariant::Submit)
                    .on_press(track_import::choose_source)
                    .build(kit)
                    .key("music-import-tracks"),
            ),
    );
    if !expanded {
        return search;
    }

    let field_kit = app.field_kit(kit, Role::Form);
    let values = &state.values;
    let years = state.bounds.unwrap_or_default();
    let (tag_label, all_tags) = tag_labels(lang);
    let labeled = |label, control| filter_field(kit, label, control);
    search.child(
        crate::motion::rise(row().key("music-filters-panel"), -5.)
            .w_full()
            .items_end()
            .flex_wrap()
            .gap(12.0)
            .child(labeled(
                tag_label,
                name_select(
                    app,
                    "music-tag-filter",
                    (tag_label, all_tags),
                    state.options.tags.iter().cloned(),
                    &values.tag,
                    move |s, tag| edit(s).values.tag = tag,
                )
                .build(kit, layers),
            ))
            .child(labeled(
                lang.tr("Rating", "Note", "Puntuación"),
                rating_select(
                    app,
                    "music-rating-filter",
                    SelectAppearance::Field,
                    values.stars,
                    state.options.ratings.as_ref(),
                    move |s, stars| edit(s).values.stars = stars,
                )
                .width(144.0)
                .build(kit, layers),
            ))
            .children((app.active_tab==Tab::Music).then(||labeled(
                crate::versions::panel::quality(lang),
                rating_select(app,"music-quality-filter",SelectAppearance::Field,values.quality,None,
                    move|s,stars|edit(s).values.quality=stars).width(144.).build(kit,layers)
            )))
            .child(labeled(
                lang.tr("Recording year", "Année d’enregistrement", "Año de grabación"),
                row()
                    .center_y()
                    .gap(5.0)
                    .child(year_field(
                        &field_kit,
                        state,
                        edit,
                        0,
                        lang.tr("First year", "Première année", "Primer año"),
                        (years.0, values.years.1),
                        true,
                    ))
                    .child(text("–").font(kit.ty.ui).color(kit.c.text_muted))
                    .child(year_field(
                        &field_kit,
                        state,
                        edit,
                        1,
                        lang.tr("Last year", "Dernière année", "Último año"),
                        (values.years.0, years.1),
                        true,
                    )),
            ))
            .child(labeled(
                "Tempo (BPM)",
                bpm_filter(app, &field_kit, state, edit, ["music-bpm-min", "music-bpm-max"]),
            ))
            .child(
                reset_filters_button(app, move |s| edit(s).reset(None))
                    .key("music-reset-filters"),
            ),
    )
}

fn discovery_search(app: &App, layers: &mut Vec<El>) -> El {
    let toolbar = row()
        .w_full()
        .center_y()
        .gap(8.0)
        .child(track_search(app, false).grow(1.0).min_w(0.0).shrink())
        .child(
            instrumental_track_filter(app, &app.filters, |s| &mut s.filters)
                .key("discover-instrumentals-filter"),
        )
        .child(
            advanced_search_button(
                app,
                app.discovery_advanced,
                app.filters.is_constrained(),
                |s| s.discovery_advanced = !s.discovery_advanced,
            )
            .key("discover-advanced-search"),
        )
        .child(if review::requested(&app.query.text) {
            review::open_button(app)
        } else {
            likes::open_button(app)
        })
        .child(statistics::button(app));
    col()
        .w_full()
        .gap(8.0)
        .child(toolbar)
        .children(app.discovery_advanced.then(|| {
            crate::motion::rise(discovery_filters(app, layers).key("discover-filters-panel"), -5.)
        }))
}

fn discovery_filters(app: &App, layers: &mut Vec<El>) -> El {
    let kit = &app.kit;
    let lang = app.language();
    let state = &app.filters;
    let values = &state.values;
    let choices = &state.options;
    let labeled = |label, control| filter_field(kit, label, control);
    let all_types = lang.tr("All types", "Tous les types", "Todos los tipos");
    let all_voices = lang.tr("All voices", "Toutes les voix", "Todas las voces");
    let type_label = lang.tr("Type", "Type", "Tipo");
    let track_type = name_select(
        app,
        "type",
        (type_label, all_types),
        type_names(choices.types.iter().cloned(), &values.track_type),
        &values.track_type,
        |s, value| s.filters.values.track_type = value,
    )
    .menu_width(220.0)
    .build(kit, layers);
    let voice_label = lang.tr("Voice", "Voix", "Voz");
    let singer = match &values.voice {
        Voice::All | Voice::Instrumental => None,
        Voice::Singer(singer) => Some(singer.as_str()),
    };
    let voice = search_name_select(
        app,
        "voice",
        (voice_label, all_voices),
        choices.singers.iter().cloned(),
        singer,
        |s, value| s.filters.values.voice = value.map_or(Voice::All, Voice::Singer),
    )
    .width(168.0)
    .menu_width(280.0)
    .build(kit, layers);
    let rating = rating_select(
        app,
        "rating-filter",
        SelectAppearance::Field,
        values.stars,
        choices.ratings.as_ref(),
        |s, stars| s.filters.values.stars = stars,
    )
    .width(144.0)
    .menu_width(220.0)
    .build(kit, layers);

    let years = state.bounds.unwrap_or_default();
    let field_kit = app.field_kit(kit, Role::Form);
    let (tag_label, all_tags) = tag_labels(lang);
    let year_range = row()
        .center_y()
        .gap(4.0)
        .child(year_field(
            &field_kit,
            state,
            |s| &mut s.filters,
            0,
            lang.tr("First year", "Première année", "Primer año"),
            (years.0, values.years.1),
            false,
        ))
        .child(text("–").font(kit.ty.ui).color(kit.c.text_muted))
        .child(year_field(
            &field_kit,
            state,
            |s| &mut s.filters,
            1,
            lang.tr("Last year", "Dernière année", "Último año"),
            (values.years.0, years.1),
            false,
        ));
    row()
        .w_full()
        .items_end()
        .flex_wrap()
        .gap(8.0)
        .child(labeled(type_label, track_type))
        .child(labeled(voice_label, voice))
        .child(labeled(
            tag_label,
            name_select(
                app,
                "discover-tag-filter",
                (tag_label, all_tags),
                choices.tags.iter().cloned(),
                &values.tag,
                |s, tag| s.filters.values.tag = tag,
            )
            .build(kit, layers),
        ))
        .child(labeled(lang.tr("Rating", "Note", "Puntuación"), rating))
        .child(labeled(
            lang.tr("Recording year", "Année d’enregistrement", "Año de grabación"),
            year_range,
        ))
        .child(labeled(
            "Tempo (BPM)",
            bpm_filter(
                app,
                &field_kit,
                state,
                |s| &mut s.filters,
                ["bpm-min", "bpm-max"],
            ),
        ))
        .child(reset_filters_button(app, App::reset_filters).key("reset-filters"))
}

pub(crate) fn tag_labels(lang: Language) -> (&'static str, &'static str) {
    (
        lang.tr("Tag", "Tag", "Etiqueta"),
        lang.tr("All tags", "Tous les tags", "Todas las etiquetas"),
    )
}

pub(crate) fn type_names(
    names: impl IntoIterator<Item = String>,
    current: &Option<String>,
) -> Vec<String> {
    let mut names: Vec<_> = names.into_iter().collect();
    if let Some(name) = current.as_ref().filter(|name| !names.contains(name)) {
        names.push(name.clone());
    }
    names.sort_by_cached_key(|name| crate::reference_data::type_order(name));
    names
}

pub(crate) fn name_select(
    app: &App,
    key: &'static str,
    (label, all): (&str, &str),
    names: impl IntoIterator<Item = String>,
    current: &Option<String>,
    change: impl Fn(&mut App, Option<String>) + Clone + 'static,
) -> Select {
    let mut names: Vec<_> = names.into_iter().collect();
    if let Some(name) = current.as_ref().filter(|name| !names.contains(name)) {
        names.push(name.clone());
    }
    let selected = names.iter().position(|name| Some(name) == current.as_ref());
    let options = std::iter::once(all.to_owned())
        .chain(names.iter().cloned())
        .collect();
    select(
        app,
        key,
        label,
        options,
        Some(selected.map_or(0, |i| i + 1)),
        all,
        move |s, index| {
            change(s, index.checked_sub(1).map(|i| names[i].clone()));
        },
    )
    .appearance(SelectAppearance::Field)
    .width(144.0)
}

pub(crate) fn rating_select(
    app: &App,
    key: &'static str,
    appearance: SelectAppearance,
    stars: Option<u8>,
    available: Option<&BTreeSet<u8>>,
    set: impl Fn(&mut App, Option<u8>) + Clone + 'static,
) -> Select {
    let lang = app.language();
    let all = lang.tr("All ratings", "Toutes les notes", "Todas las puntuaciones");
    let unrated = lang.tr("Unrated", "Sans note", "Sin puntuación");
    let ratings: Vec<_> = (0..=5)
        .filter(|rating| Some(*rating) == stars || available.is_none_or(|set| set.contains(rating)))
        .collect();
    let options = std::iter::once(all.to_owned())
        .chain(ratings.iter().map(|&rating| {
            if rating == 0 {
                unrated.to_owned()
            } else {
                let icon = "★".repeat(usize::from(rating));
                format!("{icon}  {rating}/5")
            }
        }))
        .collect();
    let selected = ratings.iter().position(|&rating| Some(rating) == stars);
    select(
        app,
        key,
        lang.tr("Rating", "Note", "Puntuación"),
        options,
        Some(selected.map_or(0, |index| index + 1)),
        all,
        move |s, index| set(s, index.checked_sub(1).map(|i| ratings[i])),
    )
    .appearance(appearance)
    .width(124.0)
}

fn year_field(
    kit: &Kit,
    state: &TrackFilters,
    edit: fn(&mut App) -> &mut TrackFilters,
    index: usize,
    label: &str,
    bounds: (i32, i32),
    music: bool,
) -> El {
    NumberField::new(&state.year_fields[index])
        .integer()
        .stepper(true)
        .range(f64::from(bounds.0)..=f64::from(bounds.1))
        .label(label)
        .width(Some(92.0))
        .disabled(state.bounds.is_none())
        .on_edit(move |s: &mut App| &mut edit(s).year_fields[index])
        .on_change(move |s: &mut App, value| {
            if let Some(value) = value {
                let years = &mut edit(s).values.years;
                if index == 0 {
                    years.0 = value as i32;
                } else {
                    years.1 = value as i32;
                }
            }
        })
        .on_commit(move |s: &mut App, value| {
            if value.is_none() {
                let state = edit(s);
                let year = [state.values.years.0, state.values.years.1][index];
                state.year_fields[index].set_value(Some(f64::from(year)));
            }
        })
        .build(kit)
        .key(if music {
            ["music-year-0", "music-year-1"][index]
        } else {
            ["year-0", "year-1"][index]
        })
}

fn bpm_filter(
    app: &App,
    kit: &Kit,
    state: &TrackFilters,
    edit: fn(&mut App) -> &mut TrackFilters,
    keys: [&'static str; 2],
) -> El {
    let lang = app.language();
    let fields = [
        (
            lang.tr("Minimum BPM", "BPM minimum", "BPM mínimo"),
            "Min",
        ),
        (
            lang.tr("Maximum BPM", "BPM maximum", "BPM máximo"),
            lang.tr("Max", "Max", "Máx"),
        ),
    ];
    let help = lang.tr(
        "Filter by playback tempo",
        "Filtrer par tempo de lecture",
        "Filtrar por tempo de reproducción",
    );
    row()
        .center_y()
        .gap(5.0)
        .children(
            fields.into_iter().enumerate().map(|(index, (label, placeholder))| {
                NumberField::new(&state.bpm_fields[index])
                    .integer()
                    .min(0.0)
                    .label(label)
                    .description(help)
                    .placeholder(placeholder)
                    .width(Some(56.0))
                    .on_edit(move |app: &mut App| &mut edit(app).bpm_fields[index])
                    .on_change(move |app: &mut App, value| {
                        edit(app).values.bpm_range[index] = value;
                    })
                    .build(kit)
                    .key(keys[index])
            }),
        )
}

fn track_at(db: &Catalog, index: usize, music: bool) -> &Track {
    if music {
        &db.music_tracks[index]
    } else {
        &db.tracks[index]
    }
}

pub(crate) fn format_bpm(bpm: f64) -> String {
    bpm.round().to_string()
}

pub(crate) fn track_bpm(bpm: Option<f64>) -> Option<String> {
    bpm.map(|value| format!("{} BPM", format_bpm(value)))
}

pub(crate) fn playback_bpm(bpm: Option<f64>, speed: u8) -> Option<f64> {
    bpm.filter(|bpm| bpm.is_finite() && *bpm > 0.0)
        .map(|bpm| bpm * (f64::from(speed) / f64::from(crate::audio::NORMAL_SPEED)))
        .filter(|bpm| bpm.is_finite())
}

pub(crate) fn playback_bpm_label(bpm: Option<f64>, speed: u8) -> Option<String> {
    let effective = playback_bpm(bpm, speed)?;
    let original = track_bpm(bpm)?;
    if speed == crate::audio::NORMAL_SPEED {
        Some(original)
    } else {
        Some(format!("{original} → {} BPM", format_bpm(effective)))
    }
}

fn track_comment(kit: &Kit, comment: Option<&str>) -> Option<El> {
    let comment = comment.map(str::trim).filter(|value| !value.is_empty())?;
    let line = comment.split_whitespace().collect::<Vec<_>>().join(" ");
    Some(
        text(line)
            .font(kit.ty.ui)
            .color(kit.c.text_muted)
            .truncate()
            .help(comment),
    )
}

pub(crate) fn missing_file_label(lang: Language) -> &'static str {
    lang.tr("Missing file", "Fichier manquant", "Archivo faltante")
}

pub(crate) fn track_preview_indicator(kit: &Kit, lang: Language) -> El {
    let label = lang.tr("In preview", "En préécoute", "En preescucha");
    icon(&HEADPHONES_ICON, 16.0)
        .key("track-preview-indicator")
        .color(kit.c.text_base)
        .role("image")
        .label(label)
        .help(label)
}

pub(crate) fn scheduled_background(surface: Color) -> Color {
    Color::BLACK.mix(Color::WHITE, if surface.luminance() > 0.35 { 0.65 } else { 0.095 })
}

fn track_date(t: &Track, lang: Language) -> &str {
    if t.date.is_empty() {
        lang.tr("Unknown date", "Date inconnue", "Fecha desconocida")
    } else {
        &t.date
    }
}

pub(crate) fn track_lines(t: &Track, lang: Language, title: &str) -> (String, String) {
    let orchestras = if t.orchestra_names.is_empty() {
        std::slice::from_ref(&t.primary)
    } else {
        &t.orchestra_names[..]
    }
    .iter()
    .map(|name| name.trim())
    .filter(|name| !name.is_empty() && !name.eq_ignore_ascii_case(crate::library::UNKNOWN_ORCHESTRA))
    .collect::<Vec<_>>()
    .join(", ");
    let singers = t.singer_credit(lang);
    let heading = [title, orchestras.as_str(), singers.as_str()]
        .into_iter()
        .filter(|value| !value.is_empty())
        .collect::<Vec<_>>()
        .join(" · ");
    let bpm = playback_bpm_label(t.bpm, t.audio.speed);
    let mut details = vec![t.track_type.as_str(), track_date(t, lang)];
    details.extend(t.genre.as_deref().map(str::trim).filter(|genre| !genre.is_empty()));
    details.extend(bpm.as_deref());
    (heading, details.join(" - "))
}

pub(crate) fn track_row(app: &App, index: usize, music_row: Option<usize>) -> El {
    let Ok((db, settings)) = &app.catalog else {
        return el();
    };
    let music = music_row.is_some();
    let t = track_at(db, index, music);
    let scheduled = app.track_scheduled(t);
    let missing_file = t.missing_file();
    let local = if music {
        t.is_local
    } else {
        app.discovery_has_file(t.id)
    };
    let lang = app.language();
    let playlist_entry = music_row.and_then(|row| app.music.playlist_entry(row));
    let previewing = music && app.music.is_previewing(t, playlist_entry);
    let cards = app.panel_kit(Role::Cards);
    let color = if music {
        app.track_color(t.color, &t.track_type, t.is_cortina)
    } else {
        None
    };
    let background = match (color, previewing) {
        (Some(color), true) => color.mix(cards.c.info.bg, 0.22),
        (Some(color), false) => color,
        (None, true) => cards.c.info.bg,
        (None, false) => cards.c.layer_01,
    };
    let background = if scheduled { scheduled_background(background) } else { background };
    let kit = &if color.is_some() || scheduled { app.surface_kit(background) } else { cards };
    let mut display_title = t.display_title(lang);
    if !music && app.discovery_files.as_ref().and_then(|files| files.get(&t.id)).is_some_and(|files| files.all_restored) {
        display_title = format!("{display_title} · {}",crate::restoration::badge(lang));
    }
    let title = display_title.as_str();
    let (heading, details) = if music {
        let (heading, bold_length, details) = if app.active_tab == Tab::Cortinas {
            let bpm = playback_bpm_label(t.bpm, t.audio.speed);
            let credit = t.credit();
            let heading = if credit.is_empty() {
                title.to_owned()
            } else {
                format!("{credit} - {title}")
            };
            (heading, credit.len(), bpm)
        } else {
            let (heading, details) = track_lines(t, lang, title);
            (heading, title.len(), Some(details))
        };
        let (heading, bold_length) = if missing_file {
            let label = missing_file_label(lang);
            (format!("{label} — {heading}"), label.len())
        } else {
            (heading, bold_length)
        };
        let label = text(&heading).help(&heading);
        let label = if previewing {
            label.font(kit.ty.body_medium)
        } else {
            label
                .font(kit.ty.body)
                .spans(vec![Span::new(0, bold_length).bold()])
        };
        (label, details)
    } else {
        let date = track_date(t, lang);
        let orchestras = t.orchestra_names.join(" · ");
        let singers = t.singer_credit(lang);
        let mut details = format!("{date}  ·  {}  ·  {orchestras}  ·  {singers}", t.track_type);
        for value in t.artist.iter().chain(&t.genre) {
            details.push_str("  ·  ");
            details.push_str(value);
        }
        if t.is_cortina {
            details.push_str("  ·  Cortina");
        }
        if let Some(bpm) = track_bpm(t.bpm) {
            details = format!("{bpm}  ·  {details}");
        }
        (
            text(if missing_file {
                format!("{} — {title}", missing_file_label(lang))
            } else {
                title.to_owned()
            })
            .font(kit.ty.body_medium),
            Some(details),
        )
    };
    let playable = !missing_file && t.can_find_file();
    let id = t.id;
    let play = |mode| {
        move |s: &mut App| {
            if let Ok((db, settings)) = &s.catalog {
                let track = if music {
                    db.music_tracks.iter().find(|track| track.id == id)
                } else {
                    db.tracks.get(index)
                };
                if let Some(track) = track {
                    if let (PlaybackMode::Preview, Some((playlist, _))) = (mode, playlist_entry) {
                        let preview = PreviewTrack {
                            id: track.id,
                            playlist_entry,
                            as_cortina: false,
                        };
                        s.audio.preview_list_track(
                            settings,
                            db,
                            track,
                            preview,
                            PreviewSource::Track(preview),
                            s.music.playlist_preview_tracks(playlist),
                        );
                    } else {
                        s.audio.search(settings, db, track, mode, playlist_entry);
                    }
                }
            }
        }
    };
    let broadcast = || {
        let label = if scheduled {
            lang.tr(
                "Already scheduled · Add again",
                "Déjà programmé · Ajouter de nouveau",
                "Ya programado · Añadir de nuevo",
            )
        } else {
            lang.tr("Add to Broadcast", "Ajouter à la diffusion", "Añadir a la difusión")
        };
        let button = IconButton::new(&BROADCAST_TAB_ICON)
            .shortcut(app.commands.label(commands::Action::Add))
            .control_size(ControlSize::Large)
            .variant(if scheduled { IconButtonVariant::Ghost } else { IconButtonVariant::Submit })
            .label(label)
            .help(label)
            .disabled(!playable);
        crate::motion::add_button(button, kit, play(PlaybackMode::Broadcast))
            .key(PlaybackMode::Broadcast.output_key())
    };
    let heading = heading.color(if missing_file {
        kit.c.danger.fg
    } else {
        kit.c.text_base
    });
    let summary = details.map(|details| {
        let label = text(&details)
            .font(kit.ty.ui)
            .color(if missing_file {
                kit.c.danger.fg
            } else {
                kit.c.text_muted
            })
            .help(details);
        if music {
            label.max_lines(1)
        } else {
            label.truncate()
        }
    });
    let content = row()
        .w_full()
        .grow(1.0)
        .center_y()
        .gap(8.0)
        .px(TRACK_ROW_PADDING)
        .fill(background)
        .children(
            music_row
                .filter(|_| settings.show_track_numbers())
                .and_then(|row| music_ui::track_number(app, kit, row)),
        )
        .children(music_row.map(|row| music_ui::selection_checkbox(app, kit, row, title)))
        .children(if music && local {
            crate::versions::panel::columns(app, kit, t)
        } else {
            None
        })
        .children((!music).then(|| likes::toggle(app, kit, id, db.liked_tracks.contains(&id))))
        .child(
            col()
                .key("track-description")
                .grow(1.0)
                .min_w(0.0)
                .shrink()
                .gap(3.0)
                .child(if music {
                    row()
                        .center_y()
                        .gap(6.0)
                        .min_w(0.0)
                        .children(previewing.then(|| track_preview_indicator(kit, lang)))
                        .child(heading.max_lines(1).min_w(0.0).shrink())
                        .children(crate::track_audio_ui::modified_label(
                            app,
                            kit,
                            t.audio != catalog::TrackAudio::default(),
                        ))
                } else {
                    heading.truncate()
                })
                .child(if music {
                    row().center_y().gap(8.0)
                        .children(summary.map(|summary| summary.min_w(0.0).shrink()))
                        .child(text(crate::audio_ui::duration_label(app.audio.track_duration(t)))
                            .key("library-track-duration")
                            .font(kit.ty.ui)
                            .color(kit.c.text_muted))
                } else {
                    el().children(summary)
                })
                .children(if music {
                    None
                } else {
                    track_comment(kit, t.comments.as_deref())
                }),
        )
        .children(local.then(|| {
            music_ui::rating_stars(app, kit, t.rating, move |s, rating| {
                music_ui::rate_track(s, id, rating)
            })
        }))
        .children((music && !local).then(|| music_ui::rating_summary(app, kit, t.rating)))
        .children(music.then(|| {
            let anchor = match playlist_entry {
                Some((_, entry)) => format!("music-playlist-details-{entry}"),
                None => format!("music-library-details-{id}"),
            };
            music_ui::track_details_button(app, kit, anchor, id)
        }))
        .children(if music {
            crate::track_audio_ui::track_button_in_list(
                app,
                id,
                "track-audio-settings-button",
                ControlSize::Large,
                playlist_entry.map(|(playlist, entry)| {
                    crate::track_edit::TrackList::Playlist { playlist, entry }
                }),
            )
        } else {
            None
        })
        .children(local.then(|| {
            let (glyph, label, help) = app.audio.preview_action(
                PreviewSource::Track(PreviewTrack {
                    id,
                    playlist_entry,
                    as_cortina: false,
                }),
                lang,
                lang.tr("Preview", "Écouter", "Escuchar"),
                lang.tr(
                    "Play on the preview output",
                    "Écouter sur la sortie d’écoute",
                    "Reproducir en la salida de escucha",
                ),
            );
            IconButton::new(glyph)
                .control_size(ControlSize::Large)
                .label(label)
                .help(help)
                .shortcut(app.commands.label(commands::Action::Preview))
                .disabled(!playable)
                .on_press(play(PlaybackMode::Preview))
                .build(kit)
                .key(PlaybackMode::Preview.output_key())
        }))
        .children(local.then(broadcast))
        .children(
            (!music && !local)
                .then(|| settings.listening_links(t))
                .into_iter()
                .flatten()
                .map(|(service, url)| music_ui::listening_button(&app.kit, lang, service, url)),
        );
    let content = if let Some(row) = music_row {
        music_ui::music_track_context(content.into(), index, row)
    } else if local {
        music_ui::catalog_track_context(content.into(), index)
    } else {
        content.into()
    };
    col()
        .w_full()
        .h(TRACK_ROW_HEIGHT)
        .child(content)
        .child(app.divider(kit, Divider::horizontal()))
        .children((!music && app.commands.discovery_track == Some(id)).then(|| {
            el().key("discovery-selection")
                .absolute(0., 0.).w_full().h_full().radius(4.)
                .border(2., kit.c.border_focus).inert().a11y_hidden()
        }))
        .children((previewing && playlist_entry.is_some()).then(|| {
            el().key("track-preview-frame")
                .matched("preview-highlight")
                .matched_motion(crate::motion::ease(0.16))
                .absolute(0.0, 0.0)
                .w_full()
                .h_full()
                .radius(4.0)
                .border(2.0, app.kit.c.bg_icon_button_contrast)
                .a11y_hidden()
        }))
}

fn credits(page: Credits, kit: &Kit, lang: Language, layers: &mut Vec<El>, photos: &str) {
    let link = |label: &str, url: &str| {
        let url = url.to_owned();
        action(label)
            .variant(ButtonVariant::Ghost)
            .on_press(move |s: &mut App| {
                if let Err(error) = webbrowser::open(&url) {
                    s.credits = None;
                    s.browser_error(error.to_string());
                }
            })
            .build(kit)
            .role("link")
    };
    let entries = photos.lines().filter_map(|line| {
        let [id, name, file, author, credit, license, url, source] =
            line.split('\t').collect::<Vec<_>>()[..]
        else {
            return None;
        };
        if [source, url].iter().any(|link| !link.is_empty()
            && !link.starts_with("https://") && !link.starts_with("http://")) {
            return None;
        }
        let mut body = col().gap(4.0).child(copy(author, kit));
        if !credit.is_empty() {
            body = body.child(copy(credit, kit));
        }
        body = if url.is_empty() {
            body.child(copy(license, kit))
        } else {
            body.child(row().child(link(license, url)))
        };
        Some(
            Card::new()
                .title(name, None)
                .child(row().child(link(file, source).max_w(460.0)))
                .child(body)
                .build(kit)
                .key(id.to_owned()),
        )
    });
    let (id, title, description, content) = match page {
        Credits::Photos => (
            "credits",
            lang.tr("Photo credits", "Crédits photographiques", "Créditos de fotos"),
            lang.tr(
                "Sources and licenses for the orchestra thumbnails.",
                "Sources et licences des vignettes des orchestres.",
                "Fuentes y licencias de las miniaturas de las orquestas.",
            ),
            col().padding(12.0).gap(8.0).children(entries),
        ),
        Credits::Data => (
            "data-credits",
            data_source_label(lang),
            lang.tr(
                "How we compiled the Discover catalogue.",
                "Comment nous avons constitué le catalogue de Découverte.",
                "Cómo recopilamos los datos del catálogo de Descubrir.",
            ),
            data_sources(kit, lang, link),
        ),
    };
    let viewport = col()
        .key(format!("{id}-scroll"))
        .min_h(0.0)
        .grow(1.0)
        .scroll(ScrollSpec::default())
        .child(content);
    Dialog::new(id, title)
        .open(true)
        .width(600.0)
        .description(description)
        .close_label(lang.close())
        .child(kit.scroll_bar(viewport).min_h(0.0).grow(1.0))
        .on_close(|s: &mut App| s.credits = None)
        .build(kit, layers);
}

fn data_sources(kit: &Kit, lang: Language, link: impl Fn(&str, &str) -> El) -> El {
    let section = |title: &str, body: &str| {
        col()
            .gap(6.0)
            .child(text(title).font(kit.ty.body_medium).color(kit.c.text_base))
            .child(copy(body, kit))
    };
    col()
        .padding(12.0)
        .gap(18.0)
        .child(
            section(
                lang.tr("Classic orchestras", "Orchestres classiques", "Orquestas clásicas"),
                lang.tr(
                    "We imported titles, recording dates, genres and vocal credits from Sean Ericson’s Tango Discographies (MIT license). We compared entries with MusicBrainz core data (CC0) by orchestra, title and exact date. Not every recording appears in both sources.",
                    "Les titres, dates d’enregistrement, genres et crédits vocaux proviennent de Tango Discographies de Sean Ericson (licence MIT). Nous les avons comparés aux données principales de MusicBrainz (CC0) par orchestre, titre et date exacte. Certaines prises ne figurent que dans une des deux sources.",
                    "Los títulos, fechas de grabación, géneros y créditos vocales proceden de Tango Discographies de Sean Ericson (licencia MIT). Los cotejamos con los datos principales de MusicBrainz (CC0) por orquesta, título y fecha exacta. Algunas grabaciones solo figuran en una de las dos fuentes.",
                ),
            )
            .child(
                row()
                    .child(link("Tango Discographies", "https://github.com/sericson0/tango-discographies")
                        .key("discographies-link"))
                    .child(link("MusicBrainz", "https://musicbrainz.org/doc/MusicBrainz_Database")
                        .key("musicbrainz-link")),
            ),
        )
        .child(section(
            lang.tr("Different takes", "Distinguer les prises", "Cómo distinguimos las tomas"),
            lang.tr(
                "The same title may appear several times. Different matrix numbers can identify separate takes, even on the same day. We set aside incomplete or conflicting classic entries. A missing singer credit alone does not mean a track is instrumental.",
                "Un même titre peut apparaître plusieurs fois. Des numéros de matrice différents permettent de distinguer deux prises enregistrées le même jour. Nous avons écarté les fiches classiques incomplètes ou contradictoires. L’absence de chanteur crédité ne suffit pas à conclure qu’un morceau est instrumental.",
                "Un título puede aparecer varias veces. Los números de matriz permiten distinguir tomas incluso del mismo día. Dejamos aparte las fichas clásicas incompletas o contradictorias. La falta de un crédito vocal no basta para considerar instrumental una grabación.",
            ),
        ))
        .child(section(
            lang.tr("Modern orchestras", "Orchestres modernes", "Orquestas modernas"),
            lang.tr(
                "We compiled track lists and credits from artists, labels and album pages on Apple Music, Bandcamp, Deezer and Spotify. The date indicates the earliest documented release, not necessarily the recording session. Some genres were inferred from the title or the classic repertoire.",
                "Nous avons relevé les titres et les crédits dans les discographies des artistes et des labels, ainsi que sur les pages d’albums d’Apple Music, Bandcamp, Deezer et Spotify. La date indique la première sortie documentée, pas forcément la séance d’enregistrement. Certains genres ont été déduits du titre ou du répertoire classique.",
                "Recopilamos títulos y créditos de las discografías de artistas y sellos y de las páginas de álbumes de Apple Music, Bandcamp, Deezer y Spotify. La fecha indica la primera publicación documentada, no necesariamente la sesión de grabación. Algunos géneros se dedujeron del título o del repertorio clásico.",
            ),
        ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::color::hex;

    #[test]
    fn menu_background_contrasts_with_the_player() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("menus.sqlite");
        std::fs::write(&path, catalog::SHIPPED_DATABASE).unwrap();
        let mut app = App::new(catalog::open(&path));
        for color in ["#2f2567", "#eeeef8", "#777777"] {
            let (_, settings) = app.catalog.as_mut().unwrap();
            settings
                .set_palette(Palette::read(&format!("surface={color},tabs=#eeeef8")))
                .unwrap();
            let menu = app.menu_kit();
            let player = app.panel_kit(Role::Surface);
            assert!(crate::appearance::contrast(menu.c.layer_01, player.c.layer_01) >= 4.5);
            assert!(crate::appearance::contrast(menu.c.text_base, menu.c.layer_01) >= 4.5);
        }
    }

    fn finish_discovery_index(rt: &mut rune::Runtime<App>) {
        let start = Instant::now();
        while rt.state.discovery_pending.is_some() {
            assert!(start.elapsed() < Duration::from_secs(10));
            rt.frame(1.0 / 60.0);
        }
        assert!(rt.state.discovery_matches.is_some());
    }

    #[test]
    fn gallery_sources_open_beside_photo_credits_and_close_with_escape() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("sources.sqlite");
        std::fs::write(&path, catalog::SHIPPED_DATABASE).unwrap();
        let (catalog, mut settings) = catalog::open(&path).unwrap();
        settings.set_language(Language::French).unwrap();
        let mut cards = catalog.orchestras.iter().filter(|o| o.count > 0);
        let first = format!("orchestra-{}", cards.next().unwrap().id);
        let last = format!("orchestra-{}", cards.next_back().unwrap().id);
        let mut rt = rune::App::new(spec())
            .init(move || App::new(Ok((catalog, settings))))
            .headless_runtime((640.0, 480.0), rune::Env::default());
        rt.frame(0.0);
        let click = |rt: &mut rune::Runtime<App>, key: &str| {
            let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.3);
        };
        click(&mut rt, "t-database");
        assert!(rt.find(&first).is_some());
        assert!(rt.find(&last).is_none());
        rt.update(|_, tx| tx.scroll_to_bottom_instant(GALLERY));
        rt.frame(0.3);
        assert!(rt.find(&first).is_none());
        assert!(rt.find(&last).is_some());
        let (x, y) = rt.find("photo-credits").unwrap();
        let (sx, sy) = rt.find("data-sources").unwrap();
        assert!(sx > x && (sy - y).abs() < 1.0);
        click(&mut rt, "data-sources");
        assert!(rt.find("discographies-link").is_some());
        assert!(rt.find("musicbrainz-link").is_some());
        rt.update(|_, tx| tx.scroll_to_bottom_instant("data-credits-scroll"));
        rt.frame(0.3);
        assert!(rt.elements().iter().any(|el| {
            el.visible[3] > 0.0
                && el.text.as_deref().is_some_and(|s| s.contains("première sortie documentée"))
        }));
        rt.key(KeyEvent {
            key: Key::Escape,
            mods: Mods::default(),
        });
        rt.frame(0.3);
        assert!(rt.state.credits.is_none());
        click(&mut rt, "photo-credits");
        assert!(rt.find("credits-scroll").is_some());
    }

    #[test]
    fn operation_notices_are_centered_readable_and_expire_independently() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("notices.sqlite");
        std::fs::write(&path, catalog::SHIPPED_DATABASE).unwrap();
        let (_, mut settings) = catalog::open(&path).unwrap();
        settings.set_language(Language::French).unwrap();
        settings
            .set_palette(Palette::read("tabs=#ededf7,surface=#2e2463,text=#842b89"))
            .unwrap();
        let mut rt = rune::App::new(spec())
            .init(move || App::new(catalog::open(&path)))
            .headless_runtime((640.0, 480.0), rune::Env::default());
        let before = Instant::now();
        rt.update(|app, _| {
            app.audio.operation_notices.push(
                "12 morceaux ajoutés à la playlist",
                Some("Osvaldo Pugliese".into()),
            );
            app.notify("Playlist enregistrée");
        });
        let expires = rt.state.audio.operation_notices.visible[0].expires;
        assert!(expires >= before + Duration::from_secs(3));
        assert!(expires <= Instant::now() + Duration::from_secs(3));
        rt.frame(0.3);
        let elements = rt.elements();
        let card = elements
            .iter()
            .find(|item| item.key.as_deref() == Some("operation-1"))
            .unwrap();
        let [left, top, width, height] = card.rect;
        assert_eq!(card.fill, hex("#65D995").unwrap());
        assert_eq!(card.radius, 12.0);
        assert!((left + width / 2.0 - 320.0).abs() < 1.0, "{:?}", card.rect);
        assert!(top >= 0.0 && top + height <= 456.0, "{:?}", card.rect);
        assert!(crate::appearance::contrast(card.fill, hex("#2e2463").unwrap()) >= 4.5);
        for label in ["12 morceaux ajoutés à la playlist", "Osvaldo Pugliese"] {
            let line = elements
                .iter()
                .find(|item| item.text.as_deref() == Some(label))
                .unwrap();
            assert!(!line.text_cut);
            assert!(line.visible[3] >= line.rect[3]);
            assert!(crate::appearance::contrast(line.text_color.unwrap(), card.fill) >= 4.5);
        }
        let (x, y) = rt.find("toast-region/operation-1/top/close").unwrap();
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.3);
        assert_eq!(rt.state.audio.operation_notices.visible.len(), 1);
        assert_eq!(rt.state.audio.operation_notices.visible[0].title, "Playlist enregistrée");

        rt.update(|app, _| {
            app.audio.operation_notices.visible[0].expires = Instant::now();
        });
        rt.frame(0.3);
        assert!(rt.state.audio.operation_notices.visible.is_empty());
        assert!(rt
            .elements()
            .iter()
            .all(|item| item.role != "status" || !item.path.contains("toast-region")));

        rt.update(|app, _| {
            let notices = &mut app.audio.operation_notices;
            notices.warn_duplicate("Doublon".into());
            notices.push_notice("Analyse impossible".into(), None, NoticeKind::Error);
        });
        rt.frame(0.3);
        let elements = rt.elements();
        for (title, color) in [("Doublon", "#FFA047"), ("Analyse impossible", "#B42332")] {
            let card = elements.iter().find(|e| e.role == "status" && e.label.as_deref() == Some(title)).unwrap();
            let line = elements.iter().find(|e| e.text.as_deref() == Some(title)).unwrap();
            assert_eq!(card.fill, hex(color).unwrap());
            assert_eq!(card.radius, 12.0);
            assert!(crate::appearance::contrast(line.text_color.unwrap(), card.fill) >= 4.5);
        }
    }

    #[test]
    fn resetting_from_settings_requires_confirmation_and_preserves_the_catalogue() {
        use rune::Env;

        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("catalogue.sqlite");
        let audio = directory.path().join("my-track.wav");
        catalog::seed_user_tracks(&path, &[]).unwrap();
        std::fs::write(&audio, b"audio file").unwrap();
        let (_, mut settings) = catalog::open(&path).unwrap();
        settings.set_language(Language::French).unwrap();
        settings.set_dark_mode(true).unwrap();
        settings
            .set_music_directory(directory.path().to_owned())
            .unwrap();
        let db = settings.db;
        db.execute_batch(
            "BEGIN;
             INSERT INTO orchestras (id, name) VALUES (9000, 'My orchestra');
             INSERT INTO singers (id, name) VALUES (9000, 'My singer');
             INSERT INTO musical_types (id, name) VALUES (9000, 'My type');
             INSERT INTO tags (id, name) VALUES (9000, 'My tag');
             INSERT INTO tracks (id, title, musical_type_id, primary_orchestra_id, is_local)
             VALUES (30000, 'My track', 9000, 9000, 1);
             INSERT INTO track_orchestras VALUES (30000, 9000), (1, 9000);
             UPDATE builtin_tracks SET musical_type_id = 9000, primary_orchestra_id = 9000 WHERE id = 1;
             INSERT INTO track_singers VALUES (1, 9000), (30000, 9000);
             INSERT INTO track_tags VALUES (1, 9000), (30000, 9000);
             INSERT INTO playlists (id, name) VALUES (9000, 'My playlist');
             INSERT INTO playlist_tracks (playlist_id, position, track_id) VALUES (9000, 1, 30000);
             INSERT INTO playlist_tracks (playlist_id, position, track_id)
             SELECT id, 1, 1 FROM playlists WHERE is_system AND name = 'broadcast';
             INSERT INTO playlist_folders (id, name) VALUES (9000, 'My folder');
             INSERT INTO playlist_folder_playlists VALUES (9000, 9000);
             INSERT INTO tandas (id, title, musical_type_id, primary_orchestra_id)
             VALUES (9000, 'My tanda', 9000, 9000);
             INSERT INTO tanda_tracks (tanda_id, position, track_id) VALUES (9000, 1, 30000);
             COMMIT;",
        )
        .unwrap();
        db.execute(
            "UPDATE tracks SET file_path = ?1 WHERE id = 30000",
            [audio.to_str().unwrap()],
        )
        .unwrap();
        let count = |sql: &str| db.query_row(sql, [], |row| row.get::<_, i64>(0)).unwrap();
        let catalogue_count = count("SELECT count(*) FROM builtin_tracks");
        let singer_count = count("SELECT count(*) FROM singers WHERE is_builtin");
        let mut rt = rune::App::new(spec())
            .init(move || App::new(catalog::open(&path)))
            .headless_runtime((640.0, 480.0), Env::default());
        rt.frame(0.0);
        let click = |rt: &mut rune::Runtime<App>, key: &str| {
            let (x, y) = rt
                .find(key)
                .unwrap_or_else(|| panic!("Missing element: {key}"));
            rt.pointer_move(x, y);
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.3);
        };
        let shows = |rt: &rune::Runtime<App>, text: &str| {
            rt.elements().iter().any(|item| {
                !item.exiting
                    && item.visible[3] > 0.0
                    && item
                        .text
                        .as_deref()
                        .is_some_and(|value| value.contains(text))
            })
        };

        click(&mut rt, "settings");
        rt.set_viewport((1080.0, 740.0), 1.0);
        rt.frame(0.3);
        let dialog = rt
            .elements()
            .into_iter()
            .find(|item| item.key.as_deref() == Some("audio-settings-dialog"))
            .unwrap();
        assert!(dialog.rect[2] >= 800.0 && dialog.rect[3] >= 580.0);
        click(&mut rt, "t-management");
        let backup_y = rt.find("backup-with-files").unwrap().1;
        assert_eq!(rt.find("backup-database").unwrap().1, backup_y);
        assert_eq!(rt.find("restore-database").unwrap().1, backup_y);
        assert!(rt.find("reveal-database").unwrap().1 > backup_y);
        assert!(rt.find("organize-library").unwrap().1 < rt.find("reset-application").unwrap().1);
        click(&mut rt, "t-general");
        rt.set_viewport((640.0, 480.0), 1.0);
        rt.frame(0.3);
        assert!(rt.find("reset-application").is_none());
        rt.set_viewport((640.0, 620.0), 1.0);
        rt.frame(0.3);
        click(&mut rt, "t-management");
        rt.update(|_, tx| tx.scroll_into_view("reset-application"));
        rt.frame(0.3);
        assert!(shows(&rt, "Ce bouton ouvre une fenêtre de confirmation."));
        assert!(shows(&rt, "Vos fichiers audio resteront sur le disque."));
        db.execute(
            "INSERT INTO liked_tracks SELECT id FROM builtin_tracks LIMIT 1",
            [],
        )
        .unwrap();
        click(&mut rt, "reset-application");
        assert!(shows(&rt, "les orchestres et les chanteurs"));
        assert!(shows(&rt, "la liste des morceaux likés et la file de diffusion."));
        assert!(shows(&rt, "Vos fichiers audio resteront sur votre disque."));
        click(&mut rt, "cancel-reset");
        assert_eq!(count("SELECT count(*) FROM tracks"), 1);
        assert_eq!(rt.state.audio.broadcast.entries.len(), 1);

        db.execute_batch(
            "CREATE TRIGGER block_reset BEFORE DELETE ON singers
             BEGIN SELECT RAISE(ABORT, 'Test reset failure'); END;",
        )
        .unwrap();
        rt.update(|_, tx| tx.scroll_into_view("reset-application"));
        rt.frame(0.3);
        click(&mut rt, "reset-application");
        click(&mut rt, "confirm-reset");
        assert!(shows(&rt, "Impossible de réinitialiser l’application"));
        assert_eq!(count("SELECT count(*) FROM liked_tracks"), 1);
        assert_eq!(count("SELECT count(*) FROM tracks"), 1);
        assert_eq!(count("SELECT count(*) FROM tandas"), 1);
        assert_eq!(rt.state.audio.broadcast.entries.len(), 1);
        db.execute_batch("DROP TRIGGER block_reset;").unwrap();

        click(&mut rt, "confirm-reset");
        assert!(shows(&rt, "Réinitialisation terminée"));
        let (updated, settings) = rt.state.catalog.as_ref().unwrap();
        assert!(updated.music_tracks.is_empty());
        assert!(updated.liked_tracks.is_empty());
        assert!(rt.state.audio.broadcast.entries.is_empty());
        assert_eq!(settings.language(), Language::French);
        assert!(settings.dark_mode());
        assert_eq!(settings.music_directory(), Some(directory.path()));
        assert_eq!(std::fs::read(audio).unwrap(), b"audio file");
        assert_eq!(count("SELECT count(*) FROM builtin_tracks"), catalogue_count);
        assert_eq!(count("SELECT count(*) FROM singers"), singer_count);
        assert_eq!(
            count("SELECT count(*) FROM playlists WHERE is_system AND name = 'broadcast'"),
            1
        );
        for table in [
            "playlist_tracks",
            "playlist_folders",
            "playlist_folder_playlists",
            "tandas",
            "tanda_tracks",
        ] {
            assert_eq!(
                count(&format!("SELECT count(*) FROM {table}")),
                0,
                "{table}"
            );
        }
        assert_eq!(
            count("SELECT count(*) FROM playlists WHERE NOT is_system"),
            0
        );
        for kind in crate::reference_data::Kind::ALL {
            assert_eq!(
                count(&format!(
                    "SELECT count(*) FROM {} WHERE NOT is_builtin",
                    kind.table()
                )),
                0
            );
        }
        assert!(!db
            .prepare("PRAGMA foreign_key_check")
            .unwrap()
            .exists([])
            .unwrap());
    }

    #[test]
    fn settings_edit_and_replace_personal_catalog_entries() {
        use rune::Env;

        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("catalogue.sqlite");
        std::fs::write(&path, include_bytes!("../tandalibredb.sqlite")).unwrap();
        let (_, settings) = catalog::open(&path).unwrap();
        let db = settings.db;
        db.execute_batch(
            "BEGIN;
             INSERT INTO orchestras (id, name) VALUES (9000, 'My orchestra');
             INSERT INTO musical_types (id, name) VALUES (9000, 'My type');
             INSERT INTO tracks (id, title, musical_type_id, primary_orchestra_id)
             VALUES (30000, 'Primary', 9000, 9000), (30001, 'Secondary', 9000, 1);
             INSERT INTO track_orchestras VALUES (30000, 9000), (30001, 1), (30001, 9000);
             INSERT INTO tandas (id, title, musical_type_id, primary_orchestra_id)
             VALUES (9000, 'My tanda', 9000, 9000);
             INSERT INTO tanda_tracks (tanda_id, track_id, position) VALUES (9000, 30000, 1);
             COMMIT;",
        )
        .unwrap();
        let mut rt = rune::App::new(spec())
            .init(move || App::new(catalog::open(&path)))
            .headless_runtime((640.0, 480.0), Env::default());
        rt.frame(0.0);
        let click = |rt: &mut rune::Runtime<App>, key: &str| {
            let (x, y) = rt.find(key).unwrap_or_else(|| panic!("Missing element: {key}"));
            rt.pointer_move(x, y);
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.3);
        };
        let has_text = |rt: &rune::Runtime<App>, value: &str| {
            rt.elements()
                .iter()
                .any(|item| item.text.as_deref() == Some(value))
        };
        let enter_name = |rt: &mut rune::Runtime<App>, value: &str| {
            click(rt, "reference-name");
            rt.key(KeyEvent {
                key: Key::Command('a'),
                mods: Mods {
                    cmd: true,
                    ..Mods::default()
                },
            });
            rt.frame(1.0 / 60.0);
            for character in value.chars() {
                rt.key(KeyEvent {
                    key: Key::Text(character.to_string()),
                    mods: Mods::default(),
                });
                rt.frame(1.0 / 60.0);
            }
            rt.frame(0.3);
        };

        click(&mut rt, "settings");
        click(&mut rt, "t-orchestras");
        assert!(has_text(&rt, "From the catalogue"));
        assert!(rt.find("reference-delete-1").is_none());
        click(&mut rt, "reference-delete-9000");
        assert!(has_text(&rt, "Affected tracks: 2 · Affected tandas: 1"));
        assert!(has_text(&rt, "Unknown"));
        click(&mut rt, "reference-confirm-delete");

        click(&mut rt, "t-musical_types");
        click(&mut rt, "reference-delete-9000");
        assert!(has_text(&rt, "Affected tracks: 2 · Affected tandas: 1"));
        assert!(has_text(&rt, "Other"));
        click(&mut rt, "reference-confirm-delete");

        click(&mut rt, "t-tags");
        click(&mut rt, "reference-add");
        enter_name(&mut rt, "My tag");
        click(&mut rt, "reference-save");
        let tag: i64 = db
            .query_row("SELECT id FROM tags WHERE name = 'My tag'", [], |row| row.get(0))
            .unwrap();
        db.execute("INSERT INTO track_tags VALUES (30000, ?1), (30000, 10)", [tag])
            .unwrap();
        db.execute("INSERT INTO tanda_tags VALUES (9000, ?1), (9000, 10)", [tag])
            .unwrap();
        click(&mut rt, &format!("reference-edit-{tag}"));
        enter_name(&mut rt, "My renamed tag");
        click(&mut rt, "reference-save");
        assert!(has_text(&rt, "My renamed tag"));
        click(&mut rt, &format!("reference-delete-{tag}"));
        assert!(has_text(&rt, "Affected tracks: 1 · Affected tandas: 1"));
        click(&mut rt, "reference-confirm-delete");
        assert!(has_text(&rt, "Choose a replacement"));
        click(&mut rt, "reference-replacement-trigger");
        let options = crate::reference_data::Kind::Tag.entries(&db).unwrap();
        let index = options
            .iter()
            .filter(|entry| entry.id != tag)
            .position(|entry| entry.id == 10)
            .unwrap();
        // Choose a replacement already associated with both the track and the tanda.
        click(&mut rt, &format!("option{index}"));
        click(&mut rt, "reference-confirm-delete");
        assert!(!db
            .prepare("SELECT 1 FROM tags WHERE id = ?1")
            .unwrap()
            .exists([tag])
            .unwrap());
        for (sql, count) in [
            ("SELECT count(*) FROM track_orchestras l JOIN orchestras o ON o.id = l.orchestra_id
              WHERE l.track_id IN (30000, 30001) AND o.name = 'Unknown'", 2),
            ("SELECT count(*) FROM tracks t JOIN orchestras o ON t.primary_orchestra_id = o.id
              JOIN musical_types ty ON t.musical_type_id = ty.id
              WHERE t.id = 30000 AND o.name = 'Unknown' AND ty.name = 'Other'", 1),
            ("SELECT count(*) FROM tracks t JOIN musical_types ty ON t.musical_type_id = ty.id
              WHERE t.id = 30001 AND t.primary_orchestra_id = 1 AND ty.name = 'Other'", 1),
            ("SELECT count(*) FROM tandas t JOIN orchestras o ON t.primary_orchestra_id = o.id
              JOIN musical_types ty ON t.musical_type_id = ty.id
              WHERE t.id = 9000 AND o.name = 'Unknown' AND ty.name = 'Other'", 1),
            ("SELECT count(*) FROM track_tags WHERE track_id = 30000 AND tag_id = 10", 1),
            ("SELECT count(*) FROM tanda_tags WHERE tanda_id = 9000 AND tag_id = 10", 1),
        ] {
            assert_eq!(
                db.query_row(sql, [], |row| row.get::<_, i64>(0)).unwrap(),
                count,
                "{sql}"
            );
        }
        assert!(!db.prepare("PRAGMA foreign_key_check").unwrap().exists([]).unwrap());

        click(&mut rt, "t-singers");
        assert!(has_text(&rt, "From the catalogue"));
        assert!(rt.find("reference-edit-1").is_none());
        click(&mut rt, "reference-add");
        enter_name(&mut rt, "My singer");
        click(&mut rt, "reference-save");
        let singer: i64 = db
            .query_row(
                "SELECT id FROM singers WHERE name = 'My singer' AND NOT is_builtin",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(rt.find(&format!("reference-edit-{singer}")).is_some());
    }

    #[test]
    fn catalog_tabs_and_language_preferences_work_through_the_ui() {
        use rune::{Env, Key, Mods};

        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("catalogue.sqlite");
        std::fs::write(&path, include_bytes!("../tandalibredb.sqlite")).unwrap();
        let audio = directory.path().join("Julio De Caro - Quejas de bandoneón.mp3");
        std::fs::write(&audio, b"mp3").unwrap();
        std::fs::write(audio.with_extension("flac"), b"flac").unwrap();
        let (_, settings) = catalog::open(&path).unwrap();
        let connection = settings.db;
        connection
            .execute(
                "UPDATE builtin_tracks SET file_path = ?1 WHERE id = -2016700",
                [audio.file_name().unwrap().to_str().unwrap()],
            )
            .unwrap();
        let report = crate::library::scan(&path, directory.path(), Language::English).unwrap();
        assert_eq!((report.added, report.marked_local), (2, 1));
        connection
            .execute("UPDATE builtin_tracks SET is_local = 0 WHERE id = -2016700", [])
            .unwrap();
        // Keep both a local and a remote result inside the virtualized viewport.
        connection.execute_batch(
            "UPDATE builtin_tracks SET title='Bandoneón fixture', instrumental=0 WHERE id=-2024095;
             UPDATE builtin_tracks SET title='Other' WHERE id NOT IN (-2016700,-2024095)
               AND title LIKE '%bandone%n%';",
        ).unwrap();
        connection
            .execute(
                "INSERT INTO orchestras (name, ranking) VALUES ('Empty test orchestra', 5)",
                [],
            )
            .unwrap();
        let music_id: i64 = connection
            .query_row(
                "SELECT id FROM tracks WHERE file_path LIKE '%.mp3'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        let start = || {
            let path = path.clone();
            let mut rt = rune::App::new(spec())
                .init(move || App::new(catalog::open(&path)))
                .headless_runtime((640.0, 480.0), Env::default());
            rt.frame(0.0);
            rt
        };
        let click = |rt: &mut rune::Runtime<App>, key: &str| {
            let (x, y) = rt
                .find(key)
                .unwrap_or_else(|| panic!("Missing element: {key}"));
            rt.pointer_move(x, y);
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.3);
        };
        let mut rt = start();
        assert_eq!(rt.state.language(), Language::English);
        let default_order = [
            Tab::Music,
            Tab::Cortinas,
            Tab::Tandas,
            Tab::Broadcast,
            Tab::Database,
        ];
        assert_eq!(rt.state.catalog.as_ref().unwrap().1.tab_order(), default_order);
        let tab_positions = default_order.map(|tab| rt.find(&format!("t-{}", tab.id())).unwrap().0);
        assert!(tab_positions.windows(2).all(|pair| pair[0] < pair[1]));
        assert_eq!(rt.state.active_tab, Tab::Music);
        click(&mut rt, "t-database");
        let empty_orchestra = rt
            .state
            .catalog
            .as_ref()
            .unwrap()
            .0
            .orchestras
            .iter()
            .find(|o| o.name == "Empty test orchestra" && o.count == 0)
            .unwrap()
            .id;
        assert!(rt.find(&format!("orchestra-{empty_orchestra}")).is_none());
        rt.update(|_, tx| tx.scroll_to_bottom_instant(GALLERY));
        rt.frame(0.3);
        let gallery_offset = |rt: &rune::Runtime<App>| {
            rt.state.tab_offsets.borrow()[&("database", GALLERY)][1]
        };
        let bottom = gallery_offset(&rt);
        assert!(bottom > 0.0);
        click(&mut rt, "t-music");
        click(&mut rt, "t-database");
        assert_eq!(gallery_offset(&rt), bottom);
        finish_discovery_index(&mut rt);
        let last_orchestra = rt
            .state
            .catalog
            .as_ref()
            .unwrap()
            .0
            .orchestras
            .iter()
            .rfind(|o| o.count > 0)
            .unwrap()
            .id;
        let last_card = format!("orchestra-{last_orchestra}");
        let card_position = rt.find(&last_card).unwrap();
        click(&mut rt, &last_card);
        assert_eq!(rt.state.browsed_orchestra, Some(last_orchestra));
        for _ in 0..30 {
            rt.frame(1.0 / 60.0);
        }
        click(&mut rt, "back-to-orchestras");
        assert_eq!(rt.find(&last_card), Some(card_position));
        rt.update(|_, tx| tx.scroll_to_instant(GALLERY, 0.0, 0.0));
        rt.frame(0.3);
        let first_orchestra = rt.state.catalog.as_ref().unwrap().0.orchestras[0].id;
        click(&mut rt, &format!("orchestra-{first_orchestra}"));
        assert_eq!(rt.state.browsed_orchestra, Some(first_orchestra));
        let db = &rt.state.catalog.as_ref().unwrap().0;
        assert!(rt
            .state
            .results
            .iter()
            .all(|&index| db.tracks[index].orchestras.contains(&first_orchestra)));
        let (x, y) = rt.find(RESULTS).unwrap();
        rt.wheel(x, y, -300.0);
        rt.frame(0.3);
        let results_offset =
            |rt: &rune::Runtime<App>| rt.state.tab_offsets.borrow()[&("database", RESULTS)][1];
        let scrolled = results_offset(&rt);
        assert!(scrolled > 0.0);
        rt.update(|app, _| app.tracks_imported());
        rt.frame(0.3);
        assert_eq!(results_offset(&rt), scrolled);
        click(&mut rt, "discover-advanced-search");
        assert!(rt.find("orchestra-filter-trigger").is_none());
        click(&mut rt, "back-to-orchestras");
        assert!(rt.state.gallery_active());
        click(&mut rt, "search");
        for key in "bandoneon".chars() {
            rt.key(KeyEvent {
                key: Key::Text(key.to_string()),
                mods: Mods::default(),
            });
            rt.frame(1.0 / 60.0);
        }
        rt.frame(0.3);
        let has_label = |rt: &rune::Runtime<App>, label| {
            rt.elements().iter().any(|element| {
                !element.exiting
                    && (element.label.as_deref() == Some(label)
                        || element.text.as_deref() == Some(label))
                    && element.visible[2] > 0.0
                    && element.visible[3] > 0.0
            })
        };
        for label in [
            "Discover",
            "Tangos",
            "Cortinas",
            "Settings",
            "Preview",
            "Broadcast",
            "Listen on YouTube",
            "Rating",
        ] {
            assert!(has_label(&rt, label), "Missing control: {label}");
        }
        for (id, local) in [(-2016700, true), (-2024095, false)] {
            let db = &rt.state.catalog.as_ref().unwrap().0;
            let index = db.tracks.iter().position(|track| track.id == id).unwrap();
            let row_path = format!("/track-{index}/");
            let row_has = |key| {
                rt.elements().iter().any(|element| {
                    !element.exiting
                        && element.path.contains(&row_path)
                        && element.key.as_deref() == Some(key)
                })
            };
            assert_eq!(row_has("listen-youtube"), !local);
            assert!(!row_has("listen-spotify"));
            assert!(!row_has("listen-deezer"));
            assert!(!row_has("listen-apple-music"));
            assert!(!row_has("listen-custom"));
            assert!(!row_has("rating-summary"));
            assert_eq!(row_has("rating-stars"), local);
            for mode in PlaybackMode::ALL {
                assert_eq!(row_has(mode.output_key()), local);
            }
            if local {
                click(
                    &mut rt,
                    &format!("catalog-track-actions-{index}-trigger/preview_output"),
                );
                assert!(rt.find("file-0").is_some());
                assert!(rt.find("file-1").is_some());
                rt.key(KeyEvent {
                    key: Key::Escape,
                    mods: Mods::default(),
                });
                rt.frame(0.3);
                let (x, y) = rt.find(&format!("catalog-track-actions-{index}-trigger")).unwrap();
                rt.secondary_down(x, y);
                rt.secondary_up(x, y);
                rt.frame(0.3);
                assert!(rt.find("music-menu-youtube").is_none());
                for key in [
                    "music-menu-add-existing",
                    "music-menu-create-playlist",
                    "music-menu-edit-track",
                    "music-menu-reveal",
                    "music-menu-delete-track",
                ] {
                    assert!(rt.find(key).is_some(), "{key}");
                }
                click(&mut rt, "music-menu-create-playlist");
                click(&mut rt, &format!("music-version-{music_id}"));
                assert!(rt.find("music-edit-name").is_some());
                click(&mut rt, "music-edit-name");
                rt.key(KeyEvent {
                    key: Key::Text("Favorites".into()),
                    mods: Mods::default(),
                });
                rt.frame(0.3);
                click(&mut rt, "music-edit-create");
                let added: i64 = connection
                    .query_row(
                        "SELECT pt.track_id FROM playlist_tracks pt JOIN playlists p
                         ON p.id = pt.playlist_id WHERE p.name = 'Favorites'",
                        [],
                        |row| row.get(0),
                    )
                    .unwrap();
                assert_eq!(added, music_id);
                click(&mut rt, &format!("catalog-track-actions-{index}-trigger/rating-stars/star-4"));
                let rating: u8 = connection
                    .query_row("SELECT rating FROM builtin_tracks WHERE id = -2016700", [], |row| row.get(0))
                    .unwrap();
                assert_eq!(rating, 4);
            }
        }
        rt.set_viewport((1080.0, 740.0), 1.0);
        rt.frame(0.3);
        let (_, title_y) = rt.find("back-to-orchestras").unwrap();
        let (_, filter_y) = rt.find("type-trigger").unwrap();
        assert!(filter_y < title_y);
        rt.set_viewport((640.0, 480.0), 1.0);
        rt.frame(0.3);
        assert!(!has_label(&rt, "EXPLORE"));
        let all_results = rt.state.results.len();
        for trigger in ["type-trigger", "rating-filter-trigger"] {
            click(&mut rt, trigger);
            assert!(rt.find("option1").is_some());
            rt.key(KeyEvent {
                key: Key::Escape,
                mods: Mods::default(),
            });
            rt.frame(0.3);
            assert_eq!(rt.state.open_select, None);
        }
        click(&mut rt, "voice-trigger");
        rt.paste("no such singer");
        rt.frame(0.3);
        assert!(rt
            .elements()
            .iter()
            .any(|e| e.text.as_deref() == Some("No results")));
        rt.key(KeyEvent {
            key: Key::Escape,
            mods: Mods::default(),
        });
        rt.frame(0.3);
        assert!(rt.find("voice-content").is_none());
        click(&mut rt, "voice-trigger");
        assert!(rt.find("voice-option-0").is_some());
        rt.key(KeyEvent {
            key: Key::Escape,
            mods: Mods::default(),
        });
        rt.frame(0.3);
        assert!(rt.find("orchestra-filter-trigger").is_none());
        click(&mut rt, "discover-advanced-search");
        assert!(rt.find("type-trigger").is_none());
        let (search_x, _) = rt.find("search").unwrap();
        let (checkbox_x, checkbox_y) = rt.find("discover-instrumentals-filter").unwrap();
        let (advanced_x, advanced_y) = rt.find("discover-advanced-search").unwrap();
        assert!(search_x < checkbox_x && checkbox_x < advanced_x);
        assert!((checkbox_y - advanced_y).abs() <= 1.0);
        click(&mut rt, "discover-instrumentals-filter");
        let instrumentals = rt.state.results.clone();
        assert!((1..all_results).contains(&instrumentals.len()));
        click(&mut rt, "discover-advanced-search");
        click(&mut rt, "reset-filters");
        assert_eq!(rt.state.results.len(), all_results);
        click(&mut rt, "clear-search");
        click(&mut rt, "search");
        rt.paste("bandoneon INSTRUMENTAL");
        rt.frame(0.3);
        assert_eq!(rt.state.results, instrumentals);
        click(&mut rt, "clear-search");
        assert!(rt.state.gallery_active());
        assert!(rt.find("clear-search").is_none());
        click(&mut rt, "discover-instrumentals-filter");
        assert!(!rt.state.gallery_active());
        let db = &rt.state.catalog.as_ref().unwrap().0;
        assert!(rt
            .state
            .results
            .iter()
            .all(|&index| db.tracks[index].is_instrumental()));
        click(&mut rt, "discover-instrumentals-filter");
        assert!(rt.state.gallery_active());
        click(&mut rt, "search");
        rt.paste("bandoneon");
        rt.frame(0.3);

        rt.key(KeyEvent {
            key: Key::Command(','),
            mods: Mods {
                cmd: true,
                ..Mods::default()
            },
        });
        rt.frame(0.3);
        for label in [
            "Language",
            "Preview audio output",
            "Broadcast audio output",
        ] {
            assert!(has_label(&rt, label), "Missing control: {label}");
        }
        let general = rt.find("t-general").unwrap();
        let management = rt.find("t-management").unwrap();
        let appearance = rt.find("t-appearance").unwrap();
        assert!(general.1 < management.1 && management.1 < appearance.1);
        assert_eq!(general.0, management.0);
        click(&mut rt, "t-management");
        for label in ["Music library folder", "Choose a folder", "Scan libraries"] {
            assert!(has_label(&rt, label), "Missing control: {label}");
        }
        let music = tempfile::tempdir().unwrap();
        rt.update(|app, _| {
            app.catalog.as_mut().unwrap().1.set_music_directory(music.path().to_owned()).unwrap();
        });
        rt.frame(0.3);
        assert!(has_label(&rt, "Change folder"));
        rt.update(|_, tx| tx.scroll_into_view("reset-application"));
        rt.frame(0.3);
        assert!(has_label(&rt, "Reset application"));
        rt.update(|_, tx| tx.scroll_into_view("repair-check"));
        rt.frame(0.3);
        assert!(has_label(&rt, "Check files"));
        assert!(!has_label(&rt, "Language"));
        click(&mut rt, "t-general");
        click(&mut rt, "language-trigger");
        click(&mut rt, "option1");
        assert!(has_label(&rt, "Langue"));
        assert_eq!(rt.state.language(), Language::French);
        rt.key(KeyEvent {
            key: Key::Escape,
            mods: Mods::default(),
        });
        rt.frame(0.3);
        assert!(has_label(&rt, "Découverte"));
        assert!(has_label(&rt, "Diffusion"));
        click(&mut rt, "settings");
        click(&mut rt, "language-trigger");
        click(&mut rt, "option2");
        assert!(has_label(&rt, "Idioma"));
        assert_eq!(rt.state.language(), Language::Spanish);

        rt.key(KeyEvent {
            key: Key::Escape,
            mods: Mods::default(),
        });
        rt.frame(0.3);
        assert!(has_label(&rt, "Escuchar"));
        assert!(has_label(&rt, "Descubrir"));

        click(&mut rt, "settings");
        for id in ["youtube", "spotify", "deezer", "apple-music", "custom"] {
            let key = format!("listening-service-{id}");
            rt.update(|_, tx| tx.scroll_into_view(&key));
            rt.frame(0.3);
            click(&mut rt, &key);
        }
        let (_, settings) = rt.state.catalog.as_ref().unwrap();
        assert!(!settings
            .listening_services()
            .any(|service| service == catalog::ListeningService::Custom));
        rt.update(|_, tx| tx.scroll_into_view("custom-listening-url-editor"));
        rt.frame(0.3);
        click(&mut rt, "custom-listening-url/value/input");
        rt.key(KeyEvent {
            key: Key::Text("example.com".into()),
            mods: Mods::default(),
        });
        rt.frame(0.3);
        click(&mut rt, "save-custom-listening-url");
        assert!(has_label(&rt, "Introduce una URL válida que empiece por https:// o http://."));
        click(&mut rt, "custom-listening-url/value/input");
        rt.key(KeyEvent {
            key: Key::Command('a'),
            mods: Mods {
                cmd: true,
                ..Mods::default()
            },
        });
        let custom_url = "https://example.com/search?q=";
        rt.key(KeyEvent {
            key: Key::Text(custom_url.into()),
            mods: Mods::default(),
        });
        rt.frame(0.3);
        click(&mut rt, "save-custom-listening-url");
        rt.key(KeyEvent {
            key: Key::Escape,
            mods: Mods::default(),
        });
        rt.frame(0.3);
        let (db, _) = rt.state.catalog.as_ref().unwrap();
        let remote = db.tracks.iter().position(|track| track.id == -2024095).unwrap();
        assert!(rt.find(&format!("track-{remote}/listen-youtube")).is_none());
        let (spotify_x, _) = rt.find(&format!("track-{remote}/listen-spotify")).unwrap();
        let (deezer_x, _) = rt.find(&format!("track-{remote}/listen-deezer")).unwrap();
        let (apple_x, _) = rt.find(&format!("track-{remote}/listen-apple-music")).unwrap();
        let (custom_x, _) = rt.find(&format!("track-{remote}/listen-custom")).unwrap();
        assert!(spotify_x < deezer_x && deezer_x < apple_x && apple_x < custom_x);

        let (x, y) = rt.find("t-broadcast").unwrap();
        let (destination, _) = rt.find("t-music").unwrap();
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_move(x - 10.0, y);
        rt.frame(1.0 / 60.0);
        rt.pointer_move(destination, y);
        rt.frame(1.0 / 60.0);
        rt.pointer_up(destination, y);
        for _ in 0..40 {
            rt.frame(1.0 / 60.0);
        }
        assert_eq!(rt.state.active_tab, Tab::Broadcast);
        assert!(rt.find("search").is_none());
        let expected_order = [
            Tab::Broadcast,
            Tab::Music,
            Tab::Cortinas,
            Tab::Tandas,
            Tab::Database,
        ];
        assert_eq!(
            rt.state.catalog.as_ref().unwrap().1.tab_order(),
            expected_order
        );
        click(&mut rt, "t-database");
        assert!(has_label(&rt, "Escuchar"));
        assert_eq!(rt.state.query.text, "bandoneon");
        click(&mut rt, "back-to-orchestras");
        assert!(rt.state.gallery_active());
        assert!(rt.find("back-to-orchestras").is_none());
        click(&mut rt, "rating-filter-trigger");
        click(&mut rt, "option5");
        assert!(!rt.state.gallery_active());
        assert_eq!(rt.state.results.len(), 1);
        let db = &rt.state.catalog.as_ref().unwrap().0;
        assert_eq!(db.tracks[rt.state.results[0]].id, -2016700);
        let local = rt.state.results[0];
        let local_row = format!("track-{local}");
        let local_actions = format!("catalog-track-actions-{local}-trigger");
        assert!(rt.find(&format!("{local_actions}/rating-stars")).is_some());
        assert!(rt.find("listen-custom").is_none());
        std::fs::remove_file(audio).unwrap();
        std::fs::remove_file(directory.path().join("Julio De Caro - Quejas de bandoneón.flac"))
            .unwrap();
        click(&mut rt, "t-music");
        click(&mut rt, "t-database");
        finish_discovery_index(&mut rt);
        assert!(rt.find(&local_actions).is_none());
        assert!(rt.find(&format!("{local_row}/rating-summary")).is_none());
        assert!(rt.find(&format!("{local_row}/listen-deezer")).is_some());
        click(&mut rt, "reset-filters");
        assert!(rt.state.gallery_active());
        drop(rt);

        let rt = start();
        assert_eq!(rt.state.language(), Language::Spanish);
        let (_, settings) = rt.state.catalog.as_ref().unwrap();
        assert_eq!(
            settings
                .listening_services()
                .map(|service| service.id())
                .collect::<Vec<_>>(),
            ["spotify", "deezer", "apple-music", "custom"],
        );
        assert_eq!(settings.custom_listening_url().unwrap().as_str(), custom_url);
        assert_eq!(rt.state.active_tab, Tab::Music);
        assert_eq!(
            rt.state.catalog.as_ref().unwrap().1.tab_order(),
            expected_order
        );
        assert!(rt.find("t-broadcast").unwrap().0 < rt.find("t-music").unwrap().0);
    }

    #[test]
    fn animation_preferences_follow_the_host_and_survive_reopening() {
        use crate::motion::Mode;
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("motion.sqlite");
        catalog::seed_user_tracks(&path, &[]).unwrap();
        let app = App::new(catalog::open(&path));
        let mut rt = rune::App::new(spec()).init(move || app)
            .headless_runtime((1050., 800.), rune::Env::default());
        rt.set_system_reduced_motion(true);
        rt.frame(0.);
        assert!(rt.reduced_motion());
        for key in ["settings", "t-appearance", "appearance-animations"] {
            rt.click(key);
            rt.frame(0.35);
        }
        assert_eq!(catalog::open(&path).unwrap().1.animations, Mode::Off);
        assert_eq!(rt.state.kit.motion.control, rune::Spring::NONE);
        rt.click("appearance-animations");
        rt.frame(0.35);
        assert_eq!(catalog::open(&path).unwrap().1.animations, Mode::System);
        assert_ne!(rt.state.kit.motion.control, rune::Spring::NONE);
        assert!(rt.reduced_motion());
        rt.set_system_reduced_motion(false);
        rt.frame(0.35);
        assert!(!rt.reduced_motion());
    }

    #[test]
    fn appearance_applies_persists_and_resets_palettes_independently() {
        use rune::{Key, KeyEvent, Mods};

        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("catalogue.sqlite");
        std::fs::write(&path, include_bytes!("../tandalibredb.sqlite")).unwrap();
        let start = || {
            let path = path.clone();
            let mut rt = rune::App::new(spec())
                .init(move || App::new(catalog::open(&path)))
                .headless_runtime((960.0, 720.0), rune::Env::default());
            rt.frame(0.0);
            rt
        };
        let click = |rt: &mut rune::Runtime<App>, key: &str| {
            let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing control: {key}"));
            rt.pointer_move(x, y);
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.3);
        };
        let enter_hex = |rt: &mut rune::Runtime<App>, value: &str| {
            click(rt, "appearance-hex");
            rt.key(KeyEvent {
                key: Key::Command('a'),
                mods: Mods {
                    cmd: true,
                    ..Mods::default()
                },
            });
            rt.key(KeyEvent {
                key: Key::Text(value.into()),
                mods: Mods::default(),
            });
            rt.frame(0.3);
            click(rt, "appearance-apply-hex");
        };

        let mut rt = start();
        assert!(!rt.state.kit.dark);
        let light_page = rt.state.kit.c.page;
        assert_eq!(light_page, hex("#f69fff").unwrap());
        click(&mut rt, "settings");
        assert!(rt.find("dark-mode").is_none());
        click(&mut rt, "t-appearance");
        let switches = [
            "dark-mode",
            "appearance-show-track-colors",
            "appearance-show-track-numbers",
            "appearance-animations",
        ].map(|key| rt.find(&format!("{key}/control")).unwrap());
        for pair in switches.windows(2) {
            let [(x, y), (next_x, next_y)] = [pair[0], pair[1]];
            assert!((x - next_x).abs() <= 1.0 && next_y > y);
        }
        click(&mut rt, "appearance-background");
        enter_hex(&mut rt, "invalid");
        assert_eq!(rt.state.kit.c.page, light_page);
        enter_hex(&mut rt, "#e9edf2");
        assert_eq!(rt.state.kit.c.page, hex("#e9edf2").unwrap());
        click(&mut rt, "appearance-back");
        click(&mut rt, "appearance-search");
        enter_hex(&mut rt, "#131820");
        let search = rt.state.field_kit(&rt.state.kit, Role::Search);
        assert_eq!(search.c.bg_base, hex("#131820").unwrap());
        assert!(search.c.text_base.luminance() > search.c.bg_base.luminance());
        assert_ne!(rt.state.field_kit(&rt.state.kit, Role::Form).c.bg_base, search.c.bg_base);
        click(&mut rt, "appearance-back");
        click(&mut rt, "appearance-main-titles");
        enter_hex(&mut rt, "#214478");
        click(&mut rt, "appearance-back");
        click(&mut rt, "appearance-tab-titles");
        enter_hex(&mut rt, "#6a2343");
        click(&mut rt, "appearance-back");
        rt.update(|_, tx| tx.scroll_to_bottom_instant("appearance-scroll"));
        rt.frame(0.3);
        click(&mut rt, "appearance-track-vals");
        enter_hex(&mut rt, "#216348");
        assert_eq!(
            rt.state
                .palette()
                .track_background(Role::ValsTrack, rt.state.kit.dark),
            hex("#216348").unwrap()
        );
        click(&mut rt, "appearance-back");
        assert!(rt.find("appearance-cortina").is_none());
        rt.update(|_, tx| tx.scroll_to_bottom_instant("appearance-scroll"));
        rt.frame(0.3);
        click(&mut rt, "appearance-track-other");
        enter_hex(&mut rt, "#497eb2");
        assert_eq!(rt.state.broadcast_colors.cortina, hex("#497eb2").unwrap());
        click(&mut rt, "appearance-back");
        rt.update(|_, tx| tx.scroll_to_instant("appearance-scroll", 0.0, 0.0));
        rt.frame(0.3);
        click(&mut rt, "dark-mode");
        assert!(rt.state.kit.dark);
        assert!(rt.state.palette().color(Role::Search).is_none());
        assert!(rt.state.palette().color(Role::MainTitles).is_none());
        assert!(rt.state.palette().color(Role::TabTitles).is_none());
        assert!(rt.state.palette().color(Role::ValsTrack).is_none());
        let dark_page = rt.state.kit.c.page;
        let dark_accent = rt.state.kit.c.bg_accent;
        click(&mut rt, "appearance-primary");
        click(&mut rt, "square");
        let custom_dark_accent = rt.state.kit.c.bg_accent;
        assert_ne!(custom_dark_accent, dark_accent);
        click(&mut rt, "appearance-back");
        click(&mut rt, "appearance-background");
        enter_hex(&mut rt, "#f6e9e4");
        assert!(rt.state.kit.c.text_base.luminance() < rt.state.kit.c.page.luminance());
        enter_hex(&mut rt, "#222f34");
        assert_eq!(rt.state.kit.c.page, hex("#222f34").unwrap());
        drop(rt);

        let mut rt = start();
        assert!(rt.state.kit.dark);
        assert_eq!(rt.state.kit.c.page, hex("#222f34").unwrap());
        assert_eq!(rt.state.kit.c.bg_accent, custom_dark_accent);
        click(&mut rt, "settings");
        click(&mut rt, "t-appearance");
        click(&mut rt, "appearance-reset");
        assert!(rt.state.kit.dark);
        assert_eq!(rt.state.kit.c.page, dark_page);
        assert_eq!(rt.state.kit.c.bg_accent, dark_accent);
        click(&mut rt, "dark-mode");
        assert!(!rt.state.kit.dark);
        assert_eq!(rt.state.kit.c.page, hex("#e9edf2").unwrap());
        assert_eq!(rt.state.palette().color(Role::Search), hex("#131820"));
        assert_eq!(rt.state.palette().color(Role::MainTitles), hex("#214478"));
        assert_eq!(rt.state.palette().color(Role::TabTitles), hex("#6a2343"));
        assert_eq!(rt.state.palette().color(Role::ValsTrack), hex("#216348"));
        assert_eq!(rt.state.broadcast_colors.cortina, hex("#497eb2").unwrap());
        let elements = rt.elements();
        for (title, color) in [
            ("All tracks", "#214478"),
            ("Tangos", "#6a2343"),
            ("Cortinas", "#6a2343"),
        ] {
            assert!(
                elements.iter().any(|element| {
                    element.text.as_deref() == Some(title)
                        && element
                            .text_color
                            .is_some_and(|ink| rune_kit::Hsv::from_color(ink).hex() == color)
                }),
                "missing colored title: {title}",
            );
        }
        click(&mut rt, "appearance-reset");
        assert_eq!(rt.state.kit.c.page, light_page);
        assert_eq!(rt.state.palette().color(Role::Search), hex("#ffffff"));
        assert_eq!(rt.state.palette().color(Role::MainTitles), hex("#2f2567"));
        assert_eq!(rt.state.palette().color(Role::TabTitles), hex("#2f2567"));
        drop(rt);

        let rt = start();
        assert!(!rt.state.kit.dark);
        assert_eq!(rt.state.kit.c.page, light_page);
    }

    #[test]
    fn compact_track_rows_show_metadata_in_details() {
        use rune::{Env, Key, Mods};

        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("track-rows.sqlite");
        crate::catalog::seed_user_tracks(&path, &[1, 2]).unwrap();
        let (_, mut settings) = catalog::open(&path).unwrap();
        settings
            .set_custom_listening_url(Some("https://example.org/".parse().unwrap()))
            .unwrap();
        for service in [catalog::ListeningService::YouTube, catalog::ListeningService::Spotify, catalog::ListeningService::Custom] {
            settings.set_listening_service(service, true).unwrap();
        }
        settings
            .db
            .execute_batch(
                "BEGIN;
                 UPDATE tracks SET title = 'Tempo example', bpm = 123.5, added_at = '2024-06-03 15:00:00',
                     comments = 'First note' || char(10) || 'Second note' WHERE id IN (1, 2);
                 UPDATE builtin_tracks SET title = 'Tempo example', bpm = 123.5, added_at = '2024-06-03 15:00:00',
                     comments = 'First note' || char(10) || 'Second note' WHERE id = 3;
                  UPDATE tracks SET is_local = 1, is_cortina = (id = 2),
                      playback_speed = 120 WHERE id IN (1, 2);
                  UPDATE tracks SET artist = 'Cortina artist', date = NULL, genre = 'Cortina genre'
                  WHERE id = 2;
                 UPDATE tracks SET display_color = 'turquoise' WHERE id = 1;
                 UPDATE tracks SET display_color = 'raspberry' WHERE id = 2;
                 UPDATE tracks SET rating = 4, file_path = '/example/tempo.wav' WHERE id = 1;
                 INSERT INTO version_notes(path, quality) VALUES ('/example/tempo.wav', 3);
                 INSERT INTO tags(name) VALUES ('Tempo test');
                 INSERT INTO track_tags(track_id, tag_id) VALUES (1, last_insert_rowid());
                 INSERT INTO tandas (id, title, musical_type_id)
                 SELECT 40, 'Example tanda', musical_type_id FROM tracks WHERE id = 1;
                 INSERT INTO tanda_tracks (tanda_id, track_id, position) VALUES (40, 1, 1);
                 INSERT INTO playlist_tracks (playlist_id, track_id, position)
                 SELECT id, 1, 1 FROM playlists WHERE name = 'broadcast' AND is_system;
                 COMMIT;",
            )
            .unwrap();
        let app_path = path.clone();
        let mut rt = rune::App::new(spec())
            .init(move || App::new(catalog::open(&app_path)))
            .headless_runtime((1080.0, 740.0), Env::default());
        rt.frame(0.0);
        let click = |rt: &mut rune::Runtime<App>, key: &str| {
            let (x, y) = rt.find(key).unwrap_or_else(|| panic!("Missing {key}"));
            rt.pointer_move(x, y);
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.3);
        };
        let broadcast_id = rt.state.audio.broadcast.entries[0].id;
        let row_uses_color = |rt: &rune::Runtime<App>, tab, color| {
            let broadcast_row = format!("broadcast-track-{broadcast_id}");
            rt.elements().iter().any(|element| {
                !element.exiting
                    && element.rect[2] > 200.0
                    && element.fill == color
                    && element.path.split('/').any(|part| {
                        if tab == Tab::Broadcast {
                            part == broadcast_row
                        } else {
                            part.starts_with("music-track-") && part.ends_with("-0")
                        }
                    })
            })
        };
        let colored_tabs = [
            (Tab::Music, "turquoise"),
            (Tab::Cortinas, "raspberry"),
            (Tab::Broadcast, "turquoise"),
        ];

        assert!(rt.state.catalog.as_ref().unwrap().1.show_track_colors());

        for tab in Tab::ALL {
            click(&mut rt, &format!("t-{}", tab.id()));
            if let Some((_, id)) = colored_tabs.iter().find(|(target, _)| *target == tab) {
                let color = crate::track_color::TrackColor::from_id(Some(id)).unwrap();
                let expected = if tab == Tab::Music {
                    scheduled_background(color.color())
                } else {
                    color.color()
                };
                assert!(row_uses_color(&rt, tab, expected), "{tab:?}");
            }
            if tab == Tab::Database {
                click(&mut rt, "search");
                rt.key(KeyEvent {
                    key: Key::Text("Tempo example".into()),
                    mods: Mods::default(),
                });
                rt.frame(0.3);
            }
            let elements = rt.elements();
            let text_top = |value: &str| {
                elements
                    .iter()
                    .find(|element| {
                        !element.exiting
                            && element.visible[2] > 0.0
                            && element.visible[3] > 0.0
                            && element
                                .text
                                .as_deref()
                                .is_some_and(|text| text.contains(value))
                    })
                    .unwrap_or_else(|| panic!("Missing {value:?} in {tab:?}"))
                    .rect[1]
            };
            let title = text_top("Tempo example");
            let details = match tab {
                Tab::Database => {
                    let tempo = text_top("124 BPM");
                    assert!(title < tempo && tempo < text_top("First note Second note"));
                    continue;
                }
                Tab::Music => Some("music-library-details-1".to_owned()),
                Tab::Cortinas => Some("music-library-details-2".to_owned()),
                Tab::Broadcast => Some(format!("broadcast-track-details-{broadcast_id}")),
                Tab::Tandas => None,
            };
            let shows_tempo = matches!(tab, Tab::Music | Tab::Cortinas | Tab::Tandas | Tab::Broadcast);
            if shows_tempo {
                let expected = if tab == Tab::Broadcast { "124 BPM" } else { "124 BPM → 148 BPM" };
                assert!(title < text_top(expected));
            }
            if tab == Tab::Cortinas {
                text_top("Cortina artist - Tempo example");
                for value in ["Instrumental", "Unknown date", "Cortina genre", " - Cortina"] {
                    assert!(
                        !elements.iter().any(|element| {
                            !element.exiting
                                && element.path.contains("/music-track-")
                                && element.text.as_deref().is_some_and(|text| text.contains(value))
                        }),
                        "Unexpected {value:?} on a cortina row"
                    );
                }
            }
            for value in ["124 BPM", "2024-06-03", "First note"] {
                if shows_tempo && value == "124 BPM" {
                    continue;
                }
                assert!(
                    !elements.iter().any(|element| {
                        !element.exiting
                            && element.text.as_deref().is_some_and(|text| text.contains(value))
                    }),
                    "{value:?} already visible in {tab:?}"
                );
            }
            let Some(details) = details else {
                assert!(rt.find("tanda-track-details-40-0").is_none());
                let rating = elements
                    .iter()
                    .find(|element| element.text.as_deref() == Some("4"))
                    .unwrap();
                assert!((rating.rect[1] - title).abs() < 6.0);
                assert!(!elements.iter().any(|element| element.text.as_deref() == Some("4/5")));
                continue;
            };
            let (x, y) = rt.find(&details).unwrap();
            rt.pointer_move(x, y);
            rt.frame(0.3);
            let elements = rt.elements();
            let tempo = if tab.is_music_library() {
                "124 BPM → 148 BPM"
            } else {
                "124 BPM"
            };
            for value in [tempo, "2024-06-03", "First note\nSecond note"] {
                assert!(
                    elements.iter().any(|element| {
                        !element.exiting && element.text.as_deref() == Some(value)
                    }),
                    "Missing {value:?} in {tab:?} details"
                );
            }
            let panel_text = |label: &str| {
                elements.iter().find(|element| {
                    !element.exiting && element.path.contains("track-details-panel")
                        && element.text.as_deref() == Some(label)
                })
            };
            assert!(panel_text("Audio file").is_none());
            assert!(panel_text("Sound enhancement").is_none());
            assert!(panel_text("Overall rating").is_some());
            assert!(panel_text("Sound quality").is_some());
            if tab == Tab::Music {
                for label in ["Tags", "Tempo test"] {
                    assert!(panel_text(label).is_some(), "Missing {label}");
                }
            }
            let label = panel_text("Tempo").unwrap().rect;
            let value = panel_text(tempo).unwrap().rect;
            assert!(label[0] + label[2] < value[0] && (label[1] - value[1]).abs() < 4.0);
            let mut y = panel_text("Streaming").unwrap().rect[1];
            assert!(panel_text("First note\nSecond note").unwrap().rect[1] < y);
            for service in ["youtube", "spotify", "custom"] {
                let (_, button_y) = rt.find(&format!("track-details-listen-{service}")).unwrap();
                assert!(button_y > y, "{tab:?}: {service}");
                y = button_y;
            }
            if tab == Tab::Music {
                for (star, expected) in [
                    ("details-overall/star-5", (Some(5), Some(3))),
                    ("details-sound/star-2", (Some(5), Some(2))),
                    ("details-sound/star-2", (Some(5), None)),
                    ("details-overall/star-5", (None, None)),
                    ("details-overall/star-4", (Some(4), None)),
                ] {
                    click(&mut rt, star);
                    let scores = rt.state.catalog.as_ref().unwrap().1.db.query_row(
                        "SELECT t.rating, n.quality FROM tracks t
                         LEFT JOIN version_notes n ON n.path = t.file_path WHERE t.id = 1",
                        [],
                        |row| Ok((row.get::<_, Option<u8>>(0)?, row.get::<_, Option<u8>>(1)?)),
                    ).unwrap();
                    assert_eq!(scores, expected, "{star}");
                }
            }
            let (x, y) = rt.find("track-details-listen-custom").unwrap();
            rt.pointer_move(x, y);
            rt.frame(0.3);
            assert!(rt.find("track-details-panel").is_some());
            rt.pointer_move(0.0, 0.0);
            rt.frame(0.3);
            rt.frame(0.3);
            assert!(rt.find("track-details-panel").is_none());
        }

        for (tab, id) in [(Tab::Music, 1), (Tab::Cortinas, 2)] {
            click(&mut rt, &format!("t-{}", tab.id()));
            click(&mut rt, "music-advanced-search");
            let type_bpm = |rt: &mut rune::Runtime<App>, bound, value: &str| {
                click(rt, bound);
                rt.key(KeyEvent {
                    key: Key::Text(value.into()),
                    mods: Mods::default(),
                });
                rt.frame(0.3);
            };
            let track = format!("music-library-details-{id}");
            assert!(rt.find(&track).is_some());
            type_bpm(&mut rt, "music-bpm-min/value/input", "148");
            assert!(rt.find(&track).is_some());
            type_bpm(&mut rt, "music-bpm-max/value/input", "147");
            assert!(rt.find(&track).is_none());
            click(&mut rt, "music-reset-filters");
            assert!(rt.find(&track).is_some());
            click(&mut rt, "music-advanced-search");
        }

        click(&mut rt, "settings");
        click(&mut rt, "t-appearance");
        click(&mut rt, "appearance-show-track-colors");
        click(&mut rt, "appearance-show-track-numbers");
        click(&mut rt, "audio-settings-dialog/header/close");
        let neutral = rt.state.panel_kit(Role::Cards).c.layer_01;
        for (tab, _) in colored_tabs {
            click(&mut rt, &format!("t-{}", tab.id()));
            let expected = if tab == Tab::Music { scheduled_background(neutral) } else { neutral };
            assert!(row_uses_color(&rt, tab, expected), "{tab:?}");
            if tab == Tab::Music {
                assert!(rt.find("music-track-number").is_none());
            } else if tab == Tab::Cortinas {
                let (x, y) = rt.find("music-track-number").unwrap();
                let (check_x, check_y) = rt.find("music-select-track-0").unwrap();
                assert!(x < check_x && (y - check_y).abs() <= 1.0);
            }
        }
        let (catalog, settings) = catalog::open(&path).unwrap();
        assert!(!settings.show_track_colors());
        assert!(settings.show_track_numbers());
        assert!(catalog.music_tracks.iter().any(|track| {
            track.id == 1 && track.color.is_some_and(|color| color.id == "turquoise")
        }));
    }

    #[test]
    fn combined_search_and_filters_preserve_all_credits() {
        let t = Track {
            id: 1,
            audio: Default::default(),
            start_ms: 0,
            end_ms: None,
            is_local: false,
            is_cortina: false,
            file_path: None,
            version: Default::default(),
            alternate_files:Vec::new(),
            rating: None,
            color: None,
            title: "Sueño & café".into(),
            artist: None,
            primary: "Juan D’ARIENZO".into(),
            primary_orchestra_id: 7,
            orchestra_names: vec!["Juan D’ARIENZO".into()],
            orchestras: vec![7, 8],
            date: "1941-02".into(),
            added_at: None,
            year: Some(1941),
            track_type: "Tango".into(),
            genre: None,
            bpm: None,
            comments: None,
            singers: vec!["Ana".into(), "José".into()],
            instrumental: false,
            tags: Vec::new(),
            search: ["Juan D’ARIENZO", "Sueño & café", "Ana", "José"]
                .map(catalog::key)
                .join(" "),
        };
        let mut f = Filters {
            orchestra: Some(8),
            track_type: Some("Tango".into()),
            years: (1941, 1941),
            voice: Voice::Singer("José".into()),
            ..Default::default()
        };
        let words = ["d'arienzo", "sueno", "jose"].map(catalog::key);
        assert!(f.matches(&t, &words, (1900, 2000)));
        f.voice = Voice::Instrumental;
        assert!(!f.matches(&t, &words, (1900, 2000)));
        use catalog::ListeningService::{AppleMusic, Custom, Deezer, Spotify, YouTube};
        let url = YouTube.search_url(&t, None).unwrap();
        assert_eq!(
            url.query_pairs().next().unwrap().1,
            "Juan D’ARIENZO Sueño & café"
        );
        assert_eq!(
            Spotify.search_url(&t, None).unwrap().as_str(),
            "https://open.spotify.com/search/Juan%20D%E2%80%99ARIENZO%20Sue%C3%B1o%20&%20caf%C3%A9"
        );
        assert_eq!(
            Deezer.search_url(&t, None).unwrap().as_str(),
            "https://www.deezer.com/search/Juan%20D%E2%80%99ARIENZO%20Sue%C3%B1o%20&%20caf%C3%A9"
        );
        assert_eq!(
            AppleMusic.search_url(&t, None).unwrap().as_str(),
            "https://music.apple.com/fr/search?term=Juan%20D%E2%80%99ARIENZO%20Sue%C3%B1o%20%26%20caf%C3%A9"
        );
        let base = catalog::parse_custom_listening_url("https://example.com/search?type=track&q=");
        assert_eq!(
            Custom.search_url(&t, base.as_ref()).unwrap().as_str(),
            "https://example.com/search?type=track&q=Juan%20D%E2%80%99ARIENZO%20Sue%C3%B1o%20%26%20caf%C3%A9"
        );
        assert!(catalog::parse_custom_listening_url("file:///example").is_none());
    }
}
