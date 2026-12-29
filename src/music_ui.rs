pub(crate) mod smart;
#[cfg(target_os = "macos")]
use crate::apple_music;
use crate::{
    audio_ui::{PreviewSource, PreviewTrack, FOLDER_ICON},
    broadcast::QueueTarget,
    catalog::{self, ListeningService, Tab, Track},
    diagnostics,
    i18n::Language,
    library,
    mixxx,
    playlist_import,
    playlists::{
        self, Destination, Edit, Folder, FolderEdit, ImportedPlaylists, Playlist, PlaylistTrack,
        Playlists,
    },
    tandas::{self, Tanda, TandaFilters, TandaForm},
    track_edit::{self, TrackForm},
    traktor,
    ui::{self, App, Filters, TrackFilters, SPOTIFY_ICON, YOUTUBE_ICON},
};
use rune::{
    col, el, icon, row, spacer, text, Cursor, Cx, Drag, El, FileDialogOptions, HasPopup, Icon, Mods,
    Phase, Pick, ScrollSpec, TextEdit, TextStyle, Tx,
};
use rune_kit::{
    popover, ButtonVariant, Checkbox, ControlSize, Dialog, Divider,
    IconButtonVariant, Kit, Menu, MenuItem, Placement, SelectAppearance, TextArea, TextInput,
};
use crate::appearance::{Button, IconButton, Role};
use std::{
    borrow::Cow,
    cmp::Reverse,
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{mpsc, Arc},
    thread,
    time::Duration,
};

pub(crate) const TRACK_SCROLL: &str = "music-tracks-scroll";
const TRACK_DETAILS_PANEL: &str = "track-details-panel";
const TRACK_DETAILS_CLOSE_DELAY: Duration = Duration::from_millis(200);
const DEEZER_ICON: Icon = Icon::svg(
    "tangodb-deezer",
    r#"<svg viewBox="0 0 24 24"><path d="M1 7v3m2.8-6v10m2.8-12v15m2.7-13v16m2.7-12v14m2.7-18v16m2.7-18v15m2.8-13v10m2.8-7v3" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"/></svg>"#,
);
const APPLE_MUSIC_ICON: Icon = Icon::svg(
    "tangodb-apple-music",
    r#"<svg viewBox="0 0 24 24"><path d="M6 1h12a5 5 0 0 1 5 5v12a5 5 0 0 1-5 5H6a5 5 0 0 1-5-5V6a5 5 0 0 1 5-5Zm4 7v7.1a3 2 0 1 0 1.5 1.7v-6.3l5-1.1v4.3a3 2 0 1 0 1.5 1.7V6.2Z" fill="currentColor" fill-rule="evenodd"/></svg>"#,
);
const LINK_ICON: Icon = Icon::svg(
    "tangodb-listening-link",
    r#"<svg viewBox="0 0 24 24"><path d="M10 13a5 5 0 0 0 7.54.54l3-3a5 5 0 0 0-7.07-7.07l-1.72 1.71m2.25 5.82a5 5 0 0 0-7.54-.54l-3 3a5 5 0 0 0 7.07 7.07l1.71-1.71" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/></svg>"#,
);
pub(crate) const INFO_ICON: Icon = Icon::svg(
    "tangodb-track-info",
    r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><circle cx="12" cy="12" r="9"/><path d="M12 11v5m0-8h.01"/></svg>"#,
);
pub(crate) const PLAYLIST_SIDEBAR: &str = "music-playlist-sidebar";
const PLAYLIST_SCROLL: &str = "music-playlists-scroll";
const PLAYLIST_FOLDER_SELECT: &str = "music-edit-folder";
const PLAYLIST_EDIT_WIDTH: f32 = 480.0;
const MUSIC_EDIT_PADDING: f32 = 12.0;
const PLAYLIST_ROW_HEIGHT: f32 = 28.0;
const LIBRARY_ICON: Icon = Icon::svg(
    "tangodb-music-library",
    r#"<svg viewBox="0 0 24 24"><path d="M10 17V5l10-2v12M10 8l10-2" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/><ellipse cx="7" cy="17.5" rx="4" ry="2.5" fill="currentColor"/><ellipse cx="17" cy="15.5" rx="4" ry="2.5" fill="currentColor"/></svg>"#,
);
pub(crate) const MICROPHONE_ICON: Icon = Icon::svg(
    "tangodb-playlist-microphone",
    r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><rect x="9" y="3" width="6" height="11" rx="3"/><path d="M5 11v1a7 7 0 0 0 14 0v-1m-7 8v3m-3 0h6"/></svg>"#,
);
const PLAYLIST_ICON: Icon = Icon::svg(
    "tangodb-playlist",
    r#"<svg viewBox="0 0 24 24"><path d="M4 6h16M4 12h16M4 18h11" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"/></svg>"#,
);
const PLAYLIST_PREVIEW_ICON: Icon = Icon::svg(
    "tangodb-playlist-preview-pointer",
    r#"<svg viewBox="0 0 24 24"><path d="M6 17c-2-1.2-3-3-3-5.3V10a3 3 0 0 1 3-3h14a1.5 1.5 0 0 1 0 3h-7l2 1.5a1.5 1.5 0 0 1-1 2.5 1.5 1.5 0 0 1-.7 2.8 1.5 1.5 0 0 1-1.3 2.2h-1c-1.8 0-3.1-.8-5-2Z" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/></svg>"#,
);
pub(crate) const DUPLICATE_ICON: Icon = Icon::svg(
    "tangodb-duplicate",
    r#"<svg viewBox="0 0 24 24"><path d="M8 6V4a1 1 0 0 1 1-1h11a1 1 0 0 1 1 1v11a1 1 0 0 1-1 1h-2" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"/><rect x="3" y="8" width="13" height="13" rx="1" fill="none" stroke="currentColor" stroke-width="2"/></svg>"#,
);
pub(crate) const ADD_ICON: Icon = Icon::svg(
    "tangodb-add",
    r#"<svg viewBox="0 0 24 24"><path d="M12 5v14M5 12h14" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"/></svg>"#,
);
pub(crate) const IMPORT_ICON: Icon = Icon::svg(
    "tangodb-import",
    r#"<svg viewBox="0 0 24 24"><path d="M12 3v12m-5-5 5 5 5-5M4 16v4h16v-4" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/></svg>"#,
);
const EXPORT_ICON: Icon = Icon::svg(
    "tangodb-export",
    r#"<svg viewBox="0 0 24 24"><path d="M12 15V3m-5 5 5-5 5 5M4 16v4h16v-4" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/></svg>"#,
);
const CORTINA_MARKER_ICON: Icon = Icon::svg(
    "tangodb-cortina-marker",
    r#"<svg viewBox="0 0 24 24"><path d="M5 21V4m0 1c5-4 9 4 14 0v10c-5 4-9-4-14 0" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/></svg>"#,
);
pub(crate) const REMOVE_FROM_LIST_ICON: Icon = Icon::svg(
    "tangodb-remove-from-list",
    r#"<svg viewBox="0 0 24 24"><path d="M4 6h10M4 12h8M4 18h10m2-6h5" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"/></svg>"#,
);
pub(crate) const EDIT_ICON: Icon = Icon::svg(
    "tangodb-edit",
    r#"<svg viewBox="0 0 24 24"><path d="m14 5 5 5M4 20l1-5L16 4a2 2 0 0 1 3 0l1 1a2 2 0 0 1 0 3L9 19Z" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linejoin="round"/></svg>"#,
);
pub(crate) const TRASH_ICON: Icon = Icon::svg(
    "tangodb-trash",
    r#"<svg viewBox="0 0 24 24"><path d="M4 6h16M9 6V3h6v3M6 6l1 15h10l1-15M10 10v7m4-7v7" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/></svg>"#,
);
pub(crate) const STAR_FILLED: Icon = Icon::svg(
    "tangodb-star-filled",
    r#"<svg viewBox="-2 -2 28 28"><path d="m12 2 3 6.3 7 .9-5.2 4.8 1.4 7-6.2-3.4-6.2 3.4 1.4-7L2 9.2l7-.9Z" fill="currentColor" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round"/></svg>"#,
);
const STAR_OUTLINE: Icon = Icon::svg(
    "tangodb-star-outline",
    r#"<svg viewBox="-2 -2 28 28"><path d="m12 2 3 6.3 7 .9-5.2 4.8 1.4 7-6.2-3.4-6.2 3.4 1.4-7L2 9.2l7-.9Z" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round"/></svg>"#,
);

struct PlaylistIcon {
    id: Option<&'static str>,
    glyph: &'static Icon,
    labels: [&'static str; 3],
}

impl PlaylistIcon {
    fn label(&self, lang: Language) -> &'static str {
        let [en, fr, es] = self.labels;
        lang.tr(en, fr, es)
    }
}

macro_rules! playlist_glyph {
    ($id:literal, $path:literal, $labels:expr) => {
        PlaylistIcon {
            id: Some($id),
            glyph: &Icon::svg(
                concat!("tangodb-playlist-", $id),
                concat!(
                    r#"<svg viewBox="0 0 24 24"><path d=""#,
                    $path,
                    r#"" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/></svg>"#,
                ),
            ),
            labels: $labels,
        }
    };
}

const PLAYLIST_ICONS: [PlaylistIcon; 40] = [
    PlaylistIcon {
        id: None,
        glyph: &PLAYLIST_ICON,
        labels: ["Default", "Par défaut", "Predeterminado"],
    },
    PlaylistIcon {
        id: Some("music"),
        glyph: &LIBRARY_ICON,
        labels: ["Music notes", "Notes de musique", "Notas musicales"],
    },
    PlaylistIcon {
        id: Some("record"),
        glyph: &Icon::svg(
            "tangodb-playlist-record",
            r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><circle cx="12" cy="12" r="9"/><circle cx="12" cy="12" r="2"/><path d="M6.5 12a5.5 5.5 0 0 1 5.5-5.5m5.5 5.5a5.5 5.5 0 0 1-5.5 5.5"/></svg>"#,
        ),
        labels: ["Record", "Disque", "Disco"],
    },
    PlaylistIcon {
        id: Some("headphones"),
        glyph: &ui::HEADPHONES_ICON,
        labels: ["Headphones", "Casque", "Auriculares"],
    },
    PlaylistIcon {
        id: Some("microphone"),
        glyph: &MICROPHONE_ICON,
        labels: ["Microphone", "Micro", "Micrófono"],
    },
    PlaylistIcon {
        id: Some("star"),
        glyph: &STAR_OUTLINE,
        labels: ["Star", "Étoile", "Estrella"],
    },
    PlaylistIcon {
        id: Some("heart"),
        glyph: &Icon::svg(
            "tangodb-playlist-heart",
            r#"<svg viewBox="0 0 24 24"><path d="M12 20 4.5 12.5a4.7 4.7 0 0 1 6.7-6.7l.8.8.8-.8a4.7 4.7 0 0 1 6.7 6.7Z" fill="none" stroke="currentColor" stroke-width="2" stroke-linejoin="round"/></svg>"#,
        ),
        labels: ["Heart", "Cœur", "Corazón"],
    },
    PlaylistIcon {
        id: Some("sun"),
        glyph: &Icon::svg(
            "tangodb-playlist-sun",
            r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><circle cx="12" cy="12" r="4"/><path d="M12 2v2m0 16v2M2 12h2m16 0h2M5 5l1.5 1.5m11 11L19 19M5 19l1.5-1.5m11-11L19 5"/></svg>"#,
        ),
        labels: ["Sun", "Soleil", "Sol"],
    },
    PlaylistIcon {
        id: Some("moon"),
        glyph: &Icon::svg(
            "tangodb-playlist-moon",
            r#"<svg viewBox="0 0 24 24"><path d="M20.5 14.5A9 9 0 1 1 9.5 3.5a8 8 0 0 0 11 11Z" fill="none" stroke="currentColor" stroke-width="2" stroke-linejoin="round"/></svg>"#,
        ),
        labels: ["Moon", "Lune", "Luna"],
    },
    PlaylistIcon {
        id: Some("lightning"),
        glyph: &Icon::svg(
            "tangodb-playlist-lightning",
            r#"<svg viewBox="0 0 24 24"><path d="m13 2-8 12h6l-1 8 9-12h-6Z" fill="none" stroke="currentColor" stroke-width="2" stroke-linejoin="round"/></svg>"#,
        ),
        labels: ["Lightning", "Éclair", "Rayo"],
    },
    PlaylistIcon {
        id: Some("flag"),
        glyph: &CORTINA_MARKER_ICON,
        labels: ["Flag", "Drapeau", "Bandera"],
    },
    PlaylistIcon {
        id: Some("clock"),
        glyph: &Icon::svg(
            "tangodb-playlist-clock",
            r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="9"/><path d="M12 7v5l3 2"/></svg>"#,
        ),
        labels: ["Clock", "Horloge", "Reloj"],
    },
    playlist_glyph!(
        "piano",
        "M5 5h14a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V7a2 2 0 0 1 2-2Zm4 0v8m6-8v8M9 16v3m6-3v3",
        ["Piano", "Piano", "Piano"]
    ),
    playlist_glyph!(
        "guitar",
        "m13 8 5-5 3 3-5 5c1 2 0 4-2 4-1.6 0-1.8 1.8-2 2.5a4.8 4.8 0 1 1-5.7-5.7c.8-.2 2.5-.4 2.5-2C9 8 11 7 13 8Zm-1.1 5.5a1.4 1.4 0 1 1-2.8 0 1.4 1.4 0 0 1 2.8 0Z",
        ["Guitar", "Guitare", "Guitarra"]
    ),
    playlist_glyph!(
        "violin",
        "m12 9 5-5m0-2 2 2-1 1m-6 4c-2-2-5 0-4 3l-1 1c-3-1-5 3-3 5s6 0 5-3l1-1c3 1 5-2 3-4L7 16m3 5L22 9",
        ["Violin", "Violon", "Violín"]
    ),
    playlist_glyph!(
        "bandoneon",
        "M3 5h4v13H3Zm14-1h4v16h-4ZM7 6l10-1M7 17l10 2M10.5 6v11.5m3-12V18M5 10h.01M5 14h.01M19 9h.01M19 12h.01M19 15h.01",
        ["Bandoneon", "Bandonéon", "Bandoneón"]
    ),
    playlist_glyph!(
        "drum",
        "M21 10c0 1.7-4 3-9 3s-9-1.3-9-3 4-3 9-3 9 1.3 9 3ZM3 10v7c0 4 18 4 18 0v-7M6 4l5 4m7-5-4 5m-8 5 3 6 3-5 3 5 3-6",
        ["Drum", "Tambour", "Tambor"]
    ),
    playlist_glyph!(
        "trumpet",
        "M3 8v3m0-1h11l6-4v9l-6-4M7 11v3a3 3 0 0 0 3 3h3a2 2 0 0 0 0-4h-3m0-3V6m3 4V6",
        ["Trumpet", "Trompette", "Trompeta"]
    ),
    playlist_glyph!(
        "saxophone",
        "m10 3 5 1a3 3 0 0 1 2 3l-1 4-2 6a5.5 5.5 0 0 1-10.5-3l1.5-4 4 1.5-1.5 4a1.4 1.4 0 1 0 2.7.9L13 7l-4-1m6 5 2 .6m-3 2 2 .6",
        ["Saxophone", "Saxophone", "Saxofón"]
    ),
    playlist_glyph!(
        "speaker",
        "M7 3h10a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2Zm8.5 12a3.5 3.5 0 1 1-7 0 3.5 3.5 0 0 1 7 0ZM12 7h.01",
        ["Speaker", "Enceinte", "Altavoz"]
    ),
    playlist_glyph!(
        "cassette",
        "M5 5h14a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V7a2 2 0 0 1 2-2Zm3.5 3h7a2.5 2.5 0 0 1 0 5h-7a2.5 2.5 0 0 1 0-5ZM6 19l2-3h8l2 3",
        ["Cassette", "Cassette", "Casete"]
    ),
    playlist_glyph!(
        "radio",
        "M5 8h14a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-8a2 2 0 0 1 2-2Zm6.5 6a2.5 2.5 0 1 1-5 0 2.5 2.5 0 0 1 5 0ZM6 8l11-5m-3 10h4m-4 3h4",
        ["Radio", "Radio", "Radio"]
    ),
    playlist_glyph!(
        "waveform",
        "M3 10v4m4-7v10m5-14v18m5-14v10m4-7v4",
        ["Waveform", "Forme d’onde", "Forma de onda"]
    ),
    playlist_glyph!(
        "metronome",
        "M9 4h6l4 16H5L9 4Zm3 12 8-11m-5 7 2 1.5",
        ["Metronome", "Métronome", "Metrónomo"]
    ),
    playlist_glyph!(
        "cocktail",
        "M3 5h18l-9 10L3 5Zm9 10v5m-4 0h8M6 8h12",
        ["Cocktail", "Cocktail", "Cóctel"]
    ),
    playlist_glyph!(
        "coffee",
        "M4 9h12v5a4 4 0 0 1-4 4H8a4 4 0 0 1-4-4V9Zm12 1h2a2 2 0 0 1 0 4h-2M3 21h15M8 3v3m4-3v3",
        ["Coffee", "Café", "Café"]
    ),
    playlist_glyph!(
        "wine",
        "M8 3h8l1 7a5 5 0 1 1-10 0l1-7Zm4 12v6m-4 0h8M7.5 8h9",
        ["Wine glass", "Verre à vin", "Copa de vino"]
    ),
    playlist_glyph!(
        "disco-ball",
        "M19 14a7 7 0 1 1-14 0 7 7 0 0 1 14 0Zm-4 0a3 7 0 1 1-6 0 3 7 0 0 1 6 0ZM5 14h14M12 3v4M3 7l2 1m16-1-2 1",
        ["Disco ball", "Boule à facettes", "Bola de espejos"]
    ),
    playlist_glyph!(
        "candle",
        "M9 21V12h6v9m-9 0h12M12 3c1 2 3 3 3 5a3 3 0 0 1-6 0c0-2 2-3 3-5Z",
        ["Candle", "Bougie", "Vela"]
    ),
    playlist_glyph!(
        "rose",
        "M12 21V11m0 8c-1-3-3-4-6-4 0 3 2 5 6 5m0-2c1-3 3-4 6-4 0 3-2 5-6 5m0-8c-3 0-5-2-5-5V4c2 0 3 1 5 3 2-2 3-3 5-3v2c0 3-2 5-5 5Z",
        ["Rose", "Rose", "Rosa"]
    ),
    playlist_glyph!(
        "sparkles",
        "m10 5 2 5 5 2-5 2-2 5-2-5-5-2 5-2Zm8-3v6m-3-3h6m-2 11v5m-2.5-2.5h5",
        ["Sparkles", "Étincelles", "Destellos"]
    ),
    playlist_glyph!(
        "flame",
        "M12 2c1 5 7 7 7 13a7 7 0 0 1-14 0c0-3 2-6 4-7 0 2 1 3 2 3 1-2 2-5 1-9Zm0 11c-2 2-3 3-3 5a3 3 0 0 0 6 0c0-1.5-1-3-3-5Z",
        ["Flame", "Flamme", "Llama"]
    ),
    playlist_glyph!(
        "snowflake",
        "M12 2v20M3.3 7l17.4 10M3.3 17 20.7 7M9 4l3 3 3-3m-6 16 3-3 3 3M5 4l1 4-4 1m17 11-1-4 4-1M2 15l4 1-1 4M22 9l-4-1 1-4",
        ["Snowflake", "Flocon", "Copo de nieve"]
    ),
    playlist_glyph!(
        "cloud",
        "M6 18a4 4 0 0 1-.2-8A6 6 0 0 1 17 8.5a4.8 4.8 0 0 1 1 9.5Z",
        ["Cloud", "Nuage", "Nube"]
    ),
    playlist_glyph!(
        "umbrella",
        "M3 12a9 9 0 0 1 18 0H3Zm9 0v7a2 2 0 0 0 4 0M12 3V2",
        ["Umbrella", "Parapluie", "Paraguas"]
    ),
    playlist_glyph!(
        "mountain",
        "m2 19 8-14 5 9 2-4 5 9H2Zm5-9 3 2 3-2",
        ["Mountain", "Montagne", "Montaña"]
    ),
    playlist_glyph!(
        "globe",
        "M21 12a9 9 0 1 1-18 0 9 9 0 0 1 18 0Zm-5 0a4 9 0 1 1-8 0 4 9 0 0 1 8 0ZM3 12h18",
        ["Globe", "Globe", "Globo terráqueo"]
    ),
    playlist_glyph!(
        "pin",
        "M19 10c0 5-7 11-7 11S5 15 5 10a7 7 0 0 1 14 0Zm-4.5 0a2.5 2.5 0 1 1-5 0 2.5 2.5 0 0 1 5 0Z",
        ["Map pin", "Repère", "Marcador de mapa"]
    ),
    playlist_glyph!(
        "calendar",
        "M5 5h14a2 2 0 0 1 2 2v12a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V7a2 2 0 0 1 2-2Zm2-2v4m10-4v4M3 10h18m-13 5h.01m4 0h.01m4 0h.01",
        ["Calendar", "Calendrier", "Calendario"]
    ),
    playlist_glyph!(
        "bookmark",
        "M6 4h12v16l-6-4-6 4V4Z",
        ["Bookmark", "Marque-page", "Marcador"]
    ),
];

fn playlist_icon(id: Option<&str>) -> &'static PlaylistIcon {
    PLAYLIST_ICONS
        .iter()
        .find(|option| option.id == id)
        .unwrap_or(&PLAYLIST_ICONS[0])
}

#[derive(Default)]
pub(crate) struct MusicUi {
    pub(crate) smart: smart::State,
    pub(crate) versions:crate::versions::panel::State,
    searches: [LibrarySearch; 2],
    library_tab: Tab,
    pub revision: u64,
    pub track_form: Option<TrackForm>,
    pub(crate) bulk_track_form: Option<track_edit::bulk::BulkForm>,
    playlists: Playlists,
    add_playlist_query: TextEdit,
    dialog_tracks: Option<Vec<i64>>,
    add_playlist_expanded_folders: HashSet<i64>,
    import_skipped: HashMap<i64, usize>,
    import_dialog: Option<ImportDialog>,
    pending_import: Option<PendingImport>,
    name: TextEdit,
    description: TextEdit,
    playlist_icon: Option<String>,
    playlist_folder: Option<FolderChoice>,
    playlist_folder_name: TextEdit,
    dialog: Option<MusicDialog>,
    confirmation: Option<Deletion>,
    pub(crate) tanda_form: Option<TandaForm>,
    pub(crate) tanda_create_menu: bool,
    pub(crate) tanda_generation: Option<tandas::GenerationForm>,
    pub(crate) add_to_tanda: Option<tandas::TandaPicker>,
    pub(crate) tandas: Vec<Tanda>,
    pub(crate) tanda_folders: tandas::folders::State,
    pub(crate) tanda_filters: TandaFilters,
    pub(crate) tanda_selection: std::cell::RefCell<HashSet<(i64, i64)>>,
    tanda_results: std::cell::RefCell<Vec<MusicResult>>,
    pub(crate) tanda_columns: Option<usize>,
    pub(crate) expanded_tanda_details: HashSet<i64>,
    pub(crate) tanda_viewport: ui::DragViewport,
    pub(crate) tanda_drag: Option<tandas::CardTrackDrag>,
    pub(crate) tanda_deletion: Option<tandas::CardDeletion>,
    pub(crate) tanda_track_removal: Option<tandas::CardTrackRemoval>,
    track_menu: Option<TrackMenu>,
    track_details: Option<TrackDetails>,
    track_versions: Option<(TrackManagement, Vec<i64>)>,
    drag: Option<PlaylistDrag>,
    viewport: ui::DragViewport,
    track_drag: Option<TrackDrag>,
    pub(crate) file_drop: Option<crate::track_import::FileDrop>,
    track_viewport: ui::DragViewport,
    expanded_folders: HashSet<i64>,
    folder_create_menu: Option<i64>,
    playlist_create_menu: bool,
    active: Option<i64>,
    scope: Option<Vec<MusicResult>>,
    number_width: f32,
    last: Option<Filters>,
    results: Vec<MusicResult>,
    selected: HashSet<(i64, Option<i64>)>,
    selection_anchor: Option<(i64, Option<i64>)>,
    selection_range: Option<SelectionRange>,
    selection_menu: bool,
    preview: Option<(PreviewTrack, PathBuf)>,
    preview_music_id: Option<i64>,
}

#[derive(Default)]
pub(crate) struct LibrarySearch {
    pub(crate) query: TextEdit,
    pub(crate) filters: TrackFilters,
    pub(crate) advanced: bool,
    playlist_query: TextEdit,
    sort: Option<TrackSort>,
    scope: LibraryScope,
}

#[derive(Clone, Copy, Default)]
struct LibraryScope {
    playlist: Option<i64>,
}

fn search_index(tab: Tab) -> usize {
    usize::from(tab == Tab::Cortinas)
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum TrackSort {
    Usual,
    #[default]
    RecentAdditions,
    EarliestAdditions,
    RecordingDate,
    Bpm,
    Singer,
}

impl TrackSort {
    const OPTIONS: [Self; 6] = [
        Self::Usual,
        Self::RecentAdditions,
        Self::EarliestAdditions,
        Self::RecordingDate,
        Self::Bpm,
        Self::Singer,
    ];

    fn label(self, lang: Language) -> &'static str {
        match self {
            Self::Usual => lang.tr("Usual order", "Ordre habituel", "Orden habitual"),
            Self::RecentAdditions => {
                lang.tr("Recent additions", "Ajouts récents", "Añadidos recientes")
            }
            Self::EarliestAdditions => lang.tr(
                "Earliest additions",
                "Ajouts les plus anciens",
                "Añadidos más antiguos",
            ),
            Self::RecordingDate => lang.tr(
                "Recording date",
                "Date d’enregistrement",
                "Fecha de grabación",
            ),
            Self::Bpm => lang.tr("BPM (ascending)", "BPM croissant", "BPM ascendente"),
            Self::Singer => lang.tr(
                "Singer / instrumental",
                "Chanteur / instrumental",
                "Cantante / instrumental",
            ),
        }
    }
}

#[derive(Clone, Copy)]
struct MusicResult {
    number: usize,
    index: usize,
    track: i64,
    entry: Option<PlaylistTrack>,
}

impl MusicResult {
    fn key(self) -> (i64, Option<i64>) {
        (self.track, self.entry.map(|entry| entry.id))
    }
}

#[derive(Clone, Copy, PartialEq)]
enum TrackMenu {
    Catalog(usize),
    Music { index: usize, row: usize },
    Tanda { tanda: i64, row: usize, track: i64 },
    Broadcast(i64),
    Preview,
}

struct TrackDetails {
    anchor: String,
    track: i64,
    pinned: bool,
    close_at: Option<f64>,
}

#[derive(Clone, Copy)]
enum TrackManagement {
    AppendToTanda,
    Add,
    CreatePlaylist,
    Edit,
    Reveal,
    Delete,
}

#[derive(Clone)]
enum Deletion {
    Playlist(i64),
    Folder(i64),
    Tracks(Vec<(i64, PathBuf)>, Vec<String>),
}

#[derive(Clone, Copy)]
enum MusicDialog {
    NewPlaylist {
        track: Option<i64>,
        folder: Option<i64>,
    },
    SaveBroadcast,
    EditPlaylist(i64),
    NewFolder(Option<i64>),
    EditFolder(i64),
    AddTrack(i64),
    AddSelection,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FolderChoice {
    Root,
    Existing(i64),
    Create,
}

enum ImportDialog {
    Source,
    MissingFiles(Vec<String>),
    Playlists {
        source: PlaylistSource,
        selected: HashSet<String>,
        query: TextEdit,
        cortinas_only: bool,
    },
}

enum PlaylistSource {
    Mixxx(mixxx::Source),
    VirtualDj(Vec<playlist_import::VirtualDjPlaylist>),
    Traktor(Arc<traktor::Source>),
    #[cfg(target_os = "macos")]
    AppleMusic(Vec<apple_music::Playlist>),
}

impl PlaylistSource {
    fn choices(&self) -> Vec<(String, &str)> {
        match self {
            Self::Mixxx(source) => source
                .playlists
                .iter()
                .map(|playlist| (playlist.id.to_string(), playlist.name.as_str()))
                .collect(),
            Self::VirtualDj(playlists) => playlists
                .iter()
                .enumerate()
                .map(|(index, playlist)| (index.to_string(), playlist.label.as_str()))
                .collect(),
            Self::Traktor(source) => source
                .playlists
                .iter()
                .enumerate()
                .map(|(index, playlist)| (index.to_string(), playlist.label.as_str()))
                .collect(),
            #[cfg(target_os = "macos")]
            Self::AppleMusic(playlists) => playlists
                .iter()
                .map(|playlist| (playlist.id.clone(), playlist.name.as_str()))
                .collect(),
        }
    }
}

#[derive(Clone, Copy)]
enum ImportOrigin {
    Files,
    Mixxx,
    VirtualDj,
    Traktor,
    #[cfg(target_os = "macos")]
    AppleMusic,
}

struct PendingImport {
    receiver: mpsc::Receiver<anyhow::Result<ImportResult>>,
    cortinas_only: bool,
    origin: ImportOrigin,
    progress: &'static str,
}

enum ImportResult {
    Tracks {
        imports: Vec<playlist_import::Import>,
        audio: HashMap<String, playlists::ImportAudio>,
    },
    Playlists(PlaylistSource),
}

#[derive(Clone, Copy)]
enum DropZone {
    Group(Option<i64>),
    Playlist { id: i64, folder: Option<i64> },
}

struct PlaylistDrag {
    playlist: i64,
    from: Option<i64>,
    target: Option<Destination>,
}

struct TrackDrag {
    preview_at: Option<[f32; 2]>,
    broadcast: BroadcastDrag,
    tandas_hover: TabHover,
    tanda_target: Option<tandas::CardTrackTarget>,
    tracks: Vec<MusicResult>,
    source: MusicResult,
    ids: HashSet<i64>,
    target: Option<(i64, bool)>, // (entry, insert after)
    playlist_target: Option<(i64, Option<i64>)>, // (playlist, folder)
}

#[derive(Default)]
pub(crate) struct BroadcastDrag {
    hover: TabHover,
    pub(crate) insertion: Option<QueueTarget>,
}

impl BroadcastDrag {
    pub(crate) fn update(&mut self, over_tab: bool, switched: bool, tx: &mut Tx) {
        self.hover.update(over_tab && !switched, tx);
        if over_tab {
            self.insertion = None;
        }
    }

    pub(crate) fn ready(&mut self, now: f64, tx: &mut Tx) -> bool {
        self.hover.ready(now, tx)
    }
}

#[derive(Default)]
struct TabHover {
    switch_at: Option<f64>,
}

impl TabHover {
    fn update(&mut self, hovering: bool, tx: &mut Tx) {
        if !hovering {
            self.switch_at = None;
        } else if self.switch_at.is_none() {
            let delay = Duration::from_millis(300);
            self.switch_at = Some(tx.clock() + delay.as_secs_f64());
            tx.wake_after(delay);
        }
    }

    pub(crate) fn ready(&mut self, now: f64, tx: &mut Tx) -> bool {
        let Some(deadline) = self.switch_at else { return false };
        if now < deadline {
            tx.wake_after(Duration::from_secs_f64(deadline - now));
            return false;
        }
        self.switch_at = None;
        true
    }
}

pub(crate) fn poll_drag(app: &mut App, now: f64, tx: &mut Tx) {
    if let Some(drag) = &mut app.music.track_drag {
        let tab = if drag.broadcast.ready(now, tx) {
            Tab::Broadcast
        } else if drag.tandas_hover.ready(now, tx) {
            Tab::Tandas
        } else {
            return;
        };
        let source = app.music.track_drag.take();
        app.select_tab(tab);
        app.music.track_drag = source;
    } else {
        tandas::folders::poll_drag(app, now, tx);
    }
}

impl MusicUi {
    pub(crate) fn tanda_insertion(&self) -> Option<&tandas::CardTrackTarget> {
        self.track_drag.as_ref()?.tanda_target.as_ref()
    }

    pub(crate) fn dragged_track_ids(&self) -> impl Iterator<Item = i64> + '_ {
        self.track_drag.iter().flat_map(|drag| drag.tracks.iter().map(|r| r.track))
    }

    pub(crate) fn set_tanda_target(&mut self, target: Option<tandas::CardTrackTarget>, dropping: bool) {
        if dropping {
            self.track_drag = None;
            self.revision += 1;
        } else if let Some(drag) = &mut self.track_drag {
            drag.tanda_target = target;
        }
    }

    pub(crate) fn dragging_tracks(&self) -> bool {
        self.track_drag.as_ref().is_some_and(|drag| drag.preview_at.is_some())
    }

    pub(crate) fn broadcast_insertion(&self) -> Option<QueueTarget> {
        self.track_drag.as_ref().and_then(|drag| drag.broadcast.insertion)
            .or_else(|| self.tanda_folders.insertion())
    }

    pub(crate) fn library_tab(&self) -> Tab {
        self.library_tab
    }

    pub(crate) fn playlists(&self) -> impl Iterator<Item = &Playlist> {
        self.playlists.items.iter()
    }

    fn track_details_for(&mut self, anchor: &str) -> Option<&mut TrackDetails> {
        self.track_details
            .as_mut()
            .filter(|details| details.anchor == anchor)
    }

    pub(crate) fn poll_track_details(&mut self, now: f64, tx: &mut Tx) -> bool {
        let Some(close_at) = self.track_details.as_ref().and_then(|details| details.close_at)
        else {
            return false;
        };
        if now < close_at {
            tx.wake_after(Duration::from_secs_f64(close_at - now));
            return false;
        }
        self.track_details = None;
        self.revision += 1;
        true
    }

    pub(crate) fn reset_library(&mut self) {
        *self = Self {
            revision: self.revision + 1,
            ..Self::default()
        };
    }

    pub fn invalidate(&mut self) {
        self.last = None;
        self.invalidate_track_scope();
    }

    pub(crate) fn invalidate_track_scope(&mut self) {
        self.scope = None;
        self.track_menu = None;
        self.track_details = None;
        self.selection_menu = false;
        self.track_drag = None;
    }

    pub(crate) fn tanda_membership_changed(&mut self) {
        if self.library_tab == Tab::Music && self.active.is_none() {
            self.scope = None;
        }
    }

    pub(crate) fn karaoke_versions_changed(&mut self) {
        if self.library_tab == Tab::Music {
            self.scope = None;
        }
    }

    pub fn close_dialog(&mut self) {
        self.smart.close();
        self.dialog_tracks = None;
        self.dialog = None;
        self.folder_create_menu = None;
        self.playlist_create_menu = false;
        self.add_playlist_query.clear();
        self.add_playlist_expanded_folders.clear();
        self.import_dialog = None;
        self.confirmation = None;
        self.tanda_form = None;
        self.tanda_create_menu = false;
        self.tanda_generation = None;
        self.tanda_deletion = None;
        self.tanda_folders.close_overlays();
        self.add_to_tanda = None;
        self.selection_menu = false;
        self.track_form = None;
        self.bulk_track_form = None;
        self.track_menu = None;
        self.track_details = None;
        self.track_versions = None;
        self.drag = None;
        self.track_drag = None;
    }

    pub fn close_catalog_menu(&mut self) {
        if matches!(self.track_menu, Some(TrackMenu::Catalog(_))) {
            self.track_menu = None;
        }
    }

    pub(crate) fn close_preview_menu(&mut self) {
        if self.track_menu == Some(TrackMenu::Preview) {
            self.track_menu = None;
        }
    }

    pub(crate) fn sync_preview(
        &mut self,
        preview: Option<(PreviewTrack, &Path)>,
        db: &catalog::Catalog,
    ) -> bool {
        let previous = self.preview.as_ref().map(|(track, path)| (*track, path.as_path()));
        if previous == preview {
            return false;
        }
        self.preview = preview.map(|(track, path)| (track, path.to_owned()));
        self.preview_music_id = preview
            .and_then(|(track, path)| preview_music_track(db, track, path))
            .map(|track| track.id);
        self.close_preview_menu();
        self.revision += 1;
        true
    }

    pub(crate) fn is_previewing(&self, track: &Track, playlist_entry: Option<(i64, i64)>) -> bool {
        let Some((preview, path)) = &self.preview else {
            return false;
        };
        let same_track = track.id==preview.id || track
            .file_path
            .as_deref()
            .map_or(track.id == preview.id, |file| file == path.as_path())
            || track.version.copy.as_deref() == Some(path);
        same_track
            && match (preview.playlist_entry, playlist_entry) {
                (Some((source, entry)), Some((playlist, row))) if source == playlist => entry == row,
                _ => true,
            }
    }

    pub(crate) fn playlist_entry(&self, row: usize) -> Option<(i64, i64)> {
        Some((self.active?, self.results.get(row)?.entry?.id))
    }

    pub(crate) fn playlist_preview_tracks(
        &self,
        playlist: i64,
    ) -> impl Iterator<Item = PreviewTrack> + '_ {
        self.scope
            .as_deref()
            .filter(|_| self.active == Some(playlist))
            .into_iter()
            .flatten()
            .filter_map(|result| result.entry)
            .map(move |entry| PreviewTrack {
                id: entry.track,
                playlist_entry: Some((playlist, entry.id)),
                as_cortina: false,
            })
    }

    pub(crate) fn playlist_track_order(&self, playlist: i64, entry: i64) -> Option<(Vec<i64>, usize)> {
        if self.active != Some(playlist) {
            return None;
        }
        let row = self.results.iter().position(|result| {
            result.entry.is_some_and(|item| item.id == entry)
        })?;
        Some((self.results.iter().map(|result| result.track).collect(), row))
    }

    pub fn rating_changed(&mut self) {
        // Reapply the current filters without treating them as a new search.
        self.invalidate_track_scope();
        self.revision += 1;
    }

    pub(crate) fn new_playlist(&mut self) {
        self.open_creation(MusicDialog::NewPlaylist { track: None, folder: None });
    }

    fn open_creation(&mut self, dialog: MusicDialog) {
        self.dialog_tracks = None;
        self.folder_create_menu = None;
        self.playlist_create_menu = false;
        self.name.clear();
        self.description.clear();
        self.playlist_icon = None;
        self.dialog = Some(dialog);
    }

    fn open_add_dialog(&mut self, dialog: MusicDialog) {
        self.dialog_tracks = None;
        self.add_playlist_query.focused = true;
        self.add_playlist_expanded_folders
            .clone_from(&self.expanded_folders);
        self.dialog = Some(dialog);
    }

    fn open_edit(&mut self, id: i64) {
        if let Some(playlist) = self.playlists.items.iter().find(|p| p.id == id) {
            self.name = TextEdit::new(&playlist.name);
            self.description = TextEdit::new(playlist.description.as_deref().unwrap_or(""));
            self.playlist_icon.clone_from(&playlist.icon);
            self.playlist_folder = None;
            self.playlist_folder_name.clear();
            self.dialog = Some(MusicDialog::EditPlaylist(id));
        }
    }

    fn drop_target(&self) -> Option<Destination> {
        self.drag.as_ref().and_then(|drag| drag.target)
    }

    fn active_playlist(&self) -> Option<&Playlist> {
        self.playlists
            .items
            .iter()
            .find(|p| Some(p.id) == self.active)
    }

    fn playlists_for(&self, cortinas: bool) -> impl Iterator<Item = &Playlist> {
        self.playlists.items.iter().filter(move |p| p.is_cortina == cortinas)
    }

    pub(crate) fn select(&mut self, playlist: Option<i64>) {
        let smart = self.smart.clear(self.library_tab);
        if self.versions.filter.take().is_some() || smart || self.active != playlist {
            self.active = playlist;
            self.clear_selection();
            self.invalidate();
        }
    }

    fn switch_library_tab(&mut self, tab: Tab) {
        if !tab.is_music_library() || self.library_tab == tab {
            return;
        }
        self.search_mut(self.library_tab).scope = LibraryScope {
            playlist: self.active,
        };
        let scope = self.search(tab).scope;
        self.library_tab = tab;
        self.versions.filter=None;
        self.active = scope.playlist;
        self.clear_selection();
        self.invalidate();
    }

    fn selection(&self) -> impl Iterator<Item = MusicResult> + '_ {
        self.results.iter().copied().filter(|result| self.selected.contains(&result.key()))
    }

    pub(crate) fn selected_ids(&self) -> Vec<i64> {
        self.selection().map(|r| r.track).collect()
    }

    pub(crate) fn selected_entry(&self) -> Option<(i64, i64)> {
        Some((self.active?, self.selection().next()?.entry?.id))
    }

    pub(crate) fn show_result(&mut self, tab: Tab, title: &str) {
        self.select(None);
        self.clear_selection();
        let search = self.search_mut(tab);
        search.filters.reset(None);
        search.query = TextEdit::new(title);
        self.invalidate();
    }

    pub(crate) fn select_all_tracks(&mut self) {
        self.clear_selection();
        self.selected.extend(self.results.iter().map(|r| r.key()));
    }

    pub(crate) fn choose_playlist(&mut self, track: Option<i64>) {
        self.open_add_dialog(track.map_or(MusicDialog::AddSelection, MusicDialog::AddTrack));
    }

    pub(crate) fn choose_palette_playlist(&mut self, tracks: Vec<i64>) {
        self.choose_playlist(None);
        self.dialog_tracks = Some(tracks);
    }

    pub(crate) fn search(&self, tab: Tab) -> &LibrarySearch {
        &self.searches[search_index(tab)]
    }

    pub(crate) fn search_mut(&mut self, tab: Tab) -> &mut LibrarySearch {
        &mut self.searches[search_index(tab)]
    }

    fn track_sort(&self, tab: Tab) -> TrackSort {
        if self.smart.saved(tab).is_some() { return TrackSort::Usual; }
        self.search(tab).sort.unwrap_or(if self.active.is_some() {
            TrackSort::Usual
        } else {
            TrackSort::default()
        })
    }

    fn can_reorder_tracks(&self, tab: Tab) -> bool {
        self.track_sort(tab) == TrackSort::Usual && self.active.is_some() && self.results.len() > 1
    }

    fn set_track_sort(&mut self, tab: Tab, sort: TrackSort) {
        let changed = self.track_sort(tab) != sort;
        self.search_mut(tab).sort = Some(sort);
        if changed {
            self.last = None;
            self.track_drag = None;
        }
    }

    pub(crate) fn tour_selection(&self) -> TourSelection {
        TourSelection {
            tab: self.library_tab,
            selected: self.selected.clone(),
            anchor: self.selection_anchor,
        }
    }

    pub(crate) fn restore_tour_selection(&mut self, saved: TourSelection) {
        self.selection_range = None;
        self.switch_library_tab(saved.tab);
        self.selected = saved.selected;
        self.selection_anchor = saved.anchor;
        self.revision += 1;
    }

    pub(crate) fn clear_selection(&mut self) {
        self.clear_tanda_selection();
        self.selection_range = None;
        self.selected.clear();
        self.selection_anchor = None;
        self.revision += 1;
    }

    pub(crate) fn clear_tanda_selection(&mut self) {
        self.tanda_selection.get_mut().clear();
        self.tanda_results.get_mut().clear();
        self.selection_menu = false;
    }

    fn select_track(&mut self, row: usize, mods: Mods, checkbox: bool) {
        let Some(result) = self.results.get(row) else { return };
        let key = result.key();
        let anchor = self.selection_anchor
            .filter(|_| mods.shift)
            .and_then(|anchor| self.results.iter().position(|result| result.key() == anchor));

        if let Some(anchor) = anchor {
            self.selection_range = Some(SelectionRange { anchor, end: row, base: HashSet::new() });
            self.selected.clear();
            self.selected.extend(
                self.results[anchor.min(row)..=anchor.max(row)].iter().map(|result| result.key()),
            );
        } else {
            if !mods.shift && (mods.cmd || checkbox) {
                if !self.selected.remove(&key) {
                    self.selected.insert(key);
                }
            } else {
                self.selected.clear();
                self.selected.insert(key);
            }
            self.selection_anchor = Some(key);
            self.selection_range = None;
        }
        self.selection_menu = false;
        self.revision += 1;
    }

    pub(crate) fn navigate_tracks(&mut self, down: bool, tx: &mut Tx) -> bool {
        if self.results.is_empty() {
            return false;
        }
        let current = self.selection_range.as_ref().map(|range| range.end).or_else(|| {
            let key = self.selection_anchor.filter(|key| self.selected.contains(key))?;
            self.results.iter().position(|row| row.key() == key)
        });
        let last = self.results.len() - 1;
        let next = match (current, down) {
            (Some(i), true) => (i + 1).min(last),
            (Some(i), false) => i.saturating_sub(1).min(last),
            (None, true) => 0,
            (None, false) => last,
        };
        self.select_track(next, Mods::default(), false);
        self.reveal_track(next, tx);
        true
    }

    pub(crate) fn extend_selection(&mut self, down: bool, tx: &mut rune::Tx) -> bool {
        if self.selection_range.is_none() {
            let Some(key) = self.selection_anchor.filter(|key| self.selected.contains(key)) else {
                return false;
            };
            let Some(anchor) = self.results.iter().position(|r| r.key() == key) else {
                return false;
            };
            self.selection_range = Some(SelectionRange {
                anchor,
                end: anchor,
                base: self.selected.clone(),
            });
        }
        let range = self.selection_range.as_mut().unwrap();
        let next = if down {
            (range.end + 1).min(self.results.len() - 1)
        } else {
            range.end.saturating_sub(1)
        };
        if next.abs_diff(range.anchor) < range.end.abs_diff(range.anchor) {
            let old = self.results[range.end].key();
            if !range.base.contains(&old) {
                self.selected.remove(&old);
            }
        }
        self.selected.insert(self.results[next].key());
        range.end = next;
        self.revision += 1;
        self.reveal_track(next, tx);
        true
    }

    fn reveal_track(&self, next: usize, tx: &mut Tx) {
        let height = self.track_viewport.rect.get()[3];
        let offset = self.track_viewport.scroll.get().offset[1];
        let top = next as f32 * ui::TRACK_ROW_HEIGHT;
        let bottom = top + ui::TRACK_ROW_HEIGHT;
        if top < offset {
            tx.scroll_to_instant(TRACK_SCROLL, 0., top);
        } else if bottom > offset + height {
            tx.scroll_to_instant(TRACK_SCROLL, 0., bottom - height);
        }
    }

    pub(crate) fn refresh_results(
        &mut self,
        tracks: &[Track],
        db: &rusqlite::Connection,
        tab: Tab,
        karaoke: &crate::karaoke::Session,
        tx: &mut Tx,
    ) -> rusqlite::Result<bool> {
        let scope_changed = self.scope.is_none();
        if scope_changed {
            let cortinas_only = tab == Tab::Cortinas;
            if !cortinas_only{self.versions.refresh(db,tracks)?;}
            let has_karaoke = |track: &Track| {
                track.file_path.as_deref().is_some_and(|path| karaoke.has_version(path))
            };
            let mut scope: Vec<_> = if let Some(playlist) = self.active_playlist() {
                // A playlist in Music can contain both music and cortinas.
                let by_id: HashMap<_, _> =
                    tracks.iter().enumerate().map(|(i, t)| (t.id, i)).collect();
                playlist
                    .tracks
                    .iter()
                    .filter_map(|entry| {
                        by_id.get(&entry.track).map(|&index| MusicResult {
                            number: 0,
                            index,
                            track: entry.track,
                            entry: Some(*entry),
                        })
                    })
                    .collect()
            } else {
                tracks.iter().enumerate()
                    .filter(|(_, track)| track.is_cortina == cortinas_only
                        && (cortinas_only || self.versions.matches(track)))
                    .map(|(index, track)| MusicResult {
                        number: 0, index, track: track.id, entry: None,
                    })
                    .collect()
            };
            // Rank before filtering, keeping the display order intact. Playlist rowids
            // identify individual additions even after a manual move or a repeat.
            let playlist = self.active_playlist().is_some();
            if playlist || cortinas_only {
                self.number_width = 9.0 * (scope.len().max(1).ilog10() + 1) as f32;
                let mut additions: Vec<_> = scope.iter_mut().collect();
                additions.sort_unstable_by_key(|result| match result.entry {
                    Some(entry) => (false, None, entry.id),
                    None => {
                        let date = tracks[result.index].added_at.as_deref();
                        (date.is_none(), date, result.track)
                    }
                });
                for (i, result) in additions.into_iter().enumerate() {
                    result.number = i + 1;
                }
            }
            if !playlist {
                use smart::Builtin::*;
                match self.smart.builtin(tab) {
                    Some(Orphans) => {
                        let assigned: HashSet<_> = self.playlists.items.iter()
                            .flat_map(|playlist| playlist.tracks.iter().map(|entry| entry.track))
                            .collect();
                        scope.retain(|row| !assigned.contains(&row.track));
                    }
                    Some(WithoutTanda) => {
                        let mut stmt = db.prepare("SELECT DISTINCT track_id FROM tanda_tracks")?;
                        let in_tanda = stmt.query_map([], |row| row.get::<_, i64>(0))?
                            .collect::<rusqlite::Result<HashSet<_>>>()?;
                        scope.retain(|row| !in_tanda.contains(&row.track));
                    }
                    Some(Duplicates) => {
                        let duplicates = duplicate_tracks(scope.iter().map(|row| &tracks[row.index]));
                        scope.retain(|row| duplicates.contains(&row.track));
                    }
                    Some(Karaoke) => scope.retain(|row| has_karaoke(&tracks[row.index])),
                    Some(Restored) => scope.retain(|row| tracks[row.index].version.restored()),
                    None if self.smart.selected(tab) => {
                        scope.retain(|row| self.smart.includes(tab, row.track));
                        scope.sort_by_key(|row| self.smart.rank(row.track));
                    }
                    None => {}
                }
            }
            self.scope = Some(scope);
        }
        let sort = self.track_sort(tab);
        let search = &mut self.searches[search_index(tab)];
        search.filters.values.query.clone_from(&search.query.text);
        let filters_changed = self.last.as_ref() != Some(&search.filters.values);
        if !scope_changed && !filters_changed {
            return Ok(false);
        }
        let words = catalog::search_words(&search.filters.values.query);
        if scope_changed || self.last.as_ref().is_none_or(|last| last.query != search.query.text) {
            search.filters.set_scope(
                self.scope
                    .iter()
                    .flatten()
                    .map(|result| &tracks[result.index]),
                &words,
            );
        }
        self.results = self
            .scope
            .iter()
            .flatten()
            .copied()
            .filter(|result| search.filters.matches(&tracks[result.index], &words))
            .filter(|result|search.filters.values.quality.is_none_or(|v|self.versions.stars(result.track).unwrap_or(0)==v))
            .collect();
        let added_at = |result: &MusicResult| tracks[result.index].added_at.as_deref();
        match sort {
            TrackSort::Usual => {}
            TrackSort::RecentAdditions => {
                self.results.sort_by_key(|result| Reverse(added_at(result)));
            }
            TrackSort::EarliestAdditions => self.results.sort_by_key(|result| {
                let date = added_at(result);
                (date.is_none(), date)
            }),
            TrackSort::RecordingDate => self.results.sort_by_key(|result| {
                let date = tracks[result.index].date.as_str();
                (date.is_empty(), date)
            }),
            TrackSort::Bpm => {
                let bpm = |result: &MusicResult| {
                    tracks[result.index]
                        .bpm
                        .filter(|value| value.is_finite())
                        .unwrap_or(f64::INFINITY)
                };
                self.results.sort_by(|left, right| bpm(left).total_cmp(&bpm(right)));
            }
            TrackSort::Singer => self.results.sort_by_cached_key(|result| {
                // Use the first singer alphabetically for tracks with several singers.
                let track = &tracks[result.index];
                let singer = track
                    .singers
                    .iter()
                    .map(|name| catalog::key(name))
                    .min();
                (track.is_instrumental(), singer.is_none(), singer)
            }),
        }
        self.last = Some(search.filters.values.clone());
        self.track_menu = None;
        self.selection_menu = false;
        self.selection_range = None;
        if !self.selected.is_empty() || self.selection_anchor.is_some() {
            let visible: HashSet<_> = self.results.iter().map(|result| result.key()).collect();
            self.selected.retain(|key| visible.contains(key));
            self.selection_anchor = self.selection_anchor.filter(|key| visible.contains(key));
        }
        self.revision += 1;
        if filters_changed {
            self.track_drag = None;
            tx.scroll_to_instant(TRACK_SCROLL, 0.0, 0.0);
        }
        Ok(true)
    }
}

pub(crate) struct TourSelection {
    tab: Tab,
    selected: HashSet<(i64, Option<i64>)>,
    anchor: Option<(i64, Option<i64>)>,
}

struct SelectionRange {
    anchor: usize,
    end: usize,
    base: HashSet<(i64, Option<i64>)>,
}

fn duplicate_tracks<'a>(tracks: impl Iterator<Item = &'a Track>) -> HashSet<i64> {
    let mut first_by_credit = HashMap::new();
    let mut duplicates = HashSet::new();
    for track in tracks {
        if !track.is_cortina && !track.alternate_files.is_empty() {
            duplicates.insert(track.id);
        }
        let title = catalog::key(&track.title);
        if title.is_empty() {
            continue;
        }
        let key = (title, catalog::key(track.credit()));
        let first = *first_by_credit.entry(key).or_insert(track.id);
        if first != track.id {
            duplicates.insert(first);
            duplicates.insert(track.id);
        }
    }
    duplicates
}

pub(crate) fn show_recent_imports(app: &mut App, tab: Tab, playlist: Option<i64>) {
    app.select_tab(tab);
    app.music.select(playlist);
    let search = app.music.search_mut(tab);
    search.playlist_query.clear();
    search.query.clear();
    search.filters = TrackFilters::default();
    let sort = if playlist.is_some() {
        TrackSort::Usual
    } else {
        TrackSort::RecentAdditions
    };
    app.music.set_track_sort(tab, sort);
    app.music.invalidate();
    app.forget_tab_scroll(tab, TRACK_SCROLL);
}

pub(crate) fn load_playlists(app: &mut App) {
    smart::load(app);
    let Ok((_, settings)) = &mut app.catalog else {
        return;
    };
    app.music.switch_library_tab(app.active_tab);
    match settings.playlists() {
        Ok(playlists) => {
            app.music.playlists = playlists;
            app.music.smart.sync_playlists(&app.music.playlists);
            if app.music.active.is_some()
                && !app.music.active_playlist().is_some_and(|playlist| {
                    !app.active_tab.is_music_library()
                        || playlist.is_cortina == (app.active_tab == Tab::Cortinas)
                })
            {
                app.music.select(None);
            }
            app.music.invalidate();
        }
        Err(error) => playlist_error(app, error),
    }
}

pub(crate) fn shift_tracks(app: &mut App, down: bool, tx: &mut Tx) -> bool {
    let music = &mut app.music;
    if !music.can_reorder_tracks(app.active_tab) {
        return false;
    }
    if music.track_drag.is_some() || music.selected.is_empty() {
        return false;
    }
    let mut rows = music.results.iter().enumerate()
        .filter(|(_, row)| music.selected.contains(&row.key()));
    let edge = if down { rows.next_back() } else { rows.next() };
    let Some((index, _)) = edge else { return false };
    let Some(next) = index.checked_add_signed(if down { 1 } else { -1 }) else { return true };
    let Some(anchor) = music.results.get(next).and_then(|row| row.entry) else { return true };
    let ids = music.selected.iter().filter_map(|&(_, id)| id).collect();
    let playlist = music.active.unwrap();
    if save(app, Edit::MoveTracks { playlist, ids: &ids, anchor: anchor.id, after: down }) {
        app.music.reveal_track(next, tx);
    }
    true
}

fn save(app: &mut App, edit: Edit<'_>) -> bool {
    let Ok((_, settings)) = &mut app.catalog else {
        return false;
    };
    match settings.edit_playlists(edit) {
        Ok((playlists, created, changed)) => {
            notify_playlist_edit(app, edit, &playlists, changed);
            app.music.playlists = playlists;
            app.music.smart.sync_playlists(&app.music.playlists);
            if let Edit::DeletePlaylist(id) = edit {
                app.music.import_skipped.remove(&id);
            }
            if let Edit::DeleteFolder(id) = edit {
                app.music.expanded_folders.remove(&id);
            }
            let parent = match edit {
                Edit::CreateFolder { parent, .. } => parent,
                Edit::CreatePlaylist { folder, .. } => folder,
                Edit::UpdatePlaylist {
                    playlist,
                    folder: Some(_),
                    ..
                } => app
                    .music
                    .playlists
                    .items
                    .iter()
                    .find(|item| item.id == playlist)
                    .and_then(|item| item.folders.first().copied()),
                _ => None,
            };
            if let Edit::CreateFolder { is_cortina, .. } | Edit::CreatePlaylist { is_cortina, .. } =
                edit
            {
                let tab = if is_cortina { Tab::Cortinas } else { Tab::Music };
                let search = app.music.search_mut(tab);
                if parent.is_some() || created.is_some() {
                    search.playlist_query.clear();
                }
                if created.is_some() {
                    search.query.clear();
                }
            }
            let mut ancestor = parent;
            while let Some(id) = ancestor {
                app.music.expanded_folders.insert(id);
                ancestor = app
                    .music
                    .playlists
                    .folders
                    .iter()
                    .find(|folder| folder.id == id)
                    .and_then(|folder| folder.parent);
            }
            if let Some(id) = created {
                app.music.select(Some(id));
            }
            if let Edit::Move {
                to:
                    Destination {
                        folder: Some(folder),
                        ..
                    },
                ..
            } = edit
            {
                app.music.expanded_folders.insert(folder);
            }
            if app.music.active.is_some() && app.music.active_playlist().is_none() {
                app.music.select(None);
            }
            let membership_changed = created.is_some()
                || matches!(
                    edit,
                    Edit::AddTracks { .. } | Edit::RemoveTracks { .. } | Edit::DeletePlaylist(_)
                );
            if matches!(edit, Edit::AddTracks { playlist, .. } | Edit::RemoveTracks { playlist, .. }
                if Some(playlist) == app.music.active)
                || (app.music.active.is_none() && membership_changed)
            {
                app.music.invalidate();
            }
            if matches!(edit, Edit::MoveTracks { playlist, .. } if Some(playlist) == app.music.active) {
                app.music.scope = None;
            }
            true
        }
        Err(error) => {
            playlist_error(app, error);
            false
        }
    }
}

fn notify_playlist_edit(app: &mut App, edit: Edit<'_>, playlists: &Playlists, changed: usize) {
    let lang = app.language();
    let playlist_name = |id| {
        playlists
            .items
            .iter()
            .find(|item| item.id == id)
            .map(|item| item.name.clone())
    };
    let (title, detail) = match edit {
        Edit::CreatePlaylist { name, tracks: [_], .. } => (
            lang.tr(
                "Track added to the new playlist",
                "Morceau ajouté à la nouvelle playlist",
                "Tema añadido a la nueva lista",
            )
            .into(),
            Some(name.to_owned()),
        ),
        Edit::CreatePlaylist { name, .. } => (
            lang.tr("Playlist created", "Playlist créée", "Lista creada").into(),
            Some(name.to_owned()),
        ),
        Edit::AddTracks { playlist, .. } if changed > 0 => {
            let label = if changed == 1 {
                lang.tr(
                    "track added to the playlist",
                    "morceau ajouté à la playlist",
                    "tema añadido a la lista",
                )
            } else {
                lang.tr(
                    "tracks added to the playlist",
                    "morceaux ajoutés à la playlist",
                    "temas añadidos a la lista",
                )
            };
            (format!("{changed} {label}"), playlist_name(playlist))
        }
        Edit::AddTracks { playlist, tracks }
            if !tracks.is_empty() && playlists.items.iter().any(|item| {
                item.id == playlist && tracks.iter().all(|track| {
                    item.tracks.iter().any(|entry| entry.track == *track)
                })
            }) =>
        {
            (
                lang.tr("Already in the playlist", "Déjà dans la playlist", "Ya en la lista").into(),
                playlist_name(playlist),
            )
        }
        Edit::RemoveTracks { playlist, .. } if changed > 0 => {
            let label = if changed == 1 {
                lang.tr(
                    "track removed from the playlist",
                    "morceau retiré de la playlist",
                    "tema quitado de la lista",
                )
            } else {
                lang.tr(
                    "tracks removed from the playlist",
                    "morceaux retirés de la playlist",
                    "temas quitados de la lista",
                )
            };
            (format!("{changed} {label}"), playlist_name(playlist))
        }
        Edit::UpdatePlaylist { playlist, .. } | Edit::MoveTracks { playlist, .. } if changed > 0 => {
            (
                lang.tr("Playlist updated", "Playlist modifiée", "Lista modificada").into(),
                playlist_name(playlist),
            )
        }
        Edit::Move { playlist, .. } if changed > 0 => (
            lang.tr("Playlist moved", "Playlist déplacée", "Lista movida").into(),
            playlist_name(playlist),
        ),
        Edit::DeletePlaylist(id) if changed > 0 => (
            lang.tr("Playlist deleted", "Playlist supprimée", "Lista eliminada").into(),
            app.music.playlists.items.iter().find(|item| item.id == id).map(|item| item.name.clone()),
        ),
        _ => return,
    };
    app.audio.operation_notices.push(title, detail);
}

fn playlist_error(app: &mut App, error: rusqlite::Error) {
    app.error = Some((
        app.language().tr(
            "Could not update playlists",
            "Impossible de mettre à jour les playlists",
            "No se pudieron actualizar las listas",
        ),
        error.to_string(),
    ));
}

fn import_label(lang: Language) -> &'static str {
    lang.tr(
        "Import playlists",
        "Importer des playlists",
        "Importar listas",
    )
}

fn pick_playlist(app: &mut App, tx: &mut Tx) {
    app.music.import_dialog = None;
    let lang = app.language();
    let cortinas_only = app.active_tab == Tab::Cortinas;
    tx.open_files(
        FileDialogOptions {
            title: import_label(lang).into(),
            ..Default::default()
        }
        .filter(
            lang.tr(
                "Playlist files",
                "Fichiers de playlist",
                "Archivos de lista",
            ),
            playlist_import::EXTENSIONS,
        ),
        move |s: &mut App, result, _| {
            let lang = s.language();
            let imports = || -> Result<_, Box<dyn std::error::Error>> {
                result?
                    .unwrap_or_default()
                    .into_iter()
                    .map(|path| {
                        playlist_import::read(&path, lang)
                            .map_err(|error| format!("{}: {error}", path.display()).into())
                    })
                    .collect::<Result<Vec<_>, _>>()
            };
            match imports() {
                Ok(imports) if imports.is_empty() => {}
                Ok(imports) => prepare_import(s, cortinas_only, ImportOrigin::Files, || Ok(imports)),
                Err(error) => import_error(s, error, ImportOrigin::Files),
            }
        },
    );
}

fn pick_mixxx_database(app: &mut App, tx: &mut Tx) {
    app.music.import_dialog = None;
    let lang = app.language();
    let cortinas_only = app.active_tab == Tab::Cortinas;
    tx.open_file(
        FileDialogOptions {
            title: lang
                .tr(
                    "Choose the Mixxx database file",
                    "Choisir le fichier de base de données Mixxx",
                    "Elegir el archivo de base de datos de Mixxx",
                )
                .into(),
            ..Default::default()
        }
        .filter("SQLite", &["sqlite"]),
        move |s: &mut App, result, _| match result {
            Ok(Some(path)) => match mixxx::Source::open(&path) {
                Ok(source) => {
                    s.music.import_dialog = Some(ImportDialog::Playlists {
                        source: PlaylistSource::Mixxx(source),
                        selected: HashSet::new(),
                        query: TextEdit::default(),
                        cortinas_only,
                    });
                }
                Err(error) => import_error(s, error, ImportOrigin::Mixxx),
            },
            Ok(None) => {}
            Err(error) => import_error(s, error, ImportOrigin::Mixxx),
        },
    );
}

#[cfg(target_os = "macos")]
fn pick_apple_music(app: &mut App) {
    let lang = app.language();
    start_import_job(
        app,
        app.active_tab == Tab::Cortinas,
        ImportOrigin::AppleMusic,
        lang.tr(
            "Reading playlists from Music",
            "Lecture des playlists de Musique",
            "Leyendo las listas de Música",
        ),
        move || Ok(ImportResult::Playlists(PlaylistSource::AppleMusic(apple_music::list(lang)?))),
    );
}

fn pick_virtual_dj_folder(app: &mut App, tx: &mut Tx) {
    let lang = app.language();
    let cortinas_only = app.active_tab == Tab::Cortinas;
    let directory = directories::BaseDirs::new()
        .map(|dirs| dirs.data_local_dir().join("VirtualDJ"))
        .filter(|path| path.is_dir())
        .or_else(|| {
            let dirs = directories::UserDirs::new()?;
            let path = dirs.document_dir()?.join("VirtualDJ");
            path.is_dir().then_some(path)
        });
    app.music.import_dialog = None;
    tx.open_folder(
        FileDialogOptions {
            title: lang
                .tr(
                    "Choose the VirtualDJ folder",
                    "Choisir le dossier VirtualDJ",
                    "Elegir la carpeta de VirtualDJ",
                )
                .into(),
            directory,
            ..Default::default()
        },
        move |app: &mut App, result, _| match result {
            Ok(Some(path)) => start_import_job(
                app,
                cortinas_only,
                ImportOrigin::VirtualDj,
                lang.tr(
                    "Reading VirtualDJ playlists",
                    "Lecture des playlists VirtualDJ",
                    "Leyendo las listas de VirtualDJ",
                ),
                move || {
                    let playlists = playlist_import::list_virtual_dj(&path)?;
                    Ok(ImportResult::Playlists(PlaylistSource::VirtualDj(playlists)))
                },
            ),
            Ok(None) => app.music.import_dialog = Some(ImportDialog::Source),
            Err(error) => import_error(app, error, ImportOrigin::VirtualDj),
        },
    );
}

fn pick_traktor_file(app: &mut App, tx: &mut Tx) {
    let lang = app.language();
    let cortinas_only = app.active_tab == Tab::Cortinas;
    app.music.import_dialog = None;
    tx.open_file(
        FileDialogOptions {
            title: lang
                .tr(
                    "Choose a Traktor playlist export or collection.nml",
                    "Choisir un export de playlist Traktor ou le fichier collection.nml",
                    "Elegir una lista exportada de Traktor o el archivo collection.nml",
                )
                .into(),
            ..Default::default()
        }
        .filter("Traktor NML", &["nml"]),
        move |app: &mut App, result, _| match result {
            Ok(Some(path)) => start_import_job(
                app,
                cortinas_only,
                ImportOrigin::Traktor,
                lang.tr(
                    "Reading Traktor playlists",
                    "Lecture des playlists Traktor",
                    "Leyendo las listas de Traktor",
                ),
                move || {
                    let source = traktor::Source::open(&path, lang)
                        .map_err(|error| anyhow::anyhow!("{error:#}"))?;
                    Ok(ImportResult::Playlists(PlaylistSource::Traktor(Arc::new(
                        source,
                    ))))
                },
            ),
            Ok(None) => app.music.import_dialog = Some(ImportDialog::Source),
            Err(error) => import_error(app, error, ImportOrigin::Traktor),
        },
    );
}

fn import_selected_playlists(app: &mut App) {
    let Some(ImportDialog::Playlists {
        source,
        selected,
        cortinas_only,
        ..
    }) = &app.music.import_dialog else {
        return;
    };
    if selected.is_empty() {
        return;
    }
    let cortinas_only = *cortinas_only;
    match source {
        PlaylistSource::Mixxx(source) => {
            let ids = source.playlists.iter().filter_map(|p| {
                selected.contains(&p.id.to_string()).then_some(p.id)
            }).collect();
            match source.read(&ids) {
                Ok(imports) => prepare_import(app, cortinas_only, ImportOrigin::Mixxx, || Ok(imports)),
                Err(error) => import_error(app, error, ImportOrigin::Mixxx),
            }
        }
        PlaylistSource::VirtualDj(playlists) => {
            let playlists: Vec<_> = playlists
                .iter()
                .enumerate()
                .filter(|(index, _)| selected.contains(&index.to_string()))
                .map(|(_, playlist)| playlist.clone())
                .collect();
            let lang = app.language();
            prepare_import(app, cortinas_only, ImportOrigin::VirtualDj, move || {
                playlists
                    .into_iter()
                    .map(|playlist| playlist.read(lang))
                    .collect()
            });
        }
        PlaylistSource::Traktor(source) => {
            let indices: Vec<_> = (0..source.playlists.len())
                .filter(|index| selected.contains(&index.to_string()))
                .collect();
            let source = Arc::clone(source);
            prepare_import(app, cortinas_only, ImportOrigin::Traktor, move || {
                Ok(source.read(&indices))
            });
        }
        #[cfg(target_os = "macos")]
        PlaylistSource::AppleMusic(playlists) => {
            let ids: Vec<_> = playlists.iter()
                .filter(|playlist| selected.contains(&playlist.id))
                .map(|playlist| playlist.id.clone())
                .collect();
            let lang = app.language();
            prepare_import(app, cortinas_only, ImportOrigin::AppleMusic, move || {
                apple_music::read(&ids, lang)
            });
        }
    }
}

fn prepare_import(
    app: &mut App,
    cortinas_only: bool,
    origin: ImportOrigin,
    read: impl FnOnce() -> anyhow::Result<Vec<playlist_import::Import>> + Send + 'static,
) {
    let Ok((_, settings)) = &app.catalog else {
        return;
    };
    let database = settings.database_path().to_owned();
    let progress = app.language().tr(
        "Reading tracks and analyzing BPM",
        "Lecture des morceaux et analyse des BPM",
        "Lectura de temas y análisis de BPM",
    );
    start_import_job(app, cortinas_only, origin, progress, move || {
        let imports = read()?;
        let db = catalog::connect(&database)?;
        let audio = playlists::analyze_import_audio(&db, &imports, cortinas_only)?;
        Ok(ImportResult::Tracks { imports, audio })
    });
}

fn start_import_job(
    app: &mut App,
    cortinas_only: bool,
    origin: ImportOrigin,
    progress: &'static str,
    work: impl FnOnce() -> anyhow::Result<ImportResult> + Send + 'static,
) {
    if app.music.pending_import.is_some() {
        return;
    }
    let wake = app.audio.waker.clone();
    let (sender, receiver) = mpsc::channel();
    match thread::Builder::new()
        .name("playlist-import".into())
        .spawn(move || {
            let _ = sender.send(work());
            if let Some(wake) = wake {
                wake();
            }
        })
    {
        Ok(_) => {
            app.music.pending_import = Some(PendingImport {
                receiver,
                cortinas_only,
                origin,
                progress,
            });
        }
        Err(error) => import_error(app, error, origin),
    }
}

pub(crate) fn poll_import(app: &mut App) -> bool {
    let Some(pending) = &app.music.pending_import else {
        return false;
    };
    let result = pending.receiver.try_recv();
    if matches!(result, Err(mpsc::TryRecvError::Empty)) {
        return false;
    }
    let PendingImport {
        cortinas_only,
        origin,
        ..
    } = app.music.pending_import.take().unwrap();
    match result {
        Ok(Ok(ImportResult::Tracks { imports, audio })) => {
            finish_import(app, &imports, cortinas_only, origin, &audio);
        }
        Ok(Ok(ImportResult::Playlists(source))) => {
            app.music.import_dialog = Some(ImportDialog::Playlists {
                source,
                selected: HashSet::new(),
                query: TextEdit::default(),
                cortinas_only,
            });
        }
        Ok(Err(error)) => import_error(app, error, origin),
        Err(_) => import_error(
            app,
            app.language().tr(
                "Import interrupted.",
                "Import interrompu.",
                "Importación interrumpida.",
            ),
            origin,
        ),
    }
    true
}

fn finish_import(
    app: &mut App,
    imports: &[playlist_import::Import],
    cortinas_only: bool,
    origin: ImportOrigin,
    audio: &HashMap<String, playlists::ImportAudio>,
) {
    let lang = app.language();
    let Ok((catalog, settings)) = &mut app.catalog else {
        return;
    };
    match settings.import_playlists(imports, cortinas_only, audio) {
        Ok(ImportedPlaylists {
            playlists,
            tracks,
            imported,
            missing_files,
        }) => {
            diagnostics::info(
                "import.playlists",
                format_args!("Import complete: playlists={}", imported.len()),
            );
            catalog.music_tracks = tracks;
            if imports.iter().flat_map(|i| &i.tracks).any(|entry| crate::audio::is_video(std::path::Path::new(&entry.file))) {
                app.audio.video_component.request();
            }
            app.music.playlists = playlists;
            let tab = if cortinas_only { Tab::Cortinas } else { Tab::Music };
            let search = app.music.search_mut(tab);
            search.playlist_query.clear();
            search.query.clear();
            search.filters = TrackFilters::default();
            app.music
                .import_skipped
                .extend(imported.iter().copied().filter(|&(_, count)| count > 0));
            if app.active_tab == tab {
                let active = imported.iter().find_map(|&(id, _)| {
                    app.music
                        .playlists_for(cortinas_only)
                        .find(|playlist| playlist.id == id)
                });
                let mut folder = active.and_then(|playlist| playlist.folders.first().copied());
                let active = active.map(|playlist| playlist.id);
                while let Some(id) = folder {
                    app.music.expanded_folders.insert(id);
                    folder = app
                        .music
                        .playlists
                        .folders
                        .iter()
                        .find(|folder| folder.id == id)
                        .and_then(|folder| folder.parent);
                }
                app.music.select(active);
            }
            app.music.invalidate();
            app.music.import_dialog =
                (!missing_files.is_empty()).then_some(ImportDialog::MissingFiles(missing_files));
            let count = imported.len();
            if count > 0 {
                let label = if count == 1 {
                    lang.tr("playlist imported", "playlist importée", "lista importada")
                } else {
                    lang.tr("playlists imported", "playlists importées", "listas importadas")
                };
                let message = format!("{count} {label}");
                #[cfg(target_os = "macos")]
                let message = {
                    let skipped: usize = imported.iter().map(|&(_, count)| count).sum();
                    if matches!(origin, ImportOrigin::AppleMusic) && skipped > 0 {
                        let label = lang.tr("Tracks skipped", "Morceaux ignorés", "Temas omitidos");
                        format!("{message} · {label}: {skipped}")
                    } else {
                        message
                    }
                };
                app.notify(message);
            }
        }
        Err(error) => import_error(app, error, origin),
    }
}

fn import_error(app: &mut App, error: impl std::fmt::Display, origin: ImportOrigin) {
    let lang = app.language();
    let label = match origin {
        ImportOrigin::Mixxx => lang.tr(
            "Could not import from Mixxx",
            "Impossible d’importer depuis Mixxx",
            "No se pudo importar desde Mixxx",
        ),
        ImportOrigin::VirtualDj => lang.tr(
            "Could not import from VirtualDJ",
            "Impossible d’importer depuis VirtualDJ",
            "No se pudo importar desde VirtualDJ",
        ),
        ImportOrigin::Traktor => lang.tr(
            "Could not import from Traktor",
            "Impossible d’importer depuis Traktor",
            "No se pudo importar desde Traktor",
        ),
        ImportOrigin::Files => lang.tr(
            "Could not import the playlist",
            "Impossible d’importer la playlist",
            "No se pudo importar la lista",
        ),
        #[cfg(target_os = "macos")]
        ImportOrigin::AppleMusic => lang.tr(
            "Could not import from Music",
            "Impossible d’importer depuis Musique",
            "No se pudo importar desde Música",
        ),
    };
    diagnostics::error("import.playlists", label);
    app.error = Some((label, error.to_string()));
}

fn export_playlist(app: &mut App, playlist: i64, tx: &mut Tx) {
    let Ok((_, settings)) = &mut app.catalog else {
        return;
    };
    let export = settings.export_playlist(playlist);
    save_playlist_file(app, export, tx);
}

fn export_playlist_label(lang: Language) -> &'static str {
    lang.tr("Export playlist", "Exporter la playlist", "Exportar lista")
}

fn save_playlist_file(
    app: &mut App,
    export: Result<(String, String), Box<dyn std::error::Error>>,
    tx: &mut Tx,
) {
    let lang = app.language();
    let error_label = lang.tr(
        "Could not export the playlist",
        "Impossible d’exporter la playlist",
        "No se pudo exportar la lista",
    );
    let (name, contents) = match export {
        Ok(export) => export,
        Err(error) => {
            app.error = Some((error_label, error.to_string()));
            return;
        }
    };
    let name = name.replace(
        |c: char| c.is_control() || "<>:\"/\\|?*".contains(c),
        "_",
    );
    tx.save_file(
        FileDialogOptions {
            title: export_playlist_label(lang).into(),
            file_name: Some(format!("{name}.m3u8")),
            ..Default::default()
        }
        .filter("M3U8", &["m3u8"]),
        move |app: &mut App, result, _| {
            let write = || -> Result<(), Box<dyn std::error::Error>> {
                use std::io::Write;

                if let Some(path) = result? {
                    let parent = path
                        .parent()
                        .filter(|parent| !parent.as_os_str().is_empty())
                        .unwrap_or_else(|| std::path::Path::new("."));
                    let mut file = tempfile::NamedTempFile::new_in(parent)?;
                    file.write_all(contents.as_bytes())?;
                    file.persist(path)?;
                }
                Ok(())
            };
            if let Err(error) = write() {
                app.error = Some((error_label, error.to_string()));
            }
        },
    );
}

fn all_tracks(app: &App) -> &'static str {
    match app.active_tab {
        Tab::Cortinas => app.language().tr(
            "All cortinas",
            "Toutes les cortinas",
            "Todas las cortinas",
        ),
        _ => app.language().tr("All tracks", "Tous les morceaux", "Todos los temas"),
    }
}

fn add_track_label(lang: Language) -> &'static str {
    lang.tr(
        "Add to playlist",
        "Ajouter à une playlist",
        "Añadir a una lista",
    )
}

pub(crate) fn track_number(app: &App, kit: &Kit, index: usize) -> Option<El> {
    let number = app.music.results[index].number;
    if number == 0 {
        return None;
    }
    Some(row()
        .w(app.music.number_width)
        .justify_end()
        .child(
            text(number.to_string())
                .font(kit.ty.ui)
                .color(kit.c.text_muted)
                .key("music-track-number"),
        ))
}

pub(crate) fn selection_checkbox(app: &App, kit: &Kit, row: usize, title: &str) -> El {
    // Use the row's gap for clicks without shifting the checkbox or title.
    const HIT_PADDING: f32 = 8.0;
    let key = app.music.results[row].key();
    let label = app.language().tr(
        "Select track",
        "Sélectionner le morceau",
        "Seleccionar tema",
    );
    Checkbox::new(app.music.selected.contains(&key))
        .on_toggle_tx(move |app: &mut App, tx| {
            let mods = if tx.press_point().is_some() { tx.mods() } else { Mods::default() };
            app.music.select_track(row, mods, true);
        })
        .build(kit)
        .h_full()
        .px(HIT_PADDING)
        .mx(-HIT_PADDING)
        .label(format!("{label} : {title}"))
        .key(format!("music-select-track-{row}"))
}

fn selected_label(lang: Language, count: usize) -> String {
    let unit = if count == 1 {
        lang.tr("track selected", "morceau sélectionné", "tema seleccionado")
    } else {
        lang.tr(
            "tracks selected",
            "morceaux sélectionnés",
            "temas seleccionados",
        )
    };
    format!("{count} {unit}")
}

fn select_all_checkbox(app: &App, count: usize) -> El {
    let lang = app.language();
    let unit = if count == 1 {
        lang.tr("track", "morceau", "tema")
    } else {
        lang.tr("tracks", "morceaux", "temas")
    };
    let select = lang.tr("Select", "Sélectionner", "Seleccionar");
    let selected = app.music.selected.len();
    let all = count > 0 && selected == count;
    Checkbox::new(all)
        .label(format!("{select} {count} {unit}"))
        .indeterminate(selected > 0 && !all)
        .disabled(count == 0)
        .on_toggle(move |app: &mut App| {
            app.music.clear_selection();
            if !all {
                app.music
                    .selected
                    .extend(app.music.results.iter().map(|result| result.key()));
            }
        })
        .build(&app.kit)
        .key("music-select-all")
}

pub(crate) fn create_playlist_with_tracks(app: &mut App, tracks: Vec<i64>, tab: Tab) {
    if tracks.is_empty() {
        return;
    }
    app.select_tab(tab);
    app.music.selection_menu = false;
    app.music.new_playlist();
    app.music.dialog_tracks = Some(tracks);
}

pub(crate) fn tanda_toolbar(
    app: &App,
    layers: &mut Vec<El>,
    matches: &[usize],
    indices: &HashMap<i64, usize>,
) -> Option<El> {
    let (catalog, _) = app.catalog.as_ref().ok()?;
    let mut checked = app.music.tanda_selection.borrow_mut();
    let mut results = app.music.tanda_results.borrow_mut();
    results.clear();
    if checked.is_empty() {
        return None;
    }
    // Include offscreen cards, in list order, but never act on filtered-out rows.
    let mut visible = HashSet::new();
    let mut seen = HashSet::new();
    for &i in matches {
        let tanda = &app.music.tandas[i];
        for &track in tanda.tracks() {
            let key = (tanda.id(), track);
            if !checked.contains(&key) {
                continue;
            }
            let Some(index) = indices.get(&track).and_then(|i| i.checked_sub(catalog.tracks.len())) else {
                continue;
            };
            if !catalog.music_tracks[index].is_local {
                continue;
            }
            visible.insert(key);
            if seen.insert(track) {
                let number = results.len() + 1;
                results.push(MusicResult { number, index, track, entry: None });
            }
        }
    }
    *checked = visible;
    let count = results.len();
    drop(results);
    (count > 0).then(|| row().w_full().child(selection_toolbar(app, layers, count)))
}

fn action_selection(app: &App) -> Vec<MusicResult> {
    if app.active_tab == Tab::Tandas {
        app.music.tanda_results.borrow().clone()
    } else {
        app.music.selection().collect()
    }
}

pub(crate) fn action_ids(app: &App) -> Vec<i64> {
    if app.active_tab == Tab::Tandas {
        app.music.tanda_results.borrow().iter().map(|r| r.track).collect()
    } else {
        app.music.selected_ids()
    }
}

pub(crate) fn deselect_checked_tracks(app: &mut App) -> bool {
    let checked = match app.active_tab {
        Tab::Tandas => !app.music.tanda_selection.borrow().is_empty(),
        Tab::Music | Tab::Cortinas => !app.music.selected.is_empty(),
        _ => false,
    };
    if checked {
        deselect(app);
    }
    checked
}

fn deselect(app: &mut App) {
    if app.active_tab == Tab::Tandas {
        app.music.clear_tanda_selection();
    } else {
        app.music.clear_selection();
    }
}

fn create_tanda_from_selection(app: &mut App) {
    app.music.selection_menu = false;
    tandas::open(app, action_ids(app));
}

fn selection_toolbar(app: &App, layers: &mut Vec<El>, selected: usize) -> El {
    let kit = &app.kit;
    let lang = app.language();
    let in_tandas = app.active_tab == Tab::Tandas;
    let label = lang.tr(
        "Selection actions",
        "Actions de la sélection",
        "Acciones de la selección",
    );
    let clear_label = lang.tr("Clear selection", "Désélectionner", "Borrar selección");
    let count_label = selected_label(lang, selected);
    let open = app.music.selection_menu;
    let key = "music-selection-actions";
    let show_create = app.active_tab == Tab::Music && selected > 1;
    let toolbar = row()
        .w(if show_create { 460.0 } else { 310.0 })
        .shrink()
        .grow(1.0)
        .min_w(310.0)
        .flex_wrap()
        .center_y()
        .gap(8.0)
        .child(
            text(count_label.clone())
                .font(kit.ty.ui)
                .color(kit.c.text_base)
                .w(0.0)
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .truncate()
                .help(count_label),
        )
        .children(show_create.then(|| {
            Button::new(tandas::create_label(lang))
                .icon(&ADD_ICON)
                .variant(ButtonVariant::Submit)
                .on_press(create_tanda_from_selection)
                .build(kit)
                .key("music-selection-create-tanda")
        }))
        .child(
            row()
                .center_y()
                .gap(8.0)
                .child(
                    Button::new(label)
                        .on_press(move |app: &mut App| app.music.selection_menu = !open)
                        .build(kit)
                        .key(format!("{key}-trigger"))
                        .has_popup(HasPopup::Menu)
                        .expanded(open),
                )
                .child(
                    Button::new(clear_label)
                        .variant(ButtonVariant::Outline)
                        .on_press(deselect)
                        .build(kit)
                        .key("music-selection-clear-button"),
                ),
        );
    if !open {
        return toolbar;
    }
    let Ok((catalog, _)) = &app.catalog else {
        return toolbar;
    };
    let tracks = &catalog.music_tracks;
    let known_paths = action_selection(app).iter()
        .all(|result| has_absolute_file(&tracks[result.index]));
    let active = app.music.active;
    let mark_as_cortina = app.active_tab != Tab::Cortinas;
    let menu = Menu::new(key)
        .label(label)
        .open(true)
        .placement(Placement::BottomEnd)
        .on_close(|app: &mut App| app.music.selection_menu = false)
        .item(
            MenuItem::new(track_edit::bulk::label(lang))
                .key("music-selection-edit")
                .icon(&EDIT_ICON)
                .on_select(edit_selection),
        );
    let menu = if selected > 1 && matches!(app.active_tab, Tab::Music | Tab::Tandas) {
        menu.item(MenuItem::new(crate::versions::panel::group_label(lang))
            .key("music-selection-group")
            .icon(&track_edit::VERSIONS_ICON)
            .disabled(!crate::versions::panel::can_group(app))
            .on_select(|app: &mut App| {
                app.music.selection_menu = false;
                crate::versions::panel::request_group(app);
            }))
    } else { menu };
    let menu = menu
        .item(MenuItem::new(lang.tr("Create karaoke versions","Créer les versions karaoké","Crear versiones de karaoke"))
            .key("music-selection-karaoke")
            .icon(&MICROPHONE_ICON)
            .on_select(|app: &mut App| {
                app.music.selection_menu=false;
                let ids = action_ids(app);
                crate::karaoke::request(app,ids);
            }))
        .item(
            MenuItem::new(lang.tr(
                "Add to Broadcast",
                "Ajouter à la diffusion",
                "Añadir a la difusión",
            ))
            .key("music-selection-broadcast")
            .icon(&ui::BROADCAST_TAB_ICON)
            .shortcut(if in_tandas { String::new() } else { app.commands.label(ui::commands::Action::Add) })
            .on_select(add_selection_to_broadcast),
        )
        .item(
            MenuItem::new(add_track_label(lang))
                .key("music-selection-playlist")
                .icon(&PLAYLIST_ICON)
                .shortcut(if in_tandas { String::new() } else { app.commands.label(ui::commands::Action::Playlist) })
                .on_select(|app: &mut App| {
                    app.music.selection_menu = false;
                    if app.active_tab == Tab::Tandas {
                        let ids = action_ids(app);
                        load_playlists(app);
                        app.music.choose_palette_playlist(ids);
                    } else {
                        app.music.open_add_dialog(MusicDialog::AddSelection);
                    }
                }),
        )
        .item(
            MenuItem::new(ui::commands::Action::SelectionPlaylist.name(lang))
                .key("music-selection-new-playlist")
                .icon(&ADD_ICON)
                .on_select(|app: &mut App| {
                    create_playlist_with_tracks(app, action_ids(app), app.active_tab);
                }),
        )
        .item(
            MenuItem::new(tandas::create_label(lang))
                .key("music-selection-tanda")
                .icon(&ui::TANDAS_TAB_ICON)
                .shortcut(if app.active_tab == Tab::Music && matches!(app.music.selected.len(), 3 | 4) {
                    app.commands.label(ui::commands::Action::Create)
                } else {
                    String::new()
                })
                .on_select(create_tanda_from_selection),
        )
        .item(
            MenuItem::new(ui::commands::Action::Append.name(lang))
                .key("music-selection-add-tanda")
                .icon(&ADD_ICON)
                .on_select(|app: &mut App| {
                    app.music.selection_menu = false;
                    tandas::open_add_tracks(app, action_ids(app));
                }),
        )
        .item(
            MenuItem::new(if mark_as_cortina {
                lang.tr(
                    "Mark as cortina",
                    "Marquer comme cortina",
                    "Marcar como cortina",
                )
            } else {
                lang.tr("Mark as tango", "Marquer comme tango", "Marcar como tango")
            })
            .key("music-selection-cortina")
            .icon(&CORTINA_MARKER_ICON)
            .on_select(move |app: &mut App| set_selection_cortina_status(app, mark_as_cortina)),
        );
    let menu = if in_tandas {
        menu
    } else {
        menu.item(
            MenuItem::new(lang.tr(
                "Remove from playlist",
                "Retirer de la playlist",
                "Quitar de la lista",
            ))
            .key("music-selection-remove")
            .icon(&REMOVE_FROM_LIST_ICON)
            .disabled(active.is_none())
            .on_select(remove_selection_from_playlist),
        )
    };
    menu
        .item(
            MenuItem::new(lang.tr(
                "Delete tracks and files",
                "Supprimer les morceaux et leurs fichiers",
                "Eliminar los temas y sus archivos",
            ))
            .key("music-selection-delete")
            .icon(&TRASH_ICON)
            .danger(true)
            .disabled(!known_paths)
            .on_select(confirm_selection_deletion),
        )
        .separator()
        .item(
            MenuItem::new(clear_label)
                .key("music-selection-clear")
                .icon(kit.glyph.clear)
                .on_select(deselect),
        )
        .build(&app.menu_kit(), layers);
    toolbar
}

fn edit_selection(app: &mut App) {
    app.music.selection_menu = false;
    let mut seen = HashSet::new();
    let ids = action_selection(app).into_iter()
        .map(|result| result.track)
        .filter(|&id| seen.insert(id))
        .collect();
    track_edit::bulk::open(app, ids);
}

pub(crate) fn add_selection_to_broadcast(app: &mut App) {
    app.music.selection_menu = false;
    let tracks = action_selection(app);
    enqueue_selection(app, tracks, QueueTarget::End);
}

pub(crate) fn enqueue_palette(app: &mut App, tracks: Vec<(usize, i64)>) {
    enqueue_indexed(app, tracks.into_iter(), QueueTarget::End, false);
}

pub(crate) fn insert_cortina(app: &mut App, target: QueueTarget) {
    let tracks = app.music.selection().collect::<Vec<_>>();
    if app.active_tab == Tab::Cortinas && tracks.len() == 1 {
        enqueue_selection(app, tracks, target);
    }
}

fn enqueue_selection(app: &mut App, tracks: Vec<MusicResult>, target: QueueTarget) {
    let clear = app.active_tab == Tab::Tandas || tracks.iter().any(|result| app.music.selected.contains(&result.key()));
    enqueue_indexed(app, tracks.into_iter().map(|r| (r.index, r.track)), target, clear);
}

fn enqueue_indexed(
    app: &mut App,
    tracks: impl Iterator<Item = (usize, i64)>,
    target: QueueTarget,
    clear: bool,
) {
    let lang = app.language();
    let Ok((catalog, settings)) = &app.catalog else {
        return;
    };
    let files = tracks
        .map(|(index, id)| {
            let track = catalog.music_tracks.get(index).filter(|track| track.id == id)
                .ok_or_else(|| lang.tr("Track unavailable", "Morceau indisponible", "Tema no disponible").to_owned())?;
            track
                .playback_path()
                .filter(|_|!track.missing_file())
                .map(|path| (track.id, path))
                .ok_or_else(|| {
                    let message = lang.tr(
                        "Audio file unavailable",
                        "Fichier audio indisponible",
                        "Archivo de audio no disponible",
                    );
                    format!("{message} : {}", track.title)
                })
        })
        .collect::<Result<Vec<_>, _>>();
    match files.and_then(|files| {
        let duplicates = app.audio.broadcast.enqueue_tracks(settings, &files, false, None, target)?;
        Ok((files.len(), duplicates))
    }) {
        Ok((count, duplicates)) => {
            if clear {
                if app.active_tab == Tab::Tandas {
                    app.music.clear_tanda_selection();
                } else {
                    app.music.clear_selection();
                }
            }
            app.audio.notify_broadcast_added(settings, count, &duplicates);
        }
        Err(error) => {
            app.error = Some((
                lang.tr(
                    "Could not add the selection to Broadcast",
                    "Impossible d’ajouter la sélection à la diffusion",
                    "No se pudo añadir la selección a la difusión",
                ),
                error,
            ))
        }
    }
}

fn set_selection_cortina_status(app: &mut App, is_cortina: bool) {
    app.music.selection_menu = false;
    let lang = app.language();
    let mut seen = HashSet::new();
    let ids: Vec<_> = action_selection(app).into_iter()
        .map(|result| result.track)
        .filter(|&id| seen.insert(id))
        .collect();
    let Ok((catalog, settings)) = &mut app.catalog else {
        return;
    };
    match track_edit::set_cortina_status(&mut settings.db, &ids, is_cortina, lang) {
        Ok(tracks) => {
            catalog.music_tracks = tracks;
            app.audio.broadcast.refresh(settings);
            app.music.clear_selection();
            app.music.invalidate();
            app.notify_tracks_saved(ids.len());
        }
        Err(error) => {
            app.error = Some((
                lang.tr(
                    "Could not change the status of the selected tracks",
                    "Impossible de modifier le statut des morceaux sélectionnés",
                    "No se pudo cambiar el estado de los temas seleccionados",
                ),
                error.to_string(),
            ));
        }
    }
}

fn remove_selection_from_playlist(app: &mut App) {
    app.music.selection_menu = false;
    let Some(playlist) = app.music.active else {
        return;
    };
    let entries: Vec<_> = app
        .music
        .selection()
        .filter_map(|result| result.entry)
        .collect();
    if save(
        app,
        Edit::RemoveTracks {
            playlist,
            entries: &entries,
        },
    ) {
        app.music.clear_selection();
    }
}

pub(crate) fn selection_files(app: &App) -> Option<Vec<(i64, PathBuf)>> {
    let (catalog, _) = app.catalog.as_ref().ok()?;
    let mut seen = HashSet::new();
    let files: Option<Vec<_>> = action_selection(app).into_iter()
        .filter(|result| seen.insert(result.track))
        .map(|result| {
            let track = catalog.music_tracks.get(result.index).filter(|t| t.id == result.track)?;
            let path = track.file_path.as_ref().filter(|path| path.is_absolute())?;
            Some((track.id, path.clone()))
        })
        .collect();
    files.filter(|files| !files.is_empty())
}

pub(crate) fn confirm_selection_deletion(app: &mut App) {
    app.music.selection_menu = false;
    if let Some(files) = selection_files(app) {
        prepare_track_deletion(app, files);
    }
}

pub(crate) fn view(app: &App, layers: &mut Vec<El>) -> El {
    let kit = &app.kit;
    let lang = app.language();
    folder_create_menu(app, layers);
    let playlist = app.music.active_playlist();
    let title = playlist.map_or_else(||app.music.versions.heading(lang).unwrap_or_else(||all_tracks(app)), |p| p.name.as_str());
    let smart_title = app.music.smart.heading(app.active_tab,lang);
    let title = smart_title.as_deref().unwrap_or(title);
    let description = playlist.and_then(|p| p.description.as_deref());
    let count = app.music.results.len();
    let has_tracks = app.music.scope.as_ref().is_some_and(|scope| !scope.is_empty());
    let skipped = app
        .music
        .active
        .and_then(|id| app.music.import_skipped.get(&id))
        .map(|count| match lang {
            Language::English => format!("Entries skipped: {count}."),
            Language::French => format!("Entrées ignorées : {count}."),
            Language::Spanish => format!("Entradas omitidas: {count}."),
        });
    let search_and_filters = ui::music_track_filters(app, layers);
    let mut content =
        col()
            .grow(1.0)
            .min_w(0.0)
            .min_h(0.0)
            .child(
                col()
                    .w_full()
                    .px(16.0)
                    .pt(16.0)
                    .pb(10.0)
                    .gap(8.0)
                    .child(
                        row()
                            .w_full()
                            .center_y()
                            .gap(8.0)
                            .children(playlist.map(|playlist| {
                                let label = lang.tr(
                                    "Preview the playlist",
                                    "Préécouter la playlist",
                                    "Preescuchar la lista",
                                );
                                let (glyph, label, _) = app.audio.preview_action(
                                    PreviewSource::Playlist(playlist.id),
                                    lang,
                                    label,
                                    label,
                                );
                                IconButton::new(glyph)
                                    .label(label)
                                    .help(label)
                                    .disabled(!has_tracks)
                                    .on_press(preview_playlist)
                                    .build(kit)
                                .key("playlist-preview")
                            }))
                            .children(playlist.map(|playlist| {
                                icon(playlist_icon(playlist.icon.as_deref()).glyph, 22.0)
                                    .key("playlist-title-icon")
                                    .color(app.main_title_color())
                                    .a11y_hidden()
                            }))
                            .child(
                                text(title)
                                    .key("music-list-title")
                                    .font(TextStyle::new(24.0, 670.0))
                                    .color(app.main_title_color())
                                    .grow(1.0)
                                    .min_w(0.0)
                                    .shrink()
                                    .truncate()
                                    .help(title),
                            )
                            .child(if app.music.smart.saved(app.active_tab).is_some() { smart::edit_button(app) } else { track_sort_control(app, layers) }),
                    )
                    .child(
                        row()
                            .w_full()
                            .center_y()
                            .flex_wrap()
                            .gap(8.0)
                            .child(select_all_checkbox(app, count))
                            .children((!app.music.selected.is_empty()).then(|| selection_toolbar(app, layers, app.music.selected.len()))),
                    )
                    .children(description.map(|description| {
                        ui::copy(description, kit).max_lines(3).help(description)
                    }))
                    .children(skipped.map(|message| ui::copy(message, kit))),
            )
            .child(app.divider(kit, Divider::horizontal()));
    if count == 0 {
        let search = app.music.search(app.active_tab);
        let message = if has_tracks
            && (search.filters.is_constrained()
                || !catalog::search_words(&search.query.text).is_empty())
        {
            lang.tr(
                "No tracks match the search and filters.",
                "Aucun morceau ne correspond à la recherche et aux filtres.",
                "Ningún tema coincide con la búsqueda y los filtros.",
            )
        } else if smart_title.is_some() {
            lang.tr("No tracks match these rules.", "Aucun morceau ne correspond à ces règles.", "Ningún tema coincide con estas reglas.")
        } else if app.active_tab == Tab::Cortinas {
            if playlist.is_some() {
                lang.tr(
                    "This playlist has no local cortinas.",
                    "Cette playlist ne contient aucune cortina locale.",
                    "Esta lista no contiene cortinas locales.",
                )
            } else {
                lang.tr(
                    "No local cortinas in your library.",
                    "Aucune cortina locale dans votre bibliothèque.",
                    "No hay cortinas locales en tu biblioteca.",
                )
            }
        } else if playlist.is_some() {
            lang.tr("This playlist has no local tracks. Add tracks from All tracks.", "Cette playlist ne contient aucun morceau local. Ajoutez-en depuis Tous les morceaux.", "Esta lista no contiene temas locales. Añádelos desde Todos los temas.")
        } else {
            lang.tr(
                "No local tracks in your library.",
                "Aucun morceau local dans votre bibliothèque.",
                "No hay temas locales en tu biblioteca.",
            )
        };
        content = content.child(col().padding(16.0).child(ui::copy(message, kit)));
    } else {
        content = content.child(ui::track_list(
            app,
            kit,
            TRACK_SCROLL,
            |viewport| track_list_interactions(app, viewport),
            count,
            app.music.revision + app.audio.durations_revision + app.audio.broadcast.schedule_revision,
            |s, i| {
                let result = s.music.results[i];
                Cow::Owned(match result.entry {
                    Some(entry) => format!("music-playlist-track-{}", entry.id),
                    None => format!("music-track-{}-{i}", result.index),
                })
            },
            playlist_track_row,
        ));
    }
    col()
        .key(app.music.library_tab.id())
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .padding(ui::TAB_CONTENT_INSET)
        .gap(10.0)
        .child(search_and_filters)
        .child(
            row()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .child(sidebar(app, layers)
                    .transition(rune::Transition::offset(-12., 0.).combined(rune::Transition::opacity()))
                    .transition_motion(crate::motion::ease(0.2), crate::motion::ease(0.14)))
                .child(app.divider(kit, Divider::vertical()))
                .child(content),
        )
}

fn track_sort_control(app: &App, layers: &mut Vec<El>) -> El {
    let lang = app.language();
    let label = lang.tr("Sort tracks", "Trier les morceaux", "Ordenar los temas");
    ui::select(
        app,
        "music-track-sort",
        label,
        TrackSort::OPTIONS
            .iter()
            .map(|sort| sort.label(lang).to_owned())
            .collect(),
        Some(app.music.track_sort(app.active_tab) as usize),
        TrackSort::default().label(lang),
        |app, index| app.music.set_track_sort(app.active_tab, TrackSort::OPTIONS[index]),
    )
    .appearance(SelectAppearance::Field)
    .width(224.0)
    .menu_width(240.0)
    .build(&app.kit, layers)
    .help(label)
}

fn preview_playlist(app: &mut App) {
    let (Some(playlist), Ok((catalog, settings))) = (app.music.active_playlist(), &app.catalog)
    else {
        return;
    };
    let tracks = app.music.playlist_preview_tracks(playlist.id);
    app.audio.preview_sequence(PreviewSource::Playlist(playlist.id), catalog, settings, tracks);
}

fn playlist_file_drop(zone: El, id: i64, is_cortina: bool) -> El {
    zone.on_drop_files(move |app: &mut App, paths, _| {
        crate::track_import::drop_into(app, paths, crate::track_import::DropTarget::Playlist(id, is_cortina));
    })
    .accepts_files(crate::track_import::accepts)
}

fn playlist_track_row(app: &App, i: usize) -> El {
    let result = app.music.results[i];
    let row = ui::track_row(app, result.index, Some(i));
    let row = match (app.music.active, result.entry) {
        (Some(id), Some(entry)) if app.music.track_sort(app.music.library_tab()) == TrackSort::Usual => {
            crate::track_import::drop_row(
                app, row,
                crate::track_import::DropTarget::Playlist(id, app.music.library_tab() == Tab::Cortinas),
                entry.id,
            )
        }
        (Some(id), Some(_)) => playlist_file_drop(row, id, app.music.library_tab() == Tab::Cortinas),
        _ => row,
    };
    let Some(drag) = &app.music.track_drag else {
        return row;
    };
    let insertion = drag
        .target
        .filter(|(anchor, _)| result.entry.is_some_and(|entry| entry.id == *anchor));
    let dragging = result.key() == drag.source.key()
        || (drag.playlist_target.is_none()
            && result
                .entry
                .is_some_and(|entry| drag.ids.contains(&entry.id)));
    crate::motion::lift(row, dragging).opacity(if dragging { 0.8 } else { 1.0 })
        .children(insertion.map(|(_, after)| {
            el().key("music-track-insertion")
                .absolute(
                    0.0,
                    if after {
                        ui::TRACK_ROW_HEIGHT - 2.0
                    } else {
                        0.0
                    },
                )
                .w_full()
                .h(2.0)
                .fill(app.kit.c.text_accent)
                .a11y_hidden()
        }))
}

fn track_list_interactions(app: &App, viewport: El) -> El {
    // The viewport keeps capture when a virtual row scrolls out of view.
    app.music.track_viewport.bind(viewport)
        .cursor(if app.music.track_drag.is_some() {
            Cursor::Grabbing
        } else {
            Cursor::Grab
        })
        .help(if app.music.can_reorder_tracks(app.active_tab) {
            app.language().tr(
                "Drag to reorder, or drop on a playlist, Tandas or Broadcast",
                "Faire glisser pour réordonner ou déposer sur une playlist, Tandas ou Diffusion",
                "Arrastra para reordenar o suelta en una lista, Tandas o Difusión",
            )
        } else {
            app.language().tr(
                "Drag onto a playlist, Tandas or Broadcast",
                "Faire glisser sur une playlist, Tandas ou Diffusion",
                "Arrastra a una lista, Tandas o Difusión",
            )
        })
        .on_background_press(|app: &mut App, tx: &mut rune::Tx| {
            if let Some(point) = tx.press_point() {
                if let Some((row, _)) = track_at(&app.music, [point.window_x, point.window_y]) {
                    app.music.select_track(row, tx.mods(), false);
                }
            }
        })
        .on_drag(|app, drag, tx| drag_track(app, drag, tx))
}

fn track_at(music: &MusicUi, [x, y]: [f32; 2]) -> Option<(usize, bool)> {
    let [left, top, width, height] = music.track_viewport.rect.get();
    if !(left..left + width).contains(&x) || !(top..top + height).contains(&y) {
        return None;
    }
    let offset = y - top + music.track_viewport.scroll.get().offset[1];
    let row = (offset / ui::TRACK_ROW_HEIGHT) as usize;
    let after = offset % ui::TRACK_ROW_HEIGHT >= ui::TRACK_ROW_HEIGHT / 2.0;
    (row < music.results.len()).then_some((row, after))
}

pub(crate) fn drag_preview(app: &App, size: [f32; 2]) -> Option<El> {
    let drag = app.music.track_drag.as_ref()?;
    let point = drag.preview_at?;
    let lang = app.language();
    let track = app.catalog.as_ref().ok()?.0.music_tracks.get(drag.source.index)?;
    let color = app.track_color(track.color, &track.track_type, track.is_cortina);
    let subtitle = if app.over_tab(Tab::Broadcast, point) {
        lang.tr("Append", "Ajouter à la fin", "Añadir al final")
    } else if app.over_tab(Tab::Tandas, point) {
        lang.tr("Choose a tanda", "Choisir une tanda", "Elegir una tanda")
    } else if app.active_tab == Tab::Broadcast {
        lang.tr("Broadcast", "Diffusion", "Difusión")
    } else {
        &track.primary
    };
    Some(ui::drag_cards::preview(
        app, size, point, ui::drag_cards::Hand::Tracks(drag.tracks.len()),
        color, &track.title, subtitle,
    ))
}

pub(crate) fn broadcast_target(app: &mut App, target: Option<QueueTarget>, dropping: bool) {
    if app.music.track_drag.is_none() {
        tandas::folders::broadcast_target(app, target, dropping);
    } else if dropping {
        let source = app.music.track_drag.take().unwrap();
        app.music.revision += 1;
        if let Some(target) = target {
            enqueue_selection(app, source.tracks, target);
        }
    } else if let Some(source) = &mut app.music.track_drag {
        source.broadcast.insertion = target;
    }
}

fn drag_track(app: &mut App, drag: &Drag, tx: &mut Tx) {
    let over_tandas = app.over_tab(Tab::Tandas, drag.window_point());
    let over_broadcast = app.over_tab(Tab::Broadcast, drag.window_point());
    let music = &mut app.music;
    if drag.cancelled() {
        if music.track_drag.take().is_some() {
            music.revision += 1;
        }
        return;
    }
    let [x, y] = drag.window_point();
    let target = track_at(music, [x, y]).map(|(row, after)| (music.results[row], after));
    if drag.phase == Phase::Down {
        if let Some((source, _)) = target {
            let tracks: Vec<_> = if music.selected.contains(&source.key()) {
                music.selection().collect()
            } else {
                vec![source]
            };
            let ids = tracks.iter().filter_map(|result| result.entry.map(|entry| entry.id)).collect();
            music.track_drag = Some(TrackDrag {
                preview_at: None,
                broadcast: BroadcastDrag::default(),
                tandas_hover: TabHover::default(),
                tanda_target: None,
                tracks,
                source,
                ids,
                target: None,
                playlist_target: None,
            });
            music.revision += 1;
        }
        return;
    }
    let reorder = music.can_reorder_tracks(app.active_tab);
    let Some(state) = &mut music.track_drag else {
        return;
    };
    let dropping = drag.phase == Phase::Up;
    let moved = drag.dx.hypot(drag.dy) > 4.0;
    let switched = matches!(app.active_tab, Tab::Broadcast | Tab::Tandas);
    state.preview_at = (moved || switched).then_some([x, y]);
    state.broadcast.update(moved && over_broadcast, app.active_tab == Tab::Broadcast, tx);
    state.tandas_hover.update(moved && over_tandas && app.active_tab != Tab::Tandas, tx);
    if moved && (over_broadcast || over_tandas) {
        state.target = None;
        state.playlist_target = None;
        state.tanda_target = None;
        state.broadcast.insertion = None;
        if dropping && over_tandas {
            music.track_drag = None;
            music.revision += 1;
        } else if dropping {
            broadcast_target(app, Some(QueueTarget::End), true);
            app.select_tab(Tab::Broadcast);
        }
        return;
    }
    if app.active_tab == Tab::Broadcast {
        crate::broadcast_ui::drag_from_library(app, [x, y], dropping, tx);
        return;
    }
    if app.active_tab == Tab::Tandas {
        tandas::drag_over_cards(app, [x, y], dropping, tx);
        return;
    }
    let insertion = target
        .and_then(|(result, after)| Some((result.entry?.id, after)))
        .filter(|(entry, _)| moved && reorder && !state.ids.contains(entry));
    if moved && !dropping {
        if reorder {
            music
                .track_viewport
                .scroll_near_edge(TRACK_SCROLL, [x, y], tx);
        }
        music.viewport.scroll_near_edge(PLAYLIST_SCROLL, [x, y], tx);
    }
    tx.element_at_in_with(
        PLAYLIST_SIDEBAR,
        x,
        y,
        Pick::new().interactive(true),
        move |s: &mut App, hit, _| {
            let playlist_target = hit.filter(|_| moved).and_then(|hit| {
                let DropZone::Playlist { id, folder } = *hit.data::<DropZone>()? else {
                    return None;
                };
                let tracks = &s.music.track_drag.as_ref()?.tracks;
                s.music
                    .playlists_for(s.active_tab == Tab::Cortinas)
                    .find(|playlist| {
                        playlist.id == id
                            && (dropping || tracks.iter().any(|track| {
                                !playlist.tracks.iter().any(|entry| entry.track == track.track)
                            }))
                    })
                    .map(|_| (id, folder))
            });
            if dropping {
                let Some(state) = s.music.track_drag.take() else {
                    return;
                };
                s.music.revision += 1;
                if let Some((playlist, _)) = playlist_target {
                    let tracks: Vec<_> = state.tracks.iter().map(|result| result.track).collect();
                    save(s, Edit::AddTracks { playlist, tracks: &tracks });
                } else if let (Some(playlist), Some((anchor, after))) = (s.music.active, insertion)
                {
                    save(
                        s,
                        Edit::MoveTracks {
                            playlist,
                            ids: &state.ids,
                            anchor,
                            after,
                        },
                    );
                }
            } else if let Some(state) = &mut s.music.track_drag {
                if (state.target, state.playlist_target) != (insertion, playlist_target) {
                    state.target = insertion;
                    state.playlist_target = playlist_target;
                    s.music.revision += 1;
                }
            }
        },
    );
}

fn sidebar(app: &App, layers: &mut Vec<El>) -> El {
    let kit = &app.panel_kit(Role::Sidebars);
    let lang = app.language();
    let music = &app.music;
    let cortinas = app.active_tab == Tab::Cortinas;
    let heading = lang.tr("Playlists", "Playlists", "Listas");
    let search = playlist_search_label(lang);
    let playlist_query = &music.search(app.active_tab).playlist_query;
    let mut search_input = TextInput::new(playlist_query)
        .label(search)
        .placeholder(search)
        .leading_icon(kit.glyph.search)
        .width(None)
        .on_edit(|s: &mut App| &mut s.music.search_mut(s.active_tab).playlist_query);
    if !playlist_query.text.is_empty() {
        search_input = search_input.clear_button().on_action(|s: &mut App, tx| {
            s.music.search_mut(s.active_tab).playlist_query.clear();
            tx.focus("music-playlist-search", true);
        });
    }
    let words = catalog::search_words(&playlist_query.text);
    let root_label = if music.drag.is_some() {
        lang.tr(
            "Drop outside folders",
            "Déposer hors dossier",
            "Soltar fuera de las carpetas",
        )
    } else {
        all_tracks(app)
    };
    let active = music.active.is_none() && music.versions.filter.is_none() && !music.smart.selected(app.active_tab);
    let mut root_button = sidebar_button(root_label, &LIBRARY_ICON, active, false);
    if active && music.drag.is_none() {
        let check = kit.glyph.check;
        root_button = root_button.trailing_with(move |color| {
            icon(check, 16.0).color(color).key("music-all-tracks-check")
        });
    }
    let root_button = group_drop_zone(
        app,
        None,
        root_button
            .help(lang.tr(
                "Drop a playlist here to take it out of its folder",
                "Déposer une playlist ici pour la sortir de son dossier",
                "Suelta una lista aquí para sacarla de su carpeta",
            ))
            .on_press(|s: &mut App| s.music.select(None))
            .build(kit)
            .press_on_return()
            .key("music-all-tracks")
            .tab_always(true)
            .w_full()
            .justify_start(),
    );
    let tree = PlaylistTree::new(music, cortinas, None);
    let root = tree.root(&words);
    let groups = tree.groups(app, &words, PlaylistTreeMode::Sidebar);
    let mut entries = col().key(ui::SIDEBAR_ROWS).w_full().gap(3.0).pr(5.0)
        .child(smart::sidebar(app, &words));
    if tree.playlists.is_empty() && words.is_empty() {
        entries = entries.child(
            col()
                .key("music-playlists-empty")
                .w_full()
                .padding(8.0)
                .gap(4.0)
                .child(
                    text(lang.tr("No regular playlists", "Aucune playlist classique", "Sin listas normales"))
                        .font(kit.ty.body_medium)
                        .color(kit.c.text_base),
                )
                .child(ui::copy(
                    lang.tr(
                        "Create your first playlist or import playlists from your usual software.",
                        "Créez votre première playlist ou importez celles de votre logiciel habituel.",
                        "Crea tu primera lista o importa las de tu programa habitual.",
                    ),
                    kit,
                )),
        );
    } else if root.is_empty() && groups.is_empty() && !words.is_empty() {
        entries = entries.child(ui::copy(
            lang.tr(
                "No matching regular playlists.",
                "Aucune playlist classique correspondante.",
                "Ninguna lista normal coincide.",
            ),
            kit,
        ));
    }
    entries = entries.children(groups).child(playlist_group(app, &root, None));
    let folder = MusicDialog::NewFolder(None);
    let folder_label = playlist_dialog_label(lang, folder);
    let toolbar = row()
        .center_y()
        .gap(4.0)
        .child(
            text(heading)
                .font(kit.ty.body_medium)
                .color(kit.c.text_base),
        )
        .child(spacer())
        .child(
            IconButton::new(&FOLDER_ICON)
                .variant(IconButtonVariant::Ghost)
                .label(folder_label)
                .help(folder_label)
                .on_press(move |s: &mut App| s.music.open_creation(folder))
                .build(kit)
                .key("music-new-folder")
                .tab_always(true),
        );
    let viewport = music.viewport.bind(
        col()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .child(entries),
    );
    let viewport = app.tab_scroll_for(app.music.library_tab, PLAYLIST_SCROLL, viewport);
    col()
        .key(PLAYLIST_SIDEBAR)
        .w(224.0)
        .min_h(0.0)
        .padding(12.0)
        .gap(5.0)
        .fill(kit.c.layer_01)
        .child(toolbar)
        .child(
            search_input
                .build(&app.field_kit(kit, Role::Search))
                .key("music-playlist-search"),
        )
        .child(root_button)
        .child(kit.scroll_bar(viewport).grow(1.0).min_h(0.0))
        .child(playlist_create_button(app, layers, kit))
}

#[derive(Clone, Copy)]
enum PlaylistTreeMode<'a> {
    Sidebar,
    Add { kind: MusicDialog, tracks: &'a [i64] },
}

struct PlaylistTree<'a> {
    folders: HashMap<Option<i64>, Vec<&'a Folder>>,
    playlists: HashMap<Option<i64>, Vec<&'a Playlist>>,
}

impl<'a> PlaylistTree<'a> {
    fn new(music: &'a MusicUi, cortinas: bool, excluded: Option<i64>) -> Self {
        let mut folders = HashMap::<_, Vec<_>>::new();
        for folder in &music.playlists.folders {
            if folder.is_cortina == cortinas {
                folders.entry(folder.parent).or_default().push(folder);
            }
        }
        let mut playlists = HashMap::<_, Vec<_>>::new();
        for playlist in music
            .playlists_for(cortinas)
            .filter(|p| Some(p.id) != excluded)
        {
            if playlist.folders.is_empty() {
                playlists.entry(None).or_default().push(playlist);
            }
            for &folder in &playlist.folders {
                playlists.entry(Some(folder)).or_default().push(playlist);
            }
        }
        Self { folders, playlists }
    }

    fn root(&self, words: &[String]) -> Vec<&'a Playlist> {
        self.playlists
            .get(&None)
            .into_iter()
            .flatten()
            .copied()
            .filter(|p| playlist_name_matches(&p.name, words))
            .collect()
    }

    fn groups(&self, app: &App, words: &[String], mode: PlaylistTreeMode<'_>) -> Vec<El> {
        self.folders
            .get(&None)
            .into_iter()
            .flatten()
            .filter_map(|folder| self.folder_group(app, folder, Some(words), 0, mode))
            .collect()
    }

    fn folder_group(
        &self,
        app: &App,
        folder: &Folder,
        filter: Option<&[String]>, // None when an ancestor already matches the search.
        depth: usize,
        mode: PlaylistTreeMode<'_>,
    ) -> Option<El> {
        let id = folder.id;
        let sidebar = matches!(mode, PlaylistTreeMode::Sidebar);
        let searching = filter.is_none_or(|words| !words.is_empty());
        let matches = filter.is_none_or(|words| playlist_name_matches(&folder.name, words));
        let expanded_folders = if sidebar {
            &app.music.expanded_folders
        } else {
            &app.music.add_playlist_expanded_folders
        };
        let expanded = searching || expanded_folders.contains(&id);
        let contents = if expanded {
            let visible_playlists: Vec<_> = self
                .playlists
                .get(&Some(id))
                .into_iter()
                .flatten()
                .copied()
                .filter(|playlist| {
                    matches
                        || filter.is_some_and(|words| playlist_name_matches(&playlist.name, words))
                })
                .collect();
            let child_filter = if searching && matches { None } else { filter };
            let subfolders: Vec<_> = self
                .folders
                .get(&Some(id))
                .into_iter()
                .flatten()
                .filter_map(|child| self.folder_group(app, child, child_filter, depth + 1, mode))
                .collect();
            if (!matches || (searching && !sidebar))
                && visible_playlists.is_empty()
                && subfolders.is_empty()
            {
                return None;
            }
            let playlists = match mode {
                PlaylistTreeMode::Sidebar => playlist_group(app, &visible_playlists, Some(id)),
                PlaylistTreeMode::Add { kind, tracks } => {
                    add_playlist_options(app, &visible_playlists, kind, tracks)
                }
            };
            Some(
                col()
                    .w_full()
                    .pl(if depth < 5 { 12.0 } else { 0.0 })
                    .gap(3.0)
                    .children(subfolders)
                    .child(playlists),
            )
        } else {
            None
        };
        let kit = if sidebar {
            app.panel_kit(Role::Sidebars)
        } else {
            app.dialog_kit()
        };
        let button = sidebar_button(&folder.name, &FOLDER_ICON, false, false)
            .expanded(expanded)
            .on_press(move |s: &mut App| {
                let folders = if sidebar {
                    &mut s.music.expanded_folders
                } else {
                    &mut s.music.add_playlist_expanded_folders
                };
                if (sidebar || !searching) && !folders.remove(&id) {
                    folders.insert(id);
                }
            })
            .build(&kit)
            .grow(1.0)
            .min_w(0.0)
            .shrink()
            .justify_start()
            .h(PLAYLIST_ROW_HEIGHT);
        let header = if sidebar { ui::sidebar_row() } else { row() };
        let header = header.w_full().h(PLAYLIST_ROW_HEIGHT).center_y().gap(2.0);
        let (key, header) = if sidebar {
            (
                format!("music-folder-{id}"),
                header
                    .child(group_drop_zone(
                        app,
                        Some(id),
                        button.press_on_return().key(format!("music-drop-folder-{id}")),
                    ))
                    .child(folder_create_button(app, id).h(PLAYLIST_ROW_HEIGHT))
                    .child(edit_folder_button(app, id).h(PLAYLIST_ROW_HEIGHT)),
            )
        } else {
            (
                format!("music-add-folder-{id}"),
                header.child(button.key("toggle-folder")),
            )
        };
        Some(
            col()
                .w_full()
                .gap(3.0)
                .key(key)
                .child(header)
                .children(contents.map(|content| crate::motion::fade(content, 0.16))),
        )
    }
}

pub(crate) fn sidebar_button(
    label: &str,
    glyph: &'static Icon,
    active: bool,
    previewing: bool,
) -> Button {
    let name = label.to_owned();
    Button::new(label)
        .variant(if active {
            ButtonVariant::Contrast
        } else {
            ButtonVariant::Ghost
        })
        .icon(glyph)
        .label_with(move |mut font, color| {
            if previewing {
                font.weight = 700.0;
            }
            let label = text(name)
                .font(font)
                .color(color)
                .truncate()
                .shrink()
                .min_w(0.0);
            if previewing {
                row().min_w(0.0).shrink().gap(6.0).center_y()
                    .child(
                        icon(&PLAYLIST_PREVIEW_ICON, 16.0)
                            .key("playlist-preview-indicator")
                            .color(color),
                    )
                    .child(label.key("playlist-preview-label"))
            } else {
                label
            }
        })
        .help(label)
}

fn playlist_group(app: &App, items: &[&Playlist], folder: Option<i64>) -> El {
    let kit = &app.panel_kit(Role::Sidebars);
    let group = folder.map_or_else(|| "root".to_owned(), |id| id.to_string());
    let preview_id = app.music.preview.as_ref().map(|(track, _)| track.id);
    let preview_music_id = app.music.preview_music_id;
    let target = app.music.drop_target();
    let track_target = app
        .music
        .track_drag
        .as_ref()
        .and_then(|drag| drag.playlist_target);
    col().w_full().children(items.iter().map(|playlist| {
        let id = playlist.id;
        let contains_preview = preview_id.is_some_and(|track| {
            playlist
                .tracks
                .iter()
                .any(|entry| entry.track == track || Some(entry.track) == preview_music_id)
        });
        let glyph = playlist_icon(playlist.icon.as_deref()).glyph;
        let description = if contains_preview {
            let status = app.language().tr(
                "Contains the track in preview",
                "Contient le morceau en préécoute",
                "Contiene la pista en preescucha",
            );
            format!("{} · {status}", playlist.name)
        } else {
            playlist.name.clone()
        };
        let dragging = app
            .music
            .drag
            .as_ref()
            .is_some_and(|drag| drag.playlist == id && drag.from == folder);
        let insertion = target
            .filter(|to| to.folder == folder)
            .and_then(|to| to.beside)
            .filter(|(anchor, _)| *anchor == id);
        playlist_file_drop(ui::sidebar_row(), id, playlist.is_cortina)
            .key(format!("music-playlist-{group}-{id}"))
            .w_full()
            .h(PLAYLIST_ROW_HEIGHT)
            .center_y()
            .gap(2.0)
            .hit()
            .opacity(if dragging { 0.55 } else { 1.0 })
            .data(DropZone::Playlist { id, folder })
            .child(
                sidebar_button(&playlist.name, glyph, app.music.active == Some(id), contains_preview)
                    .help(description)
                    .on_press(move |s: &mut App| s.music.select(Some(id)))
                    .build(kit)
                    .press_on_return()
                    .key("select-playlist")
                    .grow(1.0)
                    .min_w(0.0)
                    .shrink()
                    .justify_start()
                    .h(PLAYLIST_ROW_HEIGHT)
                    .cursor(if dragging {
                        Cursor::Grabbing
                    } else {
                        Cursor::Grab
                    })
                    .on_drag(move |s: &mut App, drag, tx| drag_playlist(s, id, folder, drag, tx)),
            )
            .child(edit_playlist_button(app, id).h(PLAYLIST_ROW_HEIGHT))
            .children((track_target == Some((id, folder))).then(|| {
                el().key("music-track-drop-highlight")
                    .absolute(0.0, 0.0)
                    .w_full()
                    .h_full()
                    .radius(4.0)
                    .border(2.0, kit.c.bg_icon_button_contrast)
                    .a11y_hidden()
            }))
            .children(insertion.map(|(_, after)| {
                el().absolute(
                    0.0,
                    if after {
                        PLAYLIST_ROW_HEIGHT - 1.0
                    } else {
                        -1.0
                    },
                )
                .w_full()
                .h(2.0)
                .radius(1.0)
                .fill(kit.c.bg_icon_button_contrast)
                .a11y_hidden()
            }))
    }))
}

fn group_drop_zone(app: &App, folder: Option<i64>, button: El) -> El {
    let highlighted = app.music.drop_target()
        == Some(Destination {
            folder,
            beside: None,
        });
    let button = button.data(DropZone::Group(folder));
    if highlighted {
        button.border(2.0, app.kit.c.bg_icon_button_contrast)
    } else {
        button
    }
}

fn drag_playlist(app: &mut App, playlist: i64, from: Option<i64>, drag: &Drag, tx: &mut Tx) {
    let dropping = drag.phase == Phase::Up;
    match drag.phase {
        Phase::Down => return,
        Phase::Move if app.music.drag.is_none() => {
            if drag.dx.hypot(drag.dy) <= 4.0 {
                return;
            }
            app.music.drag = Some(PlaylistDrag {
                playlist,
                from,
                target: None,
            });
        }
        Phase::Up if drag.cancelled() => {
            app.music.drag = None;
            return;
        }
        _ => {}
    }
    if app.music.drag.is_none() {
        return;
    }
    let [x, y] = drag.window_point();
    if !dropping {
        app.music.viewport.scroll_near_edge(PLAYLIST_SCROLL, [x, y], tx);
    }
    tx.element_at_in_with(
        PLAYLIST_SIDEBAR,
        x,
        y,
        Pick::new().interactive(true),
        move |s: &mut App, hit, _| {
            let target = hit.and_then(|hit| match *hit.data::<DropZone>()? {
                DropZone::Group(folder) => Some(Destination {
                    folder,
                    beside: None,
                }),
                DropZone::Playlist { id, folder } if id != playlist => {
                    let [_, top, _, height] = hit.rect();
                    Some(Destination {
                        folder,
                        beside: Some((id, y >= top + height / 2.0)),
                    })
                }
                _ => None,
            });
            let Some(state) = &mut s.music.drag else {
                return;
            };
            if state.playlist != playlist || state.from != from {
                return;
            }
            if dropping {
                s.music.drag = None;
                if let Some(to) = target {
                    save(s, Edit::Move { playlist, from, to });
                }
            } else {
                state.target = target;
            }
        },
    );
}

fn edit_playlist_button(app: &App, playlist: i64) -> El {
    let label = playlist_dialog_label(app.language(), MusicDialog::EditPlaylist(playlist));
    IconButton::new(&EDIT_ICON)
        .variant(IconButtonVariant::Ghost)
        .label(label)
        .help(label)
        .on_press(move |s: &mut App| s.music.open_edit(playlist))
        .build(&app.panel_kit(Role::Sidebars))
        .key("edit-playlist")
}

fn edit_folder_button(app: &App, id: i64) -> El {
    let kind = MusicDialog::EditFolder(id);
    let label = playlist_dialog_label(app.language(), kind);
    IconButton::new(&EDIT_ICON)
        .variant(IconButtonVariant::Ghost)
        .label(label)
        .help(label)
        .on_press(move |s: &mut App| {
            if let Some(folder) = s
                .music
                .playlists
                .folders
                .iter()
                .find(|folder| folder.id == id)
            {
                s.music.name = TextEdit::new(&folder.name);
                s.music.dialog = Some(kind);
            }
        })
        .build(&app.panel_kit(Role::Sidebars))
        .key("edit-folder")
}

fn folder_create_label(lang: Language) -> &'static str {
    lang.tr(
        "Create in this folder",
        "Créer dans ce dossier",
        "Crear en esta carpeta",
    )
}

fn folder_create_button(app: &App, folder: i64) -> El {
    let label = folder_create_label(app.language());
    let open = app.music.folder_create_menu == Some(folder);
    IconButton::new(&ADD_ICON)
        .variant(IconButtonVariant::Ghost)
        .label(label)
        .help(label)
        .on_press(move |s: &mut App| s.music.folder_create_menu = (!open).then_some(folder))
        .build(&app.panel_kit(Role::Sidebars))
        .key(format!("music-folder-create-{folder}-trigger"))
        .has_popup(HasPopup::Menu)
        .expanded(open)
}

fn folder_create_menu(app: &App, layers: &mut Vec<El>) {
    let Some(folder) = app.music.folder_create_menu else {
        return;
    };
    let lang = app.language();
    let subfolder = MusicDialog::NewFolder(Some(folder));
    let playlist = MusicDialog::NewPlaylist {
        track: None,
        folder: Some(folder),
    };
    Menu::new(format!("music-folder-create-{folder}"))
        .label(folder_create_label(lang))
        .open(true)
        .placement(Placement::BottomEnd)
        .on_close(|s: &mut App| s.music.folder_create_menu = None)
        .item(
            MenuItem::new(playlist_dialog_label(lang, subfolder))
                .key("music-folder-new-subfolder")
                .icon(&FOLDER_ICON)
                .on_select(move |s: &mut App| s.music.open_creation(subfolder)),
        )
        .item(
            MenuItem::new(playlist_dialog_label(lang, playlist))
                .key("music-folder-new-playlist")
                .icon(&PLAYLIST_ICON)
                .on_select(move |s: &mut App| s.music.open_creation(playlist)),
        )
        .build(&app.menu_kit(), layers);
}

fn playlist_dialog_label(lang: Language, dialog: MusicDialog) -> &'static str {
    match dialog {
        MusicDialog::NewPlaylist { .. } => lang.tr("New playlist", "Nouvelle playlist", "Nueva lista"),
        MusicDialog::SaveBroadcast => lang.tr(
            "Save Broadcast as a playlist",
            "Enregistrer la diffusion comme playlist",
            "Guardar la difusión como lista",
        ),
        MusicDialog::EditPlaylist(_) => {
            lang.tr("Edit playlist", "Modifier la playlist", "Editar lista")
        }
        MusicDialog::NewFolder(None) => lang.tr(
            "New playlist folder",
            "Nouveau dossier de playlists",
            "Nueva carpeta de listas",
        ),
        MusicDialog::NewFolder(Some(_)) => {
            lang.tr("New subfolder", "Nouveau sous-dossier", "Nueva subcarpeta")
        }
        MusicDialog::EditFolder(_) => {
            lang.tr("Rename folder", "Renommer le dossier", "Renombrar carpeta")
        }
        MusicDialog::AddTrack(_) | MusicDialog::AddSelection => add_track_label(lang),
    }
}

fn playlist_create_button(app: &App, layers: &mut Vec<El>, kit: &Kit) -> El {
    let lang = app.language();
    let label = lang.tr("Create or import", "Créer ou importer", "Crear o importar");
    let open = app.music.playlist_create_menu;
    if open {
        Menu::new("music-playlist-create")
            .label(label)
            .open(true)
            .placement(Placement::TopStart)
            .on_close(|s: &mut App| s.music.playlist_create_menu = false)
            .item(
                MenuItem::new(lang.tr("Create a playlist", "Créer une playlist", "Crear una lista"))
                    .key("music-new-playlist")
                    .icon(&ADD_ICON)
                    .on_select(|s: &mut App| s.music.new_playlist()),
            )
            .item(
                MenuItem::new(import_label(lang))
                    .key("music-import-playlist")
                    .icon(&IMPORT_ICON)
                    .on_select(|s: &mut App| {
                        s.music.playlist_create_menu = false;
                        s.music.import_dialog = Some(ImportDialog::Source);
                    }),
            )
            .build(&app.menu_kit(), layers);
    }
    let chevron = if open { kit.glyph.chevron_down } else { kit.glyph.chevron_up };
    Button::new(label)
        .variant(ButtonVariant::Submit)
        .icon(&ADD_ICON)
        .trailing_with(move |color| icon(chevron, 12.0).color(color))
        .on_press(move |s: &mut App| {
            s.music.playlist_create_menu = !open;
            s.open_select = None;
        })
        .build(kit)
        .key("music-playlist-create-trigger")
        .tab_always(true)
        .px(4.0)
        .w_full()
        .has_popup(HasPopup::Menu)
        .expanded(open)
}

impl TrackMenu {
    fn key(self) -> String {
        match self {
            Self::Catalog(index) => format!("catalog-track-actions-{index}"),
            Self::Music { row, .. } => format!("music-track-actions-{row}"),
            Self::Tanda { tanda, row, .. } => format!("tanda-track-actions-{tanda}-{row}"),
            Self::Broadcast(id) => format!("broadcast-track-actions-{id}"),
            Self::Preview => "preview-track-actions".into(),
        }
    }

    fn music_row(self) -> Option<usize> {
        if let Self::Music { row, .. } = self {
            Some(row)
        } else {
            None
        }
    }

    fn broadcast_entry(self, app: &App) -> Option<&crate::broadcast::Entry> {
        let Self::Broadcast(id) = self else {
            return None;
        };
        app.audio.broadcast.entries.iter().find(|entry| entry.id == id)
    }

    fn recording<'a>(
        self,
        db: &'a catalog::Catalog,
        entry: Option<&crate::broadcast::Entry>,
    ) -> Option<&'a Track> {
        match self {
            Self::Catalog(index) => db.tracks.get(index),
            Self::Music { index, .. } => db.music_tracks.get(index),
            Self::Tanda { track, .. } => db.find_track(track),
            Self::Broadcast(_) => {
                let id = entry?.track;
                db.music_tracks
                    .iter()
                    .chain(&db.tracks)
                    .find(|track| track.id == id)
            }
            Self::Preview => None,
        }
    }
}

fn preview_music_track<'a>(
    db: &'a catalog::Catalog,
    preview: PreviewTrack,
    path: &Path,
) -> Option<&'a Track> {
    let source = db.music_tracks.iter().find(|track| track.id == preview.id);
    if let Some(track) =
        source.filter(|track| track.file_path.as_deref().is_none_or(|file| file == path) || track.version.copy.as_deref()==Some(path))
    {
        return Some(track);
    }
    let by_path = |path: &Path| {
        db.music_tracks
            .iter()
            .find(|track| track.file_path.as_deref() == Some(path) || track.version.copy.as_deref()==Some(path))
    };
    by_path(path).or_else(|| by_path(&path.canonicalize().ok()?))
}

pub(crate) fn has_absolute_file(recording: &Track) -> bool {
    recording.file_path.as_deref().is_some_and(Path::is_absolute)
}

pub(crate) fn rating_stars(
    app: &App,
    kit: &rune_kit::Kit,
    rating: Option<u8>,
    set: impl Fn(&mut App, Option<u8>) + Copy + 'static,
) -> El {
    labeled_stars(app, kit, app.language().tr("Rating", "Note", "Puntuación"), rating, set)
}

pub(crate) fn labeled_stars(
    app: &App,
    kit: &rune_kit::Kit,
    label: &'static str,
    rating: Option<u8>,
    set: impl Fn(&mut App, Option<u8>) + Copy + 'static,
) -> El {
    star_buttons(app, kit, label, rating, true, set)
}

fn star_buttons(
    app: &App,
    kit: &Kit,
    label: &'static str,
    rating: Option<u8>,
    enabled: bool,
    set: impl Fn(&mut App, Option<u8>) + Copy + 'static,
) -> El {
    let lang = app.language();
    row()
        .key("rating-stars")
        .role("group")
        .label(rating.map_or_else(
            || format!("{label} : {}", rating_label(lang, None)),
            |value| format!("{label} : {value}/5"),
        ))
        .center_y()
        .children((1..=5).map(|star| {
            let filled = star <= rating.unwrap_or(0);
            let clears = rating == Some(star);
            let action = if clears {
                lang.tr("Clear rating", "Effacer la note", "Quitar puntuación")
                    .to_owned()
            } else {
                format!("{label} : {star}/5")
            };
            IconButton::new(if filled { &STAR_FILLED } else { &STAR_OUTLINE })
                .disabled(!enabled)
                .control_size(ControlSize::Small)
                .variant(if filled {
                    IconButtonVariant::Ghost
                } else {
                    IconButtonVariant::GhostMuted
                })
                .label(&action)
                .help(&action)
                .on_press(move |s: &mut App| set(s, (!clears).then_some(star)))
                .build(kit)
                .press_on_return()
                .size(19.0, 24.0)
                .key(format!("star-{star}"))
        }))
}

fn rating_label(lang: Language, rating: Option<u8>) -> String {
    rating.map_or_else(
        || lang.tr("Unrated", "Sans note", "Sin puntuación").to_owned(),
        |value| format!("{} : {value}/5", lang.tr("Rating", "Note", "Puntuación")),
    )
}

pub(crate) fn rating_summary(app: &App, kit: &rune_kit::Kit, rating: Option<u8>) -> El {
    rating_summary_with_value(app, kit, rating, |value| format!("{value}/5"))
}

pub(crate) fn compact_rating_summary(app: &App, kit: &rune_kit::Kit, rating: Option<u8>) -> El {
    rating_summary_with_value(app, kit, rating, |value| value.to_string())
}

fn rating_summary_with_value(
    app: &App,
    kit: &rune_kit::Kit,
    rating: Option<u8>,
    format: impl FnOnce(u8) -> String,
) -> El {
    let summary = rating_label(app.language(), rating);
    let star = if rating.is_some() { &STAR_FILLED } else { &STAR_OUTLINE };
    let value = rating.map_or_else(|| "—".to_owned(), format);
    row()
        .key("rating-summary")
        .role("group")
        .label(&summary)
        .help(&summary)
        .center_y()
        .gap(3.0)
        .child(icon(star, 13.0).color(kit.c.text_muted).a11y_hidden())
        .child(text(value).font(kit.ty.text_small).color(kit.c.text_muted).a11y_hidden())
}

pub(crate) fn rate_track(app: &mut App, id: i64, rating: Option<u8>) {
    let discovery_file = app.discovery_has_file(id);
    let Ok((db, settings)) = &mut app.catalog else {
        return;
    };
    match settings.set_track_rating(id, rating, discovery_file) {
        Ok(()) => {
            for track in db
                .music_tracks
                .iter_mut()
                .chain(&mut db.tracks)
                .filter(|track| track.id == id)
            {
                track.rating = rating;
            }
            for entry in app.audio.broadcast.entries.iter_mut().filter(|entry| entry.track == id) {
                entry.rating = rating;
            }
            app.music.rating_changed();
            app.catalog_rating_changed();
            app.notify_tracks_saved(1);
        }
        Err(error) => {
            let label = settings.language().tr(
                "Could not save the rating",
                "Impossible d’enregistrer la note",
                "No se pudo guardar la puntuación",
            );
            app.error = Some((label, error.to_string()));
        }
    }
}

pub(crate) fn track_details_button(app: &App, kit: &rune_kit::Kit, anchor: String, track: i64) -> El {
    let label = app
        .language()
        .tr("Track details", "Détails de la piste", "Detalles del tema");
    let open = app
        .music
        .track_details
        .as_ref()
        .is_some_and(|details| details.anchor == anchor);
    let show = {
        let anchor = anchor.clone();
        move |app: &mut App| {
            if let Some(details) = app.music.track_details_for(&anchor) {
                details.close_at = None;
            } else {
                app.music.track_details = Some(TrackDetails {
                    anchor: anchor.clone(),
                    track,
                    pinned: false,
                    close_at: None,
                });
                app.music.revision += 1;
            }
        }
    };
    let hover = {
        let show = show.clone();
        let anchor = anchor.clone();
        move |app: &mut App, over, tx: &mut Tx| {
            if over {
                show(app);
            } else {
                schedule_track_details_close(app, &anchor, tx);
            }
        }
    };
    IconButton::new(&INFO_ICON)
        .control_size(ControlSize::Small)
        .variant(IconButtonVariant::Ghost)
        .label(label)
        .expanded(open)
        .on_press({
            let anchor = anchor.clone();
            move |app: &mut App| {
                if app.music.track_details_for(&anchor).is_some_and(|details| details.pinned) {
                    app.music.track_details = None;
                    app.music.revision += 1;
                } else {
                    show(app);
                    if let Some(details) = app.music.track_details_for(&anchor) {
                        details.pinned = true;
                    }
                }
            }
        })
        .build(kit)
        .on_hover_change(hover)
        .on_focus_change({
            let anchor = anchor.clone();
            move |app: &mut App, focused, tx| {
                if !focused {
                    schedule_track_details_close(app, &anchor, tx);
                }
            }
        })
        .on_key(|app: &mut App, event, _| {
            if event.key != rune::Key::Escape || app.music.track_details.is_none() {
                return false;
            }
            app.music.track_details = None;
            app.music.revision += 1;
            true
        })
        .key(anchor)
        .controls(TRACK_DETAILS_PANEL)
}

fn schedule_track_details_close(app: &mut App, anchor: &str, tx: &mut Tx) {
    if let Some(details) = app.music.track_details_for(anchor).filter(|details| !details.pinned) {
        details.close_at = Some(tx.clock() + TRACK_DETAILS_CLOSE_DELAY.as_secs_f64());
        tx.wake_after(TRACK_DETAILS_CLOSE_DELAY);
    }
}

fn rate_sound(app: &mut App, id: i64, quality: Option<u8>) {
    let Ok((_, settings)) = &app.catalog else { return };
    match track_edit::write_sound_quality(&settings.db, id, quality) {
        Ok(()) => {
            app.music.revision += 1;
            app.notify_tracks_saved(1);
        }
        Err(error) => {
            let label = settings.language().tr(
                "Could not save the rating",
                "Impossible d’enregistrer la note",
                "No se pudo guardar la puntuación",
            );
            app.error = Some((label, error.to_string()));
        }
    }
}

fn track_details_overlay(app: &App, layers: &mut Vec<El>) {
    let (Some(details), Ok((catalog, settings))) = (&app.music.track_details, &app.catalog) else {
        return;
    };
    let kit = &app.panel_kit(Role::Surface);
    let lang = app.language();
    let title = lang.tr("Track details", "Détails de la piste", "Detalles del tema");
    let detail_row = |label: &'static str, value: El| {
        row()
            .w_full()
            .center_y()
            .justify_between()
            .gap(12.0)
            .child(text(label).font(kit.ty.body).color(kit.c.text_muted).wrap())
            .child(value)
    };
    let field = |label, value: String| {
        detail_row(label, text(value).font(kit.ty.body_medium).color(kit.c.text_strong).wrap())
    };
    let mut fields = col().w_full().gap(12.0);
    let local_track = catalog.music_tracks.iter().find(|track| track.id == details.track);
    let recording = local_track.or_else(|| catalog.tracks.iter().find(|track| track.id == details.track));
    let id = details.track;
    let can_rate = recording.is_some_and(|track| track.is_local) || app.discovery_has_file(id);
    let can_rate_sound = local_track.is_some_and(|track| {
        track.file_path.as_ref().is_some_and(|path| !path.as_os_str().is_empty())
    });
    let metadata = settings.db.query_row(
        "SELECT t.bpm, date(t.added_at), t.comments, t.rating, t.play_count,
                datetime(t.last_played_at), n.quality
         FROM all_tracks t LEFT JOIN version_notes n ON n.path = t.file_path
         WHERE t.id = ?1",
        [details.track],
        |row| {
            Ok((
                row.get::<_, Option<f64>>(0)?,
                row.get::<_, Option<String>>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, Option<u8>>(3)?,
                row.get::<_, i64>(4)?,
                row.get::<_, Option<String>>(5)?,
                row.get::<_, Option<u8>>(6)?,
            ))
        },
    );
    match metadata {
        Ok((bpm, added, comments, rating, play_count, last_played, quality)) => {
            let overall = lang.tr("Overall rating", "Note générale", "Valoración general");
            let sound = lang.tr("Sound quality", "Note du son", "Calidad de sonido");
            let tempo = match local_track {
                Some(track) if app.active_tab.is_music_library() => {
                    ui::playback_bpm_label(bpm, track.audio.speed)
                }
                _ => ui::track_bpm(bpm),
            };
            let last_played = match last_played {
                Some(timestamp) => format!("{timestamp} UTC"),
                None if play_count == 0 => {
                    lang.tr("Never played", "Jamais joué", "Nunca reproducido").into()
                }
                None => "—".into(),
            };
            let mut stats = col().w_full().gap(7.0)
                .child(field(
                    "Tempo",
                    tempo.unwrap_or_else(|| "—".into()),
                ))
                .child(detail_row(
                    overall,
                    star_buttons(app, kit, overall, rating, can_rate, move |app, value| {
                        // Refresh filtered rows without dismissing the open details.
                        let panel = app.music.track_details.take();
                        rate_track(app, id, value);
                        app.music.track_details = panel;
                    }).key("details-overall"),
                ))
                .child(detail_row(
                    sound,
                    star_buttons(app, kit, sound, quality, can_rate_sound, move |app, value| {
                        rate_sound(app, id, value);
                    }).key("details-sound"),
                ));
            if let Some(track) = recording.filter(|track| !track.tags.is_empty()) {
                stats = stats.child(
                    col().w_full().gap(4.0)
                        .child(ui::copy(lang.tr("Tags", "Tags", "Etiquetas"), kit))
                        .child(text(track.tags.join(", ")).font(kit.ty.body).color(kit.c.text_base).wrap()),
                );
            }
            let stats = stats
                .child(field(
                    lang.tr("Date added", "Date d’ajout", "Fecha de adición"),
                    added.unwrap_or_else(|| "—".into()),
                ))
                .child(field(
                    lang.tr("Play count", "Nombre de lectures", "Número de reproducciones"),
                    play_count.to_string(),
                ))
                .child(field(
                    lang.tr("Last played", "Dernière lecture", "Última reproducción"),
                    last_played,
                ));
            fields = fields.child(stats);
            if let Some(comment) = comments.filter(|value| !value.trim().is_empty()) {
                fields = fields.child(
                    col().w_full().gap(4.0)
                        .child(ui::copy(lang.tr("Comments", "Commentaires", "Comentarios"), kit))
                        .child(text(comment).font(kit.ty.body).color(kit.c.text_base).wrap()),
                );
            }
        }
        Err(_) => {
            fields = fields.child(ui::copy(
                lang.tr(
                    "Track details unavailable",
                    "Détails de la piste indisponibles",
                    "Detalles del tema no disponibles",
                ),
                kit,
            ));
        }
    }
    if local_track.is_some_and(|track| track.version.restored()) {
        fields = fields.child(ui::copy(crate::restoration::badge(lang), kit));
    }
    let mut links = recording
        .into_iter()
        .flat_map(|track| settings.listening_links(track))
        .peekable();
    let has_links = links.peek().is_some();
    if has_links {
        let buttons = links.map(|(service, url)| {
            let (icon, label) = listening_action(service, lang);
            Button::new(label)
                .icon(icon)
                .variant(ButtonVariant::Ghost)
                .on_press(move |app: &mut App| app.open_in_browser(&url))
                .build(kit)
                .key(format!("track-details-listen-{}", service.id()))
                .w_full()
                .justify_start()
                .px(8.0)
        });
        fields = fields
            .child(app.divider(kit, Divider::horizontal()))
            .child(
                col().w_full().gap(4.0)
                    .child(text("Streaming").font(kit.ty.body_medium).color(kit.c.text_strong))
                    .child(col().w_full().children(buttons)),
            );
    }
    let surface = col()
        .key(TRACK_DETAILS_PANEL)
        .role(if has_links || can_rate || can_rate_sound { "dialog" } else { "tooltip" })
        .label(title)
        .w(356.0)
        .min_h(0.0)
        .padding(16.0)
        .gap(12.0)
        .on_key(|app: &mut App, event, _| {
            if event.key != rune::Key::Escape {
                return false;
            }
            app.music.track_details = None;
            app.music.revision += 1;
            true
        })
        .on_hover_change({
            let anchor = details.anchor.clone();
            move |app: &mut App, over, tx| {
                if over {
                    if let Some(details) = app.music.track_details_for(&anchor) {
                        details.close_at = None;
                    }
                } else {
                    schedule_track_details_close(app, &anchor, tx);
                }
            }
        })
        .child(text(title).font(kit.ty.body_medium).color(kit.c.text_strong))
        .child(app.divider(kit, Divider::horizontal()))
        .child(popover::fit_scroll(fields));
    layers.push(popover::anchored(
        kit,
        popover::raised(kit, surface, kit.radius.md),
        &details.anchor,
        Placement::LeftStart,
        4.0,
    ));
}

pub(crate) fn music_track_context(content: El, index: usize, row: usize) -> El {
    track_context(content, TrackMenu::Music { index, row })
}

pub(crate) fn catalog_track_context(content: El, index: usize) -> El {
    track_context(content, TrackMenu::Catalog(index))
}

pub(crate) fn broadcast_track_context(content: El, id: i64) -> El {
    track_context(content, TrackMenu::Broadcast(id))
}

#[cfg(test)]
pub(crate) fn right_click_track(rt: &mut rune::Runtime<App>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
    rt.secondary_down(x, y);
    rt.secondary_up(x, y);
    rt.frame(0.3);
}

fn track_context(content: El, menu: TrackMenu) -> El {
    let anchor = format!("{}-trigger", menu.key());
    let content = match menu {
        TrackMenu::Music { .. } | TrackMenu::Preview | TrackMenu::Tanda { .. } => {
            content.child(el().key(anchor).absolute(0., 0.).w_full().h_full().inert().a11y_hidden())
        }
        _ => content.key(anchor),
    };
    content
        .on_secondary_press(move |app: &mut App, _, _| {
            if !app.active_tab.is_music_library() {
                load_playlists(app);
            }
            app.music.track_menu = Some(menu);
        })
}

fn listening_action(service: ListeningService, lang: Language) -> (&'static Icon, String) {
    let icon = match service {
        ListeningService::YouTube => &YOUTUBE_ICON,
        ListeningService::Spotify => &SPOTIFY_ICON,
        ListeningService::Deezer => &DEEZER_ICON,
        ListeningService::AppleMusic => &APPLE_MUSIC_ICON,
        ListeningService::Custom => &LINK_ICON,
    };
    if service == ListeningService::Custom {
        return (
            icon,
            lang.tr(
                "Open custom URL",
                "Ouvrir l’URL personnalisée",
                "Abrir la URL personalizada",
            )
            .into(),
        );
    }
    let label = format!(
        "{} {}",
        lang.tr("Listen on", "Écouter sur", "Escuchar en"),
        service.name(lang),
    );
    (icon, label)
}

pub(crate) fn listening_button(
    kit: &Kit,
    lang: Language,
    service: ListeningService,
    url: url::Url,
) -> El {
    let (icon, label) = listening_action(service, lang);
    IconButton::new(icon)
        .control_size(ControlSize::Large)
        .variant(IconButtonVariant::Ghost)
        .label(&label)
        .help(label)
        .on_press(move |app: &mut App| app.open_in_browser(&url))
        .build(kit)
        .key(format!("listen-{}", service.id()))
}

pub(crate) fn preview_context(content: El) -> El {
    track_context(content, TrackMenu::Preview)
}

pub(crate) fn tanda_track_context(content: El, tanda: i64, row: usize, track: i64) -> El {
    track_context(content, TrackMenu::Tanda { tanda, row, track })
}

pub(crate) fn save_broadcast_button(app: &App, kit: &Kit) -> El {
    Button::new(app.language().tr(
        "Save as playlist",
        "Enregistrer en playlist",
        "Guardar como lista",
    ))
    .icon(&PLAYLIST_ICON)
    .variant(ButtonVariant::Outline)
    .disabled(app.audio.broadcast.entries.is_empty())
    .on_press(|app: &mut App| app.music.open_creation(MusicDialog::SaveBroadcast))
    .build(kit)
    .key("broadcast-save-playlist")
}

pub(crate) fn export_broadcast_button(app: &App, kit: &Kit) -> El {
    Button::new(export_playlist_label(app.language()))
        .icon(&EXPORT_ICON)
        .variant(ButtonVariant::Outline)
        .disabled(app.audio.broadcast.entries.is_empty())
        .on_press_tx(|app: &mut App, tx| {
            let export = playlists::export_broadcast(&app.audio.broadcast.entries, app.language());
            save_playlist_file(app, export, tx);
        })
        .build(kit)
        .key("broadcast-export-playlist")
}

pub(crate) fn track_overlays(app: &App, cx: &Cx<App>, layers: &mut Vec<El>) {
    track_menu(app, layers);
    track_version_dialog(app, layers);
    dialog(app, layers);
    if let Some(form) = &app.music.tanda_form {
        tandas::dialog(app, form, ui::compact_sections(cx), layers);
    }
    if let Some(form) = &app.music.tanda_generation {
        tandas::generation_dialog(app, form, layers);
    }
    if let Some(form) = &app.music.add_to_tanda {
        tandas::picker_dialog(app, form, layers);
    }
    if let Some(deletion) = &app.music.tanda_deletion {
        tandas::card_delete_dialog(app, deletion, layers);
    }
    if let Some(removal) = &app.music.tanda_track_removal {
        tandas::remove_track_dialog(app, removal, layers);
    }
    track_details_overlay(app, layers);
    import_dialog(app, layers);
    confirmation_dialog(app, layers);
    if let Some(form) = &app.music.track_form {
        track_edit::dialog(app, form, cx, layers);
    }
    if let Some(form) = &app.music.bulk_track_form {
        track_edit::bulk::dialog(app, form, ui::compact_sections(cx), layers);
    }
}

fn track_menu(app: &App, layers: &mut Vec<El>) {
    let Some(target) = app.music.track_menu else {
        return;
    };
    let Ok((db, settings)) = &app.catalog else { return };
    let entry = target.broadcast_entry(app);
    let preview = if target == TrackMenu::Preview {
        let Some(preview) = app.audio.preview_track() else { return };
        Some(preview)
    } else {
        None
    };
    let preview_music = preview.and_then(|(track, path)| preview_music_track(db, track, path));
    let recording = if let Some((track, _)) = preview {
        preview_music.or_else(|| {
            db.tracks
                .iter()
                .chain(&db.music_tracks)
                .find(|item| item.id == track.id)
        })
    } else {
        let Some(recording) = target.recording(db, entry) else { return };
        Some(recording)
    };
    let is_local = preview.is_some()
        || entry.is_some()
        || recording.is_some_and(|track| match target {
            TrackMenu::Catalog(_) => app.discovery_has_file(track.id),
            _ => track.is_local,
        });
    let library_track = match target {
        TrackMenu::Music { .. } => recording,
        TrackMenu::Tanda { track, .. } => db.music_tracks.iter().find(|item| item.id == track),
        _ => preview_music,
    };
    let can_manage = match target {
        TrackMenu::Tanda { .. } | TrackMenu::Preview => library_track.is_some(),
        _ => true,
    };
    let lang = app.language();
    let mut menu = Menu::new(target.key())
        .label(lang.tr("Track actions", "Actions de la piste", "Acciones del tema"))
        .open(true)
        .placement(if preview.is_some() {
            Placement::TopEnd
        } else {
            Placement::BottomEnd
        })
        .on_close(|s: &mut App| s.music.track_menu = None);
    let current = entry.is_some_and(|entry| app.audio.broadcast.current() == Some(entry.id));
    if let Some(entry) = entry {
        let (id, cortina) = (entry.id, entry.cortina);
        menu = menu.item(
            MenuItem::new(if cortina {
                lang.tr(
                    "Unmark cortina",
                    "Retirer le marqueur cortina",
                    "Desmarcar cortina",
                )
            } else {
                lang.tr(
                    "Mark as cortina",
                    "Marquer comme cortina",
                    "Marcar como cortina",
                )
            })
            .key("broadcast-cortina")
            .icon(&CORTINA_MARKER_ICON)
            .on_select(move |app: &mut App| {
                app.music.track_menu = None;
                crate::broadcast_ui::edit_queue(app, crate::broadcast::Edit::Cortina(id, !cortina));
            }),
        );
        if !current {
            menu = menu.item(
                MenuItem::new(lang.tr(
                    "Remove from Broadcast",
                    "Retirer de la diffusion",
                    "Quitar de la difusión",
                ))
                .key("broadcast-remove")
                .icon(&REMOVE_FROM_LIST_ICON)
                .on_select(move |app: &mut App| {
                    app.music.track_menu = None;
                    if app.audio.broadcast.current() != Some(id) {
                        app.audio.broadcast.pending_removal =
                            Some(crate::broadcast::Removal::Track(id));
                    }
                }),
            );
        }
        menu = menu.separator();
    }
    if is_local {
        let tango_row = app.active_tab == Tab::Music && matches!(target, TrackMenu::Music { .. });
        if let Some(track) = library_track {
            let id = track.id;
            menu = menu.item(
                MenuItem::new(tandas::add_track_label(lang))
                    .key("music-menu-add-tanda")
                    .icon(&PLAYLIST_ICON)
                    .on_select(move |app: &mut App| {
                        app.music.track_menu = None;
                        tandas::open_add_track(app, id);
                    }),
            );
            if tango_row && !track.is_cortina {
                menu = menu.item(
                    MenuItem::new(tandas::create_label(lang))
                        .key("music-menu-create-tanda")
                        .icon(&ADD_ICON)
                        .on_select(move |app: &mut App| {
                            app.music.track_menu = None;
                            tandas::open(app, vec![id]);
                        }),
                );
            }
            menu = menu.separator();
        }
        menu = menu
            .item(
                MenuItem::new(lang.tr(
                    "Add to an existing playlist",
                    "Ajouter à une playlist existante",
                    "Añadir a una lista existente",
                ))
                .key("music-menu-add-existing")
                .icon(&PLAYLIST_ICON)
                .disabled(!can_manage || if app.active_tab.is_music_library() {
                    app.music.playlists_for(app.active_tab == Tab::Cortinas).next().is_none()
                } else {
                    app.music.playlists.items.is_empty()
                })
                .on_select(move |s| manage_track(s, target, TrackManagement::Add)),
            )
            .item(
                MenuItem::new(lang.tr(
                    "Create a playlist and add this track",
                    "Créer une playlist et y ajouter cette piste",
                    "Crear una lista y añadir este tema",
                ))
                .key("music-menu-create-playlist")
                .icon(&ADD_ICON)
                .disabled(!can_manage)
                .on_select(move |s| manage_track(s, target, TrackManagement::CreatePlaylist)),
            )
            .separator()
            .item(
                MenuItem::new(track_edit::label(lang))
                    .key("music-menu-edit-track")
                    .icon(&EDIT_ICON)
                    .disabled(!can_manage)
                    .on_select(move |s| manage_track(s, target, TrackManagement::Edit)),
            )
            .separator();
    }
    if let Some(recording) = recording.filter(|_| !matches!(target, TrackMenu::Catalog(_))) {
        for (service, url) in settings.listening_links(recording) {
            let (icon, label) = listening_action(service, lang);
            menu = menu.item(
                MenuItem::new(label)
                .key(format!("music-menu-{}", service.id()))
                .icon(icon)
                .on_select(move |app: &mut App| {
                    app.music.track_menu = None;
                    app.open_in_browser(&url);
                }),
            );
        }
    }
    if !is_local {
        if settings.listening_services().next().is_some() {
            menu.build(&app.menu_kit(), layers);
        }
        return;
    }
    menu = menu.item(
        MenuItem::new(lang.tr(
            "Open file location",
            "Ouvrir l’emplacement du morceau",
            "Abrir la ubicación del archivo",
        ))
        .key("music-menu-reveal")
        .icon(&FOLDER_ICON)
        .disabled(
            preview.is_none()
                && !recording.is_some_and(Track::can_find_file)
                && entry.and_then(|entry| entry.path.as_ref()).is_none(),
        )
        .on_select(move |s| manage_track(s, target, TrackManagement::Reveal)),
    );
    if matches!(target, TrackMenu::Broadcast(_)) || app.active_tab == Tab::Broadcast {
        menu.build(&app.menu_kit(), layers);
        return;
    }
    menu = menu.separator();
    let playlist_entry = target
        .music_row()
        .and_then(|row| Some((app.music.active?, app.music.results.get(row)?.entry?)))
        .or_else(|| {
            let (source, _) = preview?;
            let (playlist, id) = source.playlist_entry?;
            let active = app.music.active_playlist()?;
            if !app.active_tab.is_music_library() || active.id != playlist {
                return None;
            }
            let entry = active
                .tracks
                .iter()
                .find(|entry| entry.id == id && entry.track == source.id)?;
            Some((playlist, *entry))
        });
    if let Some((playlist, entry)) = playlist_entry {
        menu = menu.item(
            MenuItem::new(lang.tr(
                "Remove from playlist",
                "Retirer de la playlist",
                "Quitar de la lista",
            ))
            .key("music-menu-remove-track")
            .icon(&REMOVE_FROM_LIST_ICON)
            .on_select(move |s: &mut App| {
                s.music.track_menu = None;
                save(
                    s,
                    Edit::RemoveTracks {
                        playlist,
                        entries: &[entry],
                    },
                );
            }),
        );
    }
    let can_delete = match target {
        TrackMenu::Music { .. } | TrackMenu::Tanda { .. } | TrackMenu::Preview => {
            library_track.is_some_and(has_absolute_file)
        }
        _ => recording.is_some_and(Track::can_find_file),
    };
    menu.item(
        MenuItem::new(if can_delete && library_track.is_some_and(|t| !t.alternate_files.is_empty()) {
            lang.tr("Choose a version to delete", "Choisir la version à supprimer", "Elegir la versión que se eliminará")
        } else if can_delete {
            lang.tr(
                "Delete track and file",
                "Supprimer le morceau et son fichier",
                "Eliminar el tema y su archivo",
            )
        } else {
            lang.tr(
                "Cannot delete: file path unknown",
                "Suppression indisponible : chemin du fichier inconnu",
                "No se puede eliminar: ruta desconocida",
            )
        })
        .key("music-menu-delete-track")
        .icon(&TRASH_ICON)
        .danger(true)
        .disabled(!can_delete)
        .on_select(move |s| manage_track(s, target, TrackManagement::Delete)),
    )
    .build(&app.menu_kit(), layers);
}

fn manage_track(app: &mut App, target: TrackMenu, action: TrackManagement) {
    app.music.track_menu = None;
    let Ok((db, settings)) = &app.catalog else { return };
    if target == TrackMenu::Preview {
        let Some((preview, path)) = app.audio.preview_track() else {
            return;
        };
        if matches!(action, TrackManagement::Reveal) {
            let path = path.to_owned();
            app.audio.reveal(&path, settings.language());
        } else if let Some(track) = preview_music_track(db, preview, path) {
            apply_track_action(app, track.id, action);
        }
        return;
    }
    if let Some(entry) = target.broadcast_entry(app) {
        if let Some(path) = &entry.path {
            if matches!(action, TrackManagement::Reveal) {
                let path = path.clone();
                app.audio.reveal(&path, settings.language());
                return;
            }
            if let Some(id) = db
                .music_tracks
                .iter()
                .find(|track| track.file_path.as_ref() == Some(path) || track.version.copy.as_ref()==Some(path))
                .map(|track| track.id)
            {
                apply_track_action(app, id, action);
                return;
            }
        }
        if !matches!(action, TrackManagement::Reveal) {
            let lang = settings.language();
            app.error = Some((
                lang.tr("Local recording unavailable", "Enregistrement local indisponible", "Grabación local no disponible"),
                lang.tr(
                    "This version is not in Music. Scan your library in Settings or save the Broadcast as a playlist.",
                    "Cette version n’est pas dans Musique. Scannez la bibliothèque dans les paramètres ou enregistrez la diffusion comme playlist.",
                    "Esta versión no está en Música. Escanea tu biblioteca o guarda la difusión como lista.",
                ).into(),
            ));
            return;
        }
    }
    let Some(recording) = target
        .recording(db, target.broadcast_entry(app))
        .filter(|track| match target {
            TrackMenu::Catalog(_) => app.discovery_has_file(track.id),
            _ => track.is_local,
        })
    else {
        return;
    };
    if matches!(target, TrackMenu::Music { .. })
        || matches!(target, TrackMenu::Tanda { .. })
            && db.music_tracks.iter().any(|track| track.id == recording.id)
    {
        if matches!(action, TrackManagement::Edit) {
            let list = match target {
                TrackMenu::Music { row, .. } => app.music.playlist_entry(row)
                    .map(|(playlist, entry)| track_edit::TrackList::Playlist { playlist, entry }),
                TrackMenu::Tanda { tanda, row, .. } => Some(track_edit::TrackList::Tanda { tanda, row }),
                _ => None,
            };
            if let Some(list) = list {
                track_edit::open_from_list(app, recording.id, list);
                return;
            }
        }
        apply_track_action(app, recording.id, action);
        return;
    }
    let lang = settings.language();
    let label = lang.tr(
        "Local recording unavailable",
        "Enregistrement local indisponible",
        "Grabación local no disponible",
    );
    match library::music_versions(settings, db, recording.id) {
        Ok(versions) => match versions.as_slice() {
            [id] => apply_track_action(app, *id, action),
            [] if matches!(action, TrackManagement::Reveal) => {
                app.audio.reveal_track(settings, db, recording);
            }
            [] => {
                let message = lang.tr(
                    "No matching file in Music. Scan your music library in Settings.",
                    "Aucun fichier correspondant dans Musique. Scannez votre bibliothèque dans les paramètres.",
                    "No hay un archivo correspondiente en Música. Escanea tu biblioteca en los ajustes.",
                );
                app.error = Some((label, message.into()));
            }
            _ => app.music.track_versions = Some((action, versions)),
        },
        Err(error) => app.error = Some((label, error.to_string())),
    }
}

pub(crate) fn append_discovery_track(app: &mut App, versions: Vec<i64>) {
    match versions.as_slice() {
        [] => {}
        [id] => tandas::open_add_track(app, *id),
        _ => app.music.track_versions = Some((TrackManagement::AppendToTanda, versions)),
    }
}

fn apply_track_action(app: &mut App, id: i64, action: TrackManagement) {
    match action {
        TrackManagement::AppendToTanda => tandas::open_add_track(app, id),
        TrackManagement::Add => app.music.open_add_dialog(MusicDialog::AddTrack(id)),
        TrackManagement::CreatePlaylist => {
            app.music.open_creation(MusicDialog::NewPlaylist {
                track: Some(id),
                folder: None,
            });
        }
        TrackManagement::Edit => track_edit::open(app, id),
        TrackManagement::Reveal | TrackManagement::Delete => {
            let Ok((db, settings)) = &app.catalog else { return };
            let Some(track) = db.music_tracks.iter().find(|track| track.id == id) else {
                return;
            };
            if matches!(action, TrackManagement::Reveal) {
                app.audio.reveal_track(settings, db, track);
            } else if let Some(path) = track.file_path.as_ref().filter(|path| path.is_absolute()) {
                let files = vec![(id, path.clone())];
                prepare_track_deletion(app, files);
            }
        }
    }
}

fn track_version_dialog(app: &App, layers: &mut Vec<El>) {
    let (Some((action, versions)), Ok((db, _))) = (&app.music.track_versions, &app.catalog) else {
        return;
    };
    let action = *action;
    let kit = &app.dialog_kit();
    let lang = app.language();
    let choices = versions.iter().filter_map(|&id| {
        let track = db.music_tracks.iter().find(|track| track.id == id)?;
        let path = track.file_path.as_ref()?;
        let label = path.to_string_lossy();
        Some(
            ui::action(&label)
                .variant(ButtonVariant::Ghost)
                .help(label.as_ref())
                .on_press(move |s: &mut App| {
                    s.music.track_versions = None;
                    apply_track_action(s, id, action);
                })
                .build(kit)
                .key(format!("music-version-{id}"))
                .w_full()
                .justify_start(),
        )
    });
    let viewport = col()
        .key("music-versions-scroll")
        .min_h(0.0)
        .grow(1.0)
        .padding(12.0)
        .gap(6.0)
        .scroll(ScrollSpec::default())
        .children(choices);
    Dialog::new(
        "music-track-versions",
        lang.tr("Choose a file", "Choisir un fichier", "Elegir un archivo"),
    )
    .open(true)
    .width(540.0)
    .close_label(lang.close())
    .on_close(|s: &mut App| s.music.track_versions = None)
    .child(kit.scroll_bar(viewport).grow(1.0).min_h(0.0))
    .build(kit, layers);
}

fn confirm_deletion(app: &mut App, deletion: &Deletion) {
    match deletion {
        Deletion::Playlist(id) => {
            if save(app, Edit::DeletePlaylist(*id)) {
                app.music.close_dialog();
            }
        }
        Deletion::Folder(id) => {
            if save(app, Edit::DeleteFolder(*id)) {
                app.music.close_dialog();
            }
        }
        Deletion::Tracks(tracks, _) => {
            let lang = app.language();
            let heading = if tracks.len() == 1 {
                lang.tr(
                    "Could not delete the track",
                    "Impossible de supprimer le morceau",
                    "No se pudo eliminar el tema",
                )
            } else {
                lang.tr(
                    "Could not delete the tracks",
                    "Impossible de supprimer les morceaux",
                    "No se pudieron eliminar los temas",
                )
            };
            if tracks.iter().any(|(_, path)| app.karaoke.queued_original(path)) {
                app.music.close_dialog();
                app.error = Some((heading, lang.tr(
                    "A selected track is in the karaoke queue.",
                    "Un morceau sélectionné est dans la file de création des karaokés.",
                    "Un tema seleccionado está en la cola de karaoke.",
                ).into()));
                return;
            }
            let broadcast = &app.audio.broadcast;
            let is_playing = broadcast.entries.iter().any(|entry| {
                Some(entry.id) == broadcast.current()
                    && tracks.iter().any(|(id, path)| {
                        entry.track == *id
                            || entry.path.as_ref().is_some_and(|playing| {
                                playing == path
                                    || playing.canonicalize().is_ok_and(|playing| {
                                        path.canonicalize().is_ok_and(|path| path == playing)
                                    })
                            })
                    })
            });
            if is_playing {
                app.music.close_dialog();
                app.error = Some((
                    heading,
                    lang.tr(
                        "This track is currently playing in Broadcast.",
                        "Ce morceau est en cours de diffusion.",
                        "Este tema se está reproduciendo en Difusión.",
                    )
                    .into(),
                ));
                return;
            }
            let Ok((catalog, settings)) = &mut app.catalog else {
                return;
            };
            let count = tracks.len();
            match settings.delete_music_tracks(tracks) {
                Ok((playlists, tracks, warning)) => {
                    app.karaoke.refresh_versions();
                    catalog.music_tracks = tracks;
                    app.audio.broadcast.refresh(settings);
                    app.music.playlists = playlists;
                    app.music.invalidate();
                    app.music.clear_selection();
                    app.music.close_dialog();
                    tandas::load(app);
                    app.discovery_files_changed();
                    if let Some(message) = warning {
                        app.error = Some((
                            lang.tr(
                                "Tracks removed; some files could not be moved to the Trash",
                                "Morceaux retirés ; certains fichiers n’ont pas pu être mis à la corbeille",
                                "Se quitaron los temas; algunos archivos no se pudieron mover a la papelera",
                            ),
                            message,
                        ));
                    } else if count > 0 {
                        let label = if count == 1 {
                            lang.tr("track deleted", "morceau supprimé", "tema eliminado")
                        } else {
                            lang.tr("tracks deleted", "morceaux supprimés", "temas eliminados")
                        };
                        app.notify(format!("{count} {label}"));
                    }
                }
                Err(error) => {
                    app.error = Some((heading, error.to_string()));
                }
            }
        }
    }
}

pub(crate) fn prepare_track_deletion(app: &mut App, files: Vec<(i64, PathBuf)>) {
    if let [(id, _)] = files.as_slice() {
        if app.catalog.as_ref().ok().and_then(|(c, _)| c.find_track(*id))
            .is_some_and(|t| !t.alternate_files.is_empty() && crate::versions::eligible(t))
        {
            track_edit::open_versions(app, *id);
            return;
        }
    }
    let ids = files.iter().map(|(id, _)| *id).collect();
    if let Some(lines) = track_memberships(app, &ids, true) {
        app.music.confirmation = Some(Deletion::Tracks(files, lines));
    }
}

pub(crate) fn track_memberships(app: &mut App, ids: &HashSet<i64>, deleting: bool) -> Option<Vec<String>> {
    // Both dialogs can open before the user has visited the Tandas or Music tab.
    tandas::load(app);
    if app.error.is_some() {
        return None;
    }
    let (_, settings) = app.catalog.as_mut().ok()?;
    let playlists = match settings.playlists() {
        Ok(playlists) => playlists,
        Err(error) => {
            playlist_error(app, error);
            return None;
        }
    };
    let lang = app.language();
    let mut lines = Vec::new();
    for tanda in &app.music.tandas {
        if tanda.tracks().iter().any(|id| ids.contains(id)) {
            let name = tanda.membership_label(lang);
            let suffix = if deleting && tanda.tracks().iter().all(|id| ids.contains(id)) {
                lang.tr(" (will be deleted)", " (sera supprimée)", " (se eliminará)")
            } else {
                ""
            };
            let label = lang.tr("Tanda:", "Tanda :", "Tanda:");
            lines.push(format!("{label} {name}{suffix}"));
        }
    }
    for playlist in &playlists.items {
        if playlist.tracks.iter().any(|entry| ids.contains(&entry.track)) {
            let label = lang.tr("Playlist:", "Playlist :", "Lista:");
            lines.push(format!("{label} {}", playlist.name));
        }
    }
    Some(lines)
}

pub(crate) fn membership_summary(lines: &[String], kit: &Kit) -> Option<El> {
    (!lines.is_empty()).then(|| {
        col()
            .w_full()
            .padding(12.0)
            .gap(10.0)
            .radius(6.0)
            .fill(kit.c.layer_01)
            .children(lines.iter().map(|line| {
                ui::copy(line, kit)
                    .font(TextStyle::new(17.0, 680.0).lh(23.0))
                    .color(kit.c.text_base)
                    .wrap_anywhere()
            }))
    })
}

fn confirmation_dialog(app: &App, layers: &mut Vec<El>) {
    let Some(deletion) = app.music.confirmation.clone() else {
        return;
    };
    let kit = &app.dialog_kit();
    let lang = app.language();
    let (title, message, target) = match &deletion {
        Deletion::Playlist(id) => (
            lang.tr("Delete playlist?", "Supprimer la playlist ?", "¿Eliminar la lista?"),
            lang.tr(
                "The tracks and their files will stay in your library.",
                "Les morceaux et leurs fichiers resteront dans votre bibliothèque.",
                "Los temas y sus archivos se conservarán en tu biblioteca.",
            ),
            app.music.playlists.items.iter().find(|p| p.id == *id)
                .map(|p| p.name.clone()).unwrap_or_default(),
        ),
        Deletion::Folder(id) => (
            lang.tr("Delete folder?", "Supprimer le dossier ?", "¿Eliminar la carpeta?"),
            lang.tr(
                "Subfolders and playlists that are only in this folder will move up one level.",
                "Les sous-dossiers et les playlists rangées uniquement ici remonteront d’un niveau.",
                "Las subcarpetas y las listas guardadas solo aquí subirán un nivel.",
            ),
            app.music.playlists.folders.iter().find(|folder| folder.id == *id)
                .map(|folder| folder.name.clone()).unwrap_or_default(),
        ),
        Deletion::Tracks(tracks, lines) if tracks.len() == 1 => (
            lang.tr("Delete track and file?", "Supprimer le morceau et son fichier ?", "¿Eliminar el tema y su archivo?"),
            if lines.is_empty() {
                lang.tr(
                    "The file and any associated karaoke files will move to the Trash. This track is in no tandas or playlists.",
                    "Le fichier et ses éventuels fichiers de karaoké seront mis à la corbeille. Ce morceau ne figure dans aucune tanda ni playlist.",
                    "El archivo y los archivos de karaoke asociados se moverán a la papelera. El tema no figura en ninguna tanda ni lista.",
                )
            } else {
                lang.tr(
                    "The file and any associated karaoke files will move to the Trash. The track will be removed from:",
                    "Le fichier et ses éventuels fichiers de karaoké seront mis à la corbeille. Le morceau sera retiré de :",
                    "El archivo y los archivos de karaoke asociados se moverán a la papelera. El tema se quitará de:",
                )
            },
            tracks[0].1.display().to_string(),
        ),
        Deletion::Tracks(tracks, _) => (
            lang.tr("Delete tracks and files?", "Supprimer les morceaux et leurs fichiers ?", "¿Eliminar los temas y sus archivos?"),
            lang.tr(
                "The files and associated karaoke files will move to the Trash. Tracks will be removed from all playlists and tandas. Any tanda left empty will be deleted.",
                "Les fichiers et les karaokés associés seront mis à la corbeille. Les morceaux seront retirés de toutes les playlists et tandas. Les tandas ainsi vidées seront supprimées.",
                "Los archivos y los karaokes asociados se moverán a la papelera. Los temas se quitarán de todas las listas y tandas. Las tandas que queden vacías se eliminarán.",
            ),
            format!("{} {}", tracks.len(), ui::recording_unit(lang, tracks.len())),
        ),
    };
    let details = if let Deletion::Tracks(_, lines) = &deletion {
        let list = col().key("music-delete-details").gap(12.0)
            .max_h(260.0).scroll(ScrollSpec::default())
            .children(membership_summary(lines, kit))
            .child(ui::copy(target, kit).wrap_anywhere());
        kit.scroll_bar(list)
    } else {
        ui::copy(target, kit)
    };
    Dialog::new("music-confirm-delete", title)
        .open(true)
        .fit()
        .description(message)
        .close_label(lang.close())
        .on_close(|s: &mut App| s.music.close_dialog())
        .child(
            col()
                .padding(12.0)
                .gap(12.0)
                .child(details)
                .child(
                    row()
                        .justify_end()
                        .gap(8.0)
                        .child(
                            ui::action(lang.cancel())
                                .on_press(|s: &mut App| s.music.close_dialog())
                                .build(kit)
                                .key("music-delete-cancel"),
                        )
                        .child(
                            ui::action(lang.tr("Delete", "Supprimer", "Eliminar"))
                                .variant(ButtonVariant::Danger)
                                .on_press(move |s: &mut App| confirm_deletion(s, &deletion))
                                .build(kit)
                                .no_press_on_return()
                                .key("music-delete-confirm"),
                        ),
                ),
        )
        .build(kit, layers);
}

fn playlist_search_label(lang: Language) -> &'static str {
    lang.tr(
        "Search playlists…",
        "Rechercher une playlist…",
        "Buscar listas…",
    )
}

fn playlist_name_matches(name: &str, words: &[String]) -> bool {
    if words.is_empty() {
        return true;
    }
    let name = catalog::key(name);
    words.iter().all(|word| name.contains(word))
}

fn import_dialog(app: &App, layers: &mut Vec<El>) {
    if let Some(pending) = &app.music.pending_import {
        let lang = app.language();
        Dialog::new("music-import-working", import_label(lang))
            .open(true)
            .fit()
            .close_disabled(true)
            .click_outside(false)
            .description(pending.progress)
            .build(&app.dialog_kit(), layers);
        return;
    }
    let Some(state) = &app.music.import_dialog else {
        return;
    };
    let kit = &app.dialog_kit();
    let lang = app.language();
    let close = |s: &mut App| s.music.import_dialog = None;
    match state {
        ImportDialog::MissingFiles(files) => {
            let paths = col()
                .key("music-import-missing-paths")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .padding(12.0)
                .gap(8.0)
                .scroll(ScrollSpec::default())
                .children(files.iter().map(|path| {
                    ui::copy(path, kit).wrap_anywhere().color(kit.c.danger.fg)
                }));
            Dialog::new(
                "music-import-missing-files",
                lang.tr(
                    "Files missing from the import",
                    "Fichiers introuvables à l’import",
                    "Archivos no encontrados al importar",
                ),
            )
            .open(true)
            .description(lang.tr(
                "The playlists were imported. Use Missing files in Settings → Management to find and reconnect the files below.",
                "L’import est terminé. Utilisez la section Fichiers manquants dans Réglages → Gestion pour retrouver et rattacher les fichiers ci-dessous.",
                "La importación ha terminado. Usa Archivos faltantes en Ajustes → Gestión para encontrar y volver a vincular los archivos de abajo.",
            ))
            .close_label(lang.close())
            .on_close(close)
            .child(kit.scroll_bar(paths).grow(1.0).min_h(0.0))
            .child(
                row()
                    .padding(12.0)
                    .gap(8.0)
                    .flex_wrap()
                    .justify_end()
                    .child(
                        ui::action(lang.close())
                            .on_press(close)
                            .build(kit)
                            .key("music-import-missing-close"),
                    )
                    .child(
                        ui::action(lang.tr(
                            "Open Management settings",
                            "Ouvrir les réglages de gestion",
                            "Abrir los ajustes de gestión",
                        ))
                        .variant(ButtonVariant::Submit)
                        .on_press_tx(|app: &mut App, tx| {
                            app.open_settings_section(Some(
                                crate::reference_ui::SettingsSection::Management,
                            ));
                            tx.scroll_into_view("repair-check");
                        })
                        .build(kit)
                        .default_button()
                        .key("music-import-missing-management"),
                    ),
            )
            .build(kit, layers);
        }
        ImportDialog::Source => {
            let actions = col()
                .w_full()
                .px(16.0)
                .pb(16.0)
                .gap(8.0)
                .child(
                    ui::action(lang.tr(
                        "Import a playlist file",
                        "Importer un fichier de playlist",
                        "Importar un archivo de lista",
                    ))
                    .on_press_tx(pick_playlist)
                    .build(kit)
                    .w_full()
                    .justify_start()
                    .key("music-import-file"),
                )
                .child(
                    ui::action(lang.tr(
                        "Import from Mixxx",
                        "Importer depuis Mixxx",
                        "Importar desde Mixxx",
                    ))
                    .on_press_tx(pick_mixxx_database)
                    .build(kit)
                    .w_full()
                    .justify_start()
                    .key("music-import-mixxx"),
                )
                .child(
                    ui::action(lang.tr(
                        "Import from VirtualDJ",
                        "Importer depuis VirtualDJ",
                        "Importar desde VirtualDJ",
                    ))
                    .on_press_tx(pick_virtual_dj_folder)
                    .build(kit)
                    .w_full()
                    .justify_start()
                    .key("music-import-virtual-dj"),
                )
                .child(
                    ui::action(lang.tr(
                        "Import from Traktor",
                        "Importer depuis Traktor",
                        "Importar desde Traktor",
                    ))
                    .on_press_tx(pick_traktor_file)
                    .build(kit)
                    .w_full()
                    .justify_start()
                    .key("music-import-traktor"),
                );
            #[cfg(target_os = "macos")]
            let actions = actions.child(
                ui::action(lang.tr(
                    "Import from Apple Music",
                    "Importer depuis Apple Music",
                    "Importar desde Apple Music",
                ))
                .on_press(pick_apple_music)
                .build(kit)
                .w_full()
                .justify_start()
                .key("music-import-apple-music"),
            );
            Dialog::new("music-import-source", import_label(lang))
                .open(true)
                .width(360.0)
                .fit()
                .description(lang.tr(
                    "Where are the playlists you want to import?",
                    "D’où voulez-vous importer les playlists ?",
                    "¿Desde dónde quieres importar las listas?",
                ))
                .close_label(lang.close())
                .on_close(close)
                .child(actions)
                .build(kit, layers);
        }
        ImportDialog::Playlists { source, selected, query, .. } => {
            let (key, title, empty_message) = match source {
                PlaylistSource::Mixxx(_) => (
                    "music-mixxx",
                    lang.tr("Mixxx playlists", "Playlists Mixxx", "Listas de Mixxx"),
                    lang.tr(
                        "No playlists were found in this Mixxx database.",
                        "Aucune playlist trouvée dans cette base Mixxx.",
                        "No se encontraron listas en esta base de datos de Mixxx.",
                    ),
                ),
                PlaylistSource::VirtualDj(_) => (
                    "music-virtual-dj",
                    lang.tr("VirtualDJ playlists", "Playlists VirtualDJ", "Listas de VirtualDJ"),
                    lang.tr(
                        "No VirtualDJ playlists were found in this folder.",
                        "Aucune playlist VirtualDJ trouvée dans ce dossier.",
                        "No se encontraron listas de VirtualDJ en esta carpeta.",
                    ),
                ),
                PlaylistSource::Traktor(_) => (
                    "music-traktor",
                    lang.tr("Traktor playlists", "Playlists Traktor", "Listas de Traktor"),
                    lang.tr(
                        "No regular playlists were found. Choose another NML file or export a playlist from Traktor.",
                        "Aucune playlist classique trouvée. Choisissez un autre fichier NML ou exportez une playlist depuis Traktor.",
                        "No se encontraron listas normales. Elige otro archivo NML o exporta una lista desde Traktor.",
                    ),
                ),
                #[cfg(target_os = "macos")]
                PlaylistSource::AppleMusic(_) => (
                    "music-apple-music",
                    lang.tr("Music playlists", "Playlists de Musique", "Listas de Música"),
                    lang.tr(
                        "No playlists were found in Music.",
                        "Aucune playlist trouvée dans Musique.",
                        "No se encontraron listas en Música.",
                    ),
                ),
            };
            let dialog = Dialog::new(key, title)
                .open(true)
                .close_label(lang.close())
                .on_close(close);
            let choices = source.choices();
            if choices.is_empty() {
                let retry = match source {
                    PlaylistSource::VirtualDj(_) => Some(
                        ui::action(lang.tr(
                            "Choose another folder",
                            "Choisir un autre dossier",
                            "Elegir otra carpeta",
                        ))
                        .on_press_tx(pick_virtual_dj_folder)
                        .build(kit)
                        .key("music-virtual-dj-choose-folder"),
                    ),
                    PlaylistSource::Traktor(_) => Some(
                        ui::action(lang.tr(
                            "Choose another NML file",
                            "Choisir un autre fichier NML",
                            "Elegir otro archivo NML",
                        ))
                        .on_press_tx(pick_traktor_file)
                        .build(kit)
                        .key("music-traktor-choose-file"),
                    ),
                    _ => None,
                };
                dialog
                    .fit()
                    .child(
                        col()
                            .padding(12.0)
                            .gap(8.0)
                            .child(ui::copy(empty_message, kit))
                            .children(retry.map(|action| row().justify_end().child(action))),
                    )
                    .build(kit, layers);
                return;
            }
            let search = playlist_search_label(lang);
            let all_selected = selected.len() == choices.len();
            let words = catalog::search_words(&query.text);
            let mut matches = choices
                .into_iter()
                .filter(|(_, name)| playlist_name_matches(name, &words))
                .peekable();
            let empty = matches.peek().is_none();
            let options = col()
                .w_full()
                .gap(4.0)
                .children(empty.then(|| {
                    ui::copy(lang.tr(
                        "No matching playlists.",
                        "Aucune playlist ne correspond à la recherche.",
                        "No hay listas que coincidan con la búsqueda.",
                    ), kit)
                    .key(format!("{key}-no-matches"))
                }))
                .children(matches.map(|(id, name)| {
                    let row_key = format!("{key}-playlist-{id}");
                    Checkbox::new(selected.contains(&id))
                        .label(name)
                        .on_toggle(move |s: &mut App| {
                            if let Some(ImportDialog::Playlists { selected, .. }) =
                                &mut s.music.import_dialog
                            {
                                if !selected.remove(&id) {
                                    selected.insert(id.clone());
                                }
                            }
                        })
                        .build(kit)
                        .key(row_key)
                        .w_full()
                }));
            let viewport = col()
                .key(format!("{key}-playlists"))
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .padding(12.0)
                .scroll(ScrollSpec::default())
                .child(options);
            let description = match source {
                #[cfg(target_os = "macos")]
                PlaylistSource::AppleMusic(_) => lang.tr(
                    "Select playlists to import. Tracks without a supported local file are skipped.",
                    "Sélectionnez les playlists à importer. Les morceaux sans fichier local pris en charge sont ignorés.",
                    "Selecciona las listas que quieres importar. Se omiten los temas sin un archivo local compatible.",
                ),
                _ => lang.tr(
                    "Select the playlists to import.",
                    "Sélectionnez les playlists à importer.",
                    "Selecciona las listas que quieres importar.",
                ),
            };
            dialog
                .description(description)
                .child(
                    col().padding(12.0).gap(8.0).child(
                        TextInput::new(query)
                            .label(search)
                            .placeholder(search)
                            .leading_icon(kit.glyph.search)
                            .width(None)
                            .on_edit(|s: &mut App| {
                                let Some(ImportDialog::Playlists { query, .. }) = &mut s.music.import_dialog else {
                                    unreachable!();
                                };
                                query
                            })
                            .build(&app.field_kit(kit, Role::Search))
                            .key(format!("{key}-search")),
                    ).child(
                        Checkbox::new(all_selected)
                            .label(lang.tr(
                                "Select all playlists",
                                "Tout sélectionner",
                                "Seleccionar todas las listas",
                            ))
                            .on_toggle(move |s: &mut App| {
                                if let Some(ImportDialog::Playlists { source, selected, .. }) =
                                    &mut s.music.import_dialog
                                {
                                    if all_selected {
                                        selected.clear();
                                    } else {
                                        selected.extend(source.choices().into_iter().map(|(id, _)| id));
                                    }
                                }
                            })
                            .build(kit)
                            .key(format!("{key}-select-all")),
                    ),
                )
                .child(kit.scroll_bar(viewport).grow(1.0).min_h(0.0))
                .child(
                    row()
                        .padding(12.0)
                        .gap(8.0)
                        .justify_end()
                        .child(ui::action(lang.cancel()).on_press(close).build(kit))
                        .child(
                            ui::action(lang.tr("Import", "Importer", "Importar"))
                                .variant(ButtonVariant::Submit)
                                .disabled(selected.is_empty())
                                .on_press(import_selected_playlists)
                                .build(kit)
                                .default_button()
                                .key(format!("{key}-confirm")),
                        ),
                )
                .build(kit, layers);
        }
    }
}

fn playlist_folder_field(app: &App, playlist: &Playlist, kit: &Kit, layers: &mut Vec<El>) -> El {
    let lang = app.language();
    let label = lang.tr("Folder", "Dossier", "Carpeta");
    let current = match playlist.folders.as_slice() {
        [] => Some(FolderChoice::Root),
        [id] => Some(FolderChoice::Existing(*id)),
        _ => None,
    };
    let mut options = Vec::new();
    if current.is_none() {
        options.push((
            None,
            lang.tr(
                "Keep current folders",
                "Conserver les dossiers actuels",
                "Conservar las carpetas actuales",
            )
            .to_owned(),
        ));
    }
    options.extend([
        (
            Some(FolderChoice::Root),
            lang.tr("No folder", "Sans dossier", "Sin carpeta")
                .to_owned(),
        ),
        (
            Some(FolderChoice::Create),
            lang.tr("New folder", "Nouveau dossier", "Nueva carpeta")
                .to_owned(),
        ),
    ]);
    let folders: HashMap<_, _> = app
        .music
        .playlists
        .folders
        .iter()
        .filter(|folder| folder.is_cortina == playlist.is_cortina)
        .map(|folder| (folder.id, folder))
        .collect();
    let mut destinations: Vec<_> = folders
        .values()
        .map(|folder| {
            let mut path = vec![folder.name.as_str()];
            let mut visited = HashSet::from([folder.id]);
            let mut parent = folder.parent;
            while let Some(ancestor) = parent
                .filter(|id| visited.insert(*id))
                .and_then(|id| folders.get(&id))
            {
                path.push(ancestor.name.as_str());
                parent = ancestor.parent;
            }
            path.reverse();
            (folder.id, path.join(" / "))
        })
        .collect();
    destinations.sort_by_cached_key(|(id, path)| (path.to_lowercase(), *id));
    options.extend(
        destinations
            .into_iter()
            .map(|(id, path)| (Some(FolderChoice::Existing(id)), path)),
    );
    let selected = app.music.playlist_folder.or(current);
    let index = options.iter().position(|(choice, _)| *choice == selected);
    let (choices, labels): (Vec<_>, Vec<_>) = options.into_iter().unzip();
    col()
        .gap(6.0)
        .child(
            text(label)
                .font(kit.ty.ui)
                .color(kit.c.text_base)
                .a11y_hidden(),
        )
        .child(
            ui::select(
                app,
                PLAYLIST_FOLDER_SELECT,
                label,
                labels,
                index,
                label,
                move |s, index| {
                    s.music.playlist_folder =
                        choices[index].filter(|choice| Some(*choice) != current);
                },
            )
            .appearance(SelectAppearance::Field)
            .fill()
            .menu_width(PLAYLIST_EDIT_WIDTH - 2.0 * MUSIC_EDIT_PADDING)
            .build(kit, layers),
        )
}

fn add_playlist_options(app: &App, playlists: &[&Playlist], kind: MusicDialog, tracks: &[i64]) -> El {
    let kit = &app.dialog_kit();
    col().w_full().gap(3.0).children(playlists.iter().map(|p| {
        let playlist = p.id;
        let ids: HashSet<_> = p.tracks.iter().map(|entry| entry.track).collect();
        let contains = tracks.iter().all(|track| ids.contains(track));
        sidebar_button(
            &p.name,
            if contains { kit.glyph.check } else { &PLAYLIST_ICON },
            false,
            false,
        )
        .disabled(contains)
        .on_press(move |s: &mut App| {
            let tracks: Vec<_> = match kind {
                MusicDialog::AddTrack(track) => vec![track],
                _ => s.music.dialog_tracks.clone().unwrap_or_else(|| s.music.selected_ids()),
            };
            if !tracks.is_empty()
                && save(
                    s,
                    Edit::AddTracks {
                        playlist,
                        tracks: &tracks,
                    },
                )
            {
                if matches!(kind, MusicDialog::AddSelection) && s.music.dialog_tracks.is_none() {
                    s.music.clear_selection();
                }
                s.music.close_dialog();
            }
        })
        .build(kit)
        .key(format!("music-add-to-{playlist}"))
        .w_full()
        .justify_start()
        .h(PLAYLIST_ROW_HEIGHT)
    }))
}

fn playlist_icon_field(app: &App, kit: &Kit) -> El {
    icon_field(
        kit,
        app.language(),
        app.music.playlist_icon.as_deref(),
        &PLAYLIST_ICON,
        "playlist-icon",
        |s, id| s.music.playlist_icon = id,
    )
}

pub(crate) fn custom_icon(id: Option<&str>, default: &'static Icon) -> &'static Icon {
    let option = playlist_icon(id);
    option.id.map_or(default, |_| option.glyph)
}

pub(crate) fn icon_field(
    kit: &Kit,
    lang: Language,
    value: Option<&str>,
    default: &'static Icon,
    key: &'static str,
    choose: impl Fn(&mut App, Option<String>) + Copy + 'static,
) -> El {
    let label = lang.tr("Icon", "Icône", "Icono");
    let current = playlist_icon(value);
    col()
        .w_full()
        .gap(6.0)
        .child(
            text(format!("{label} · {}", current.label(lang)))
                .font(kit.ty.ui)
                .color(kit.c.text_base)
                .a11y_hidden(),
        )
        .child(
            row()
                .w_full()
                .max_w(388.0)
                .gap(4.0)
                .flex_wrap()
                .role("group")
                .label(label)
                .children(PLAYLIST_ICONS.iter().map(|option| {
                    let id = option.id;
                    let selected = id == current.id;
                    IconButton::new(id.map_or(default, |_| option.glyph))
                        .control_size(ControlSize::Regular)
                        .variant(if selected {
                            IconButtonVariant::Submit
                        } else {
                            IconButtonVariant::Neutral
                        })
                        .help(option.label(lang))
                        .on_press(move |s: &mut App| choose(s, id.map(str::to_owned)))
                        .build(kit)
                        .role("toggle")
                        .checked(selected)
                        .key(format!("{key}-{}", id.unwrap_or("default")))
                })),
        )
}

fn dialog(app: &App, layers: &mut Vec<El>) {
    let Some(kind) = app.music.dialog else { return };
    let kit = &app.dialog_kit();
    let lang = app.language();
    let dialog = Dialog::new("music-edit", playlist_dialog_label(lang, kind))
        .open(true)
        .width(match kind {
            MusicDialog::EditPlaylist(_) => PLAYLIST_EDIT_WIDTH,
            MusicDialog::AddTrack(_) | MusicDialog::AddSelection => 600.0,
            MusicDialog::NewPlaylist { .. } | MusicDialog::SaveBroadcast => 420.0,
            _ => 400.0,
        })
        .close_label(lang.close())
        .on_close(|s: &mut App| {
            if s.open_select == Some(PLAYLIST_FOLDER_SELECT) {
                s.open_select = None;
            }
            s.music.close_dialog();
        });
    if matches!(kind, MusicDialog::AddTrack(_) | MusicDialog::AddSelection) {
        let bulk = matches!(kind, MusicDialog::AddSelection);
        let tracks: Vec<_> = match kind {
            MusicDialog::AddTrack(track) => vec![track],
            _ => app.music.dialog_tracks.clone().unwrap_or_else(|| app.music.selected_ids()),
        };
        let is_cortina = playlist_kind(app, tracks.first().copied());
        let search = playlist_search_label(lang);
        let words = catalog::search_words(&app.music.add_playlist_query.text);
        let excluded = if bulk && app.music.dialog_tracks.is_none() { app.music.active } else { None };
        let tree = PlaylistTree::new(&app.music, is_cortina, excluded);
        let root = tree.root(&words);
        let groups = if tree.playlists.is_empty() {
            Vec::new()
        } else {
            tree.groups(app, &words, PlaylistTreeMode::Add { kind, tracks: &tracks })
        };
        let empty = root.is_empty() && groups.is_empty();
        let options = col()
            .w_full()
            .gap(3.0)
            .pr(5.0)
            .children(empty.then(|| {
                let message = if words.is_empty() {
                    lang.tr(
                        "No playlists available.",
                        "Aucune playlist disponible.",
                        "No hay listas disponibles.",
                    )
                } else {
                    lang.tr(
                        "No matching playlists.",
                        "Aucune playlist ne correspond à la recherche.",
                        "No hay listas que coincidan con la búsqueda.",
                    )
                };
                ui::copy(message, kit).key("music-add-no-matches")
            }))
            .children(groups)
            .child(add_playlist_options(app, &root, kind, &tracks));
        let viewport = col()
            .key("music-choose-playlist")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .padding(12.0)
            .scroll(ScrollSpec::default())
            .child(options);
        let search = TextInput::new(&app.music.add_playlist_query)
            .label(search)
            .placeholder(search)
            .leading_icon(kit.glyph.search)
            .width(None)
            .on_edit(|s: &mut App| &mut s.music.add_playlist_query)
            .on_change(|_: &mut App, tx| {
                tx.scroll_to_instant("music-choose-playlist", 0.0, 0.0)
            })
            .build(&app.field_kit(kit, Role::Search))
            .key("music-add-playlist-search");
        dialog
            .fit()
            .child(
                col()
                    .w_full()
                    .h(480.0)
                    .shrink()
                    .min_h(0.0)
                    .child(row().padding(12.0).pb(0.0).gap(8.0).center_y().flex_wrap()
                        .child(search.grow(1.0).min_w(130.0).shrink())
                        .child(ui::action(lang.tr("New playlist", "Nouvelle playlist", "Nueva lista"))
                            .icon(&ADD_ICON)
                            .on_press(move |app: &mut App| {
                                let tab = if is_cortina { Tab::Cortinas } else { Tab::Music };
                                create_playlist_with_tracks(app, tracks.clone(), tab);
                            })
                            .build(kit)
                            .key("music-add-new-playlist")))
                    .child(kit.scroll_bar(viewport).grow(1.0).shrink().min_h(0.0)),
            )
            .build(kit, layers);
    } else {
        let submit = move |s: &mut App| {
            let name = s.music.name.text.trim().to_owned();
            if name.is_empty() {
                return;
            }
            let description = s.music.description.text.trim().to_owned();
            let description = (!description.is_empty()).then_some(description.as_str());
            let icon = s.music.playlist_icon.clone();
            let icon = icon.as_deref();
            let folder_name = s.music.playlist_folder_name.text.trim().to_owned();
            let initial_tracks;
            let edit = match kind {
                MusicDialog::SaveBroadcast => {
                    let Ok((catalog, settings)) = &mut s.catalog else {
                        return;
                    };
                    match settings.save_broadcast_playlist(&name, description, icon) {
                        Ok((playlists, id, tracks)) => {
                            catalog.music_tracks = tracks;
                            s.music.playlists = playlists;
                            let search = s.music.search_mut(Tab::Music);
                            search.query.clear();
                            search.playlist_query.clear();
                            s.music.select(Some(id));
                            s.music.close_dialog();
                            let title = s.language().tr(
                                "Playlist saved", "Playlist enregistrée", "Lista guardada",
                            );
                            s.audio.operation_notices.push(title, Some(name));
                        }
                        Err(error) => {
                            s.error = Some((
                                playlist_dialog_label(s.language(), kind),
                                error.to_string(),
                            ));
                        }
                    }
                    return;
                }
                MusicDialog::NewFolder(parent) => Edit::CreateFolder {
                    name: &name,
                    is_cortina: s.active_tab == Tab::Cortinas,
                    parent,
                },
                MusicDialog::EditFolder(folder) => Edit::RenameFolder {
                    folder,
                    name: &name,
                },
                MusicDialog::NewPlaylist { track, folder } => {
                    initial_tracks = s.music.dialog_tracks.clone().unwrap_or_else(|| track.into_iter().collect());
                    Edit::CreatePlaylist {
                        name: &name,
                        description,
                        icon,
                        tracks: &initial_tracks,
                        is_cortina: if s.music.dialog_tracks.is_some() {
                            s.active_tab == Tab::Cortinas
                        } else {
                            playlist_kind(s, track)
                        },
                        folder,
                    }
                }
                MusicDialog::EditPlaylist(playlist) => Edit::UpdatePlaylist {
                    playlist,
                    name: &name,
                    description,
                    icon,
                    folder: match s.music.playlist_folder {
                        None => None,
                        Some(FolderChoice::Root) => Some(FolderEdit::Root),
                        Some(FolderChoice::Existing(id)) => Some(FolderEdit::Existing(id)),
                        Some(FolderChoice::Create) if folder_name.is_empty() => return,
                        Some(FolderChoice::Create) => Some(FolderEdit::Create(&folder_name)),
                    },
                },
                MusicDialog::AddTrack(_) | MusicDialog::AddSelection => return,
            };
            if save(s, edit) {
                s.music.close_dialog();
            }
        };
        let name = lang.tr("Name", "Nom", "Nombre");
        let description = lang.tr("Description", "Description", "Descripción");
        let label = if matches!(
            kind,
            MusicDialog::EditPlaylist(_) | MusicDialog::EditFolder(_) | MusicDialog::SaveBroadcast
        ) {
            lang.tr("Save", "Enregistrer", "Guardar")
        } else {
            lang.tr("Create", "Créer", "Crear")
        };
        let delete = match kind {
            MusicDialog::EditPlaylist(id) => Some((
                lang.tr(
                    "Delete playlist",
                    "Supprimer la playlist",
                    "Eliminar la lista",
                ),
                "music-delete-playlist",
                Deletion::Playlist(id),
            )),
            MusicDialog::EditFolder(id) => Some((
                lang.tr(
                    "Delete folder",
                    "Supprimer le dossier",
                    "Eliminar la carpeta",
                ),
                "music-delete-folder",
                Deletion::Folder(id),
            )),
            _ => None,
        };
        let mut folder_layers = Vec::new();
        let playlist = match kind {
            MusicDialog::EditPlaylist(id) => app.music.playlists.items.iter().find(|p| p.id == id),
            _ => None,
        };
        let creates_folder =
            playlist.is_some() && app.music.playlist_folder == Some(FolderChoice::Create);
        let folder_name = lang.tr("Folder name", "Nom du dossier", "Nombre de la carpeta");
        let folder_name_missing =
            creates_folder && app.music.playlist_folder_name.text.trim().is_empty();
        dialog
            .fit()
            .child(
                col()
                    .padding(MUSIC_EDIT_PADDING)
                    .gap(12.0)
                    .child(
                        TextInput::new(&app.music.name)
                            .autofocus()
                            .label(name)
                            .placeholder(name)
                            .width(None)
                            .on_edit(|s: &mut App| &mut s.music.name)
                            .on_submit(move |s, _| submit(s))
                            .build(&app.field_kit(kit, Role::Form))
                            .key("music-edit-name"),
                    )
                    .children(
                        matches!(
                            kind,
                            MusicDialog::NewPlaylist { .. }
                                | MusicDialog::EditPlaylist(_)
                                | MusicDialog::SaveBroadcast
                        )
                        .then(|| playlist_icon_field(app, kit)),
                    )
                    .children(
                        (!matches!(kind, MusicDialog::NewFolder(_) | MusicDialog::EditFolder(_)))
                            .then(|| {
                                TextArea::new(&app.music.description)
                                    .label(description)
                                    .placeholder(description)
                                    .width(None)
                                    .rows(3)
                                    .on_edit(|s: &mut App| &mut s.music.description)
                                    .build(&app.field_kit(kit, Role::Form))
                                    .key("music-edit-description")
                            }),
                    )
                    .children(
                        playlist.map(|p| playlist_folder_field(app, p, kit, &mut folder_layers)),
                    )
                    .children(creates_folder.then(|| {
                        TextInput::new(&app.music.playlist_folder_name)
                            .label(folder_name)
                            .placeholder(folder_name)
                            .width(None)
                            .on_edit(|s: &mut App| &mut s.music.playlist_folder_name)
                            .on_submit(move |s, _| submit(s))
                            .build(&app.field_kit(kit, Role::Form))
                            .key("music-edit-folder-name")
                    }))
                    .child(
                        row()
                            .gap(8.0)
                            .children(delete.map(|(label, key, deletion)| {
                                ui::action(label)
                                    .icon(&TRASH_ICON)
                                    .variant(ButtonVariant::Ghost)
                                    .on_press(move |s: &mut App| {
                                        s.music.dialog = None;
                                        s.music.confirmation = Some(deletion.clone());
                                    })
                                    .build(kit)
                                    .no_press_on_return()
                                    .key(key)
                            }))
                            .child(spacer())
                            .children(match kind {
                                MusicDialog::EditPlaylist(id) => Some(
                                    ui::action(lang.tr("Export", "Exporter", "Exportar"))
                                        .variant(ButtonVariant::Ghost)
                                        .on_press_tx(move |s, tx| export_playlist(s, id, tx))
                                        .build(kit)
                                        .key("music-export-playlist"),
                                ),
                                _ => None,
                            })
                            .child(
                                ui::action(label)
                                    .variant(ButtonVariant::Submit)
                                    .disabled(
                                        app.music.name.text.trim().is_empty() || folder_name_missing,
                                    )
                                    .on_press(submit)
                                    .build(kit)
                                    .default_button()
                                    .key("music-edit-create"),
                            ),
                    ),
            )
            .build(kit, layers);
        layers.extend(folder_layers);
    }
}

fn playlist_kind(app: &App, track: Option<i64>) -> bool {
    if app.active_tab.is_music_library() && app.music.dialog_tracks.is_none() {
        return app.active_tab == Tab::Cortinas;
    }
    app.catalog
        .as_ref()
        .ok()
        .and_then(|(catalog, _)| catalog.find_track(track?))
        .is_some_and(|track| track.is_cortina)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Env, Key, KeyEvent, Mods, Runtime};

    fn wait_for_playlist_import(rt: &mut Runtime<App>) {
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        rt.frame(0.3);
        while rt.state.music.pending_import.is_some() {
            assert!(std::time::Instant::now() < deadline, "Playlist import timed out");
            thread::sleep(Duration::from_millis(5));
            rt.frame(0.3);
        }
    }

    fn track_positions(playlist: &Playlist) -> Vec<(i64, i64)> {
        playlist
            .tracks
            .iter()
            .map(|entry| (entry.track, entry.position))
            .collect()
    }

    #[test]
    fn files_a_playlist_from_its_editor() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("folders.sqlite");
        std::fs::write(&path, include_bytes!("../tandalibredb.sqlite")).unwrap();
        let (_, mut settings) = catalog::open(&path).unwrap();
        settings.set_language(Language::French).unwrap();
        let db = catalog::connect(&path).unwrap();
        db.execute_batch(
            "INSERT INTO playlists (id, name, is_cortina) VALUES (10, 'Fin de bal', 1);
             INSERT INTO playlist_folders (id, name, is_cortina, parent_id) VALUES
                 (20, 'Archives', 1, NULL), (21, 'Soirées', 1, 20), (22, 'Musique', 0, NULL);",
        )
        .unwrap();
        let mut rt = rune::App::new(ui::spec())
            .init(move || App::new(catalog::open(&path)))
            .headless_runtime((640.0, 480.0), Env::default());
        rt.frame(0.0);
        let click = |rt: &mut Runtime<App>, key: &str| {
            let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
        rt.frame(0.3);
        };
        let choose = |rt: &mut Runtime<App>, option: &str| {
            click(rt, "music-edit-folder-trigger");
            assert!(rt.find("option4").is_none()); // The music folder is excluded.
            click(rt, option);
        };
        let memberships = || {
            db.prepare("SELECT folder_id FROM playlist_folder_playlists WHERE playlist_id = 10")
                .unwrap()
                .query_map([], |row| row.get::<_, i64>(0))
                .unwrap()
                .collect::<rusqlite::Result<Vec<_>>>()
                .unwrap()
        };
        let type_folder = |rt: &mut Runtime<App>| {
            click(rt, "music-edit-folder-name");
            rt.key(KeyEvent {
                key: Key::Text("  Dernières danses  ".to_owned()),
                mods: Mods::default(),
            });
            rt.frame(0.3);
        };

        click(&mut rt, "t-cortinas");
        click(&mut rt, "music-playlist-root-10/edit-playlist");
        click(&mut rt, "playlist-icon-bookmark");
        assert_eq!(rt.state.music.playlist_icon.as_deref(), Some("bookmark"));
        choose(&mut rt, "option3"); // Archives / Soirées
        assert!(memberships().is_empty());
        click(&mut rt, "music-edit-create");
        assert_eq!(memberships(), [21]);
        let edit = "music-playlist-21-10/edit-playlist";
        assert!(rt.find(edit).is_some());

        click(&mut rt, edit);
        choose(&mut rt, "option1"); // Nouveau dossier
        click(&mut rt, "music-edit-create");
        assert!(rt.find("music-edit-folder-name").is_some());
        type_folder(&mut rt);
        rt.key(KeyEvent {
            key: Key::Escape,
            mods: Mods::default(),
        });
        rt.frame(0.3);
        let created_folder = || -> rusqlite::Result<(i64, bool, Option<i64>)> {
            db.query_row(
                "SELECT id, is_cortina, parent_id FROM playlist_folders WHERE name = 'Dernières danses'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
        };
        assert!(matches!(
            created_folder(),
            Err(rusqlite::Error::QueryReturnedNoRows)
        ));
        assert_eq!(memberships(), [21]);

        click(&mut rt, edit);
        choose(&mut rt, "option1");
        type_folder(&mut rt);
        click(&mut rt, "music-edit-create");
        let (id, is_cortina, parent) = created_folder().unwrap();
        assert!(is_cortina);
        assert_eq!(parent, None);
        assert_eq!(memberships(), [id]);

        click(&mut rt, &format!("music-playlist-{id}-10/edit-playlist"));
        click(&mut rt, "music-edit-folder-trigger");
        click(&mut rt, "option0"); // Sans dossier
        click(&mut rt, "music-edit-create");
        assert!(memberships().is_empty());
    }

    #[test]
    fn replaces_a_missing_file_from_track_details() {
        let directory = tempfile::tempdir().unwrap();
        let database = directory.path().join("missing.sqlite");
        let missing = directory.path().join("missing.wav");
        let replacement = directory.path().join("replacement.wav");
        crate::catalog::seed_user_tracks(&database, &[1, 2]).unwrap();
        std::fs::write(
            &replacement,
            b"RIFF\x26\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1f\0\0\x80\x3e\0\0\x02\0\x10\0data\x02\0\0\0\0\0",
        )
        .unwrap();
        catalog::open(&database).unwrap();
        let db = catalog::connect(&database).unwrap();
        for (id, path) in [(1, &missing), (2, &replacement)] {
            db.execute(
                "UPDATE tracks SET is_local = 1, file_path = ?2 WHERE id = ?1",
                rusqlite::params![id, path.to_str().unwrap()],
            )
            .unwrap();
        }
        let mut rt = rune::App::new(ui::spec())
            .init(move || App::new(catalog::open(&database)))
            .headless_runtime((900.0, 700.0), Env::default());
        rt.frame(0.0);
        let click = |rt: &mut Runtime<App>, key| {
            let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.3);
        };
        let track_index = rt
            .state
            .music
            .results
            .iter()
            .position(|result| result.track == 1)
            .unwrap();
        let track_actions = format!("music-track-actions-{track_index}-trigger");
        right_click_track(&mut rt, &track_actions);
        click(&mut rt, "music-menu-edit-track");
        // The file controls are below the ratings and comments in the scrollable form.
        let (x, y) = rt.find("music-track-form-scroll").unwrap();
        rt.wheel(x, y, -600.0);
        rt.frame(0.3);
        click(&mut rt, "music-track-edit-change-file");
        assert_eq!(rt.file_dialog().unwrap().0, rune::FileDialogKind::Open);
        rt.resolve_file_dialog(Some(replacement.clone())).unwrap();
        rt.frame(0.3);
        let (_, reveal_y) = rt.find("music-track-edit-reveal-file").unwrap();
        let (_, change_y) = rt.find("music-track-edit-change-file").unwrap();
        assert!(reveal_y < change_y);
        let saved_path = || {
            db.query_row("SELECT file_path FROM tracks WHERE id = 1", [], |row| row.get::<_, String>(0))
                .unwrap()
        };
        assert_eq!(Path::new(&saved_path()), missing);
        click(&mut rt, "music-track-save");
        assert_eq!(Path::new(&saved_path()), replacement);

        click(&mut rt, "music-library-details-1");
        assert!(rt.find(TRACK_DETAILS_PANEL).is_some());
        assert!(rt.find("track-change-file").is_none());
    }

    #[test]
    fn duplicate_filter_finds_a_grouped_recording_once_after_comparison() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("grouped.sqlite");
        catalog::seed_user_tracks(&path, &[1, 2]).unwrap();
        let (_, settings) = catalog::open(&path).unwrap();
        settings.db.execute_batch(
            "UPDATE tracks SET is_local=1, is_cortina=0, title='Botija linda', file_path='v2.mp3' WHERE id=1;
             UPDATE tracks SET is_local=1, is_cortina=0, title='Another song' WHERE id=2;
             INSERT INTO audio_versions(track_id,file_path,prefer_restored,original_restored)
             VALUES(1,'v1.mp3',0,0);
             INSERT INTO version_state(track_id,compared) VALUES(1,1);"
        ).unwrap();
        let mut rt = rune::App::new(ui::spec())
            .init(move || App::new(catalog::open(&path)))
            .headless_runtime((1100., 760.), Env::default());
        rt.frame(0.);
        let (x, y) = rt.find("smart-0").unwrap();
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.3);
        let (x, y) = rt.find("smart-Duplicates").unwrap();
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.3);
        rt.state.music.search_mut(Tab::Music).query.text = "Botija Linda".into();
        rt.frame(0.3);
        let results = &rt.state.music.results;
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].track, 1);
    }

    #[test]
    fn builtin_playlists_follow_membership_and_library_tabs() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("orphans.sqlite");
        crate::catalog::seed_user_tracks(&path, &[1, 2, 3, 4, 5]).unwrap();
        catalog::open(&path).unwrap();
        catalog::connect(&path)
            .unwrap()
            .execute_batch(
                "BEGIN;
                 UPDATE tracks SET is_local = 1, is_cortina = (id IN (3, 4)),
                    original_restored = (id IN (1, 2)),
                    title = CASE id WHEN 2 THEN 'Á Media Luz' ELSE 'A media luz' END,
                    artist = CASE id WHEN 5 THEN 'Different artist' ELSE 'Test artist' END
                 WHERE id BETWEEN 1 AND 5;
                 INSERT INTO playlists (id, name) VALUES (21, 'Mixed playlist');
                 INSERT INTO playlist_tracks (playlist_id, position, track_id)
                 VALUES (21, 1, 1), (21, 2, 3);
                 INSERT INTO tandas (id, musical_type_id) VALUES (10, 1);
                 INSERT INTO tanda_tracks (tanda_id, position, track_id)
                 VALUES (10, 1, 3), (10, 2, 5);
                 COMMIT;",
            )
            .unwrap();
        let mut rt = rune::App::new(ui::spec())
            .init(move || App::new(catalog::open(&path)))
            .headless_runtime((640.0, 640.0), Env::default());
        rt.frame(0.0);
        let click = |rt: &mut Runtime<App>, key| {
            let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.3);
        };
        let fixture_ids = |rt: &Runtime<App>| {
            let mut ids: Vec<_> = rt
                .state
                .music
                .results
                .iter()
                .map(|result| result.track)
                .filter(|id| (1..=5).contains(id))
                .collect();
            ids.sort_unstable();
            ids
        };

        click(&mut rt, "smart-0");
        click(&mut rt, "smart-Restored");
        assert_eq!(fixture_ids(&rt), [1, 2]);
        assert!(rt.find("smart-edit").is_none());
        rt.state.music.search_mut(Tab::Music).query.text = "xyzmissing".into();
        rt.frame(0.3);
        assert!(rt.state.music.results.is_empty());
        click(&mut rt, "smart-Orphans");
        assert_eq!(fixture_ids(&rt), [2, 5]);
        click(&mut rt, "smart-WithoutTanda");
        assert_eq!(fixture_ids(&rt), [1, 2]);
        click(&mut rt, "smart-Duplicates");
        assert_eq!(fixture_ids(&rt), [1, 2]);
        click(&mut rt, "smart-0");
        click(&mut rt, "select-playlist");
        click(&mut rt, "t-cortinas");
        assert_eq!(fixture_ids(&rt), [3, 4]);
        click(&mut rt, "smart-0");
        assert!(rt.find("smart-WithoutTanda").is_none());
        assert!(rt.find("smart-Karaoke").is_none());
        click(&mut rt, "smart-Orphans");
        assert_eq!(fixture_ids(&rt), [4]);
        click(&mut rt, "music-all-tracks");
        assert_eq!(fixture_ids(&rt), [3, 4]);
        click(&mut rt, "t-music");
        assert_eq!(fixture_ids(&rt), [1, 3]);
        click(&mut rt, "smart-0");
        click(&mut rt, "smart-Orphans");
        assert_eq!(fixture_ids(&rt), [2, 5]);
        assert!(save(
            &mut rt.state,
            Edit::AddTracks { playlist: 21, tracks: &[2] },
        ));
        rt.frame(0.6);
        assert_eq!(fixture_ids(&rt), [5]);
        assert!(save(&mut rt.state, Edit::DeletePlaylist(21)));
        rt.frame(0.9);
        assert_eq!(fixture_ids(&rt), [1, 2, 5]);
        click(&mut rt, "smart-WithoutTanda");
        assert_eq!(fixture_ids(&rt), [1, 2]);
        click(&mut rt, "t-cortinas");
        assert!(rt.find("music-without-tanda-filter").is_none());
        assert_eq!(fixture_ids(&rt), [3, 4]);
        click(&mut rt, "t-music");
        assert_eq!(fixture_ids(&rt), [1, 2]);
        let (_, settings) = rt.state.catalog.as_ref().unwrap();
        settings
            .db
            .execute("DELETE FROM tanda_tracks WHERE track_id = 5", [])
            .unwrap();
        tandas::load(&mut rt.state);
        rt.frame(0.3);
        assert_eq!(fixture_ids(&rt), [1, 2, 5]);
        click(&mut rt, "t-tandas");
        assert!(rt.find("tandas-orphan-tracks").is_none());
        assert!(rt.find("music-search").is_none());
    }

    #[test]
    fn sorts_tracks_and_cortinas_without_reordering_the_playlist() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("music.sqlite");
        crate::catalog::seed_user_tracks(&path, &[1, 2, 3, 4, 5, 6]).unwrap();
        let db = catalog::connect(&path).unwrap();
        catalog::open(&path).unwrap();
        db.execute_batch(
            "BEGIN;
             UPDATE tracks SET is_local = 1, is_cortina = (id >= 4),
                 original_restored = (id = 2),
                 added_at = CASE id WHEN 2 THEN '2024-06-03 15:00:00'
                                    WHEN 3 THEN '2024-06-03 10:00:00'
                                    WHEN 4 THEN '2021-12-11 12:00:00'
                                    WHEN 6 THEN '2025-01-03 14:30:00' END,
                 date = CASE id WHEN 2 THEN '1941' WHEN 3 THEN '1940-11'
                                WHEN 4 THEN '2001-02-03' WHEN 6 THEN '1999' END,
                 bpm = CASE id WHEN 1 THEN 110.5 WHEN 2 THEN 110.25
                               WHEN 5 THEN 80 WHEN 6 THEN 100 END,
                 comments = CASE id WHEN 4 THEN 'Imported cortina comment' END,
                rating = CASE id WHEN 4 THEN 3 END,
                play_count = CASE id WHEN 4 THEN 17 ELSE 0 END,
                last_played_at = CASE id WHEN 4 THEN '2025-02-09 21:10:00' END
              WHERE id BETWEEN 1 AND 6;
              UPDATE tracks SET title = 'Duplicate', artist = 'Artist' WHERE id IN (1, 2);
              INSERT INTO tandas (id, musical_type_id) VALUES (10, 1);
              INSERT INTO tanda_tracks (tanda_id, position, track_id) VALUES (10, 1, 1);
              DELETE FROM track_singers WHERE track_id BETWEEN 1 AND 6;
              INSERT OR IGNORE INTO singers (name) VALUES ('Álvarez Test'), ('Zapata Test'), ('Instrumental');
              INSERT INTO track_singers (track_id, singer_id)
              SELECT tracks.id, singers.id FROM tracks JOIN singers ON singers.name =
                  CASE tracks.id WHEN 1 THEN 'Zapata Test' WHEN 2 THEN 'Instrumental'
                                 WHEN 3 THEN 'Álvarez Test' WHEN 4 THEN 'Álvarez Test'
                                 WHEN 6 THEN 'Zapata Test' END;
              INSERT INTO playlists (id, name) VALUES (21, 'Source');
             INSERT INTO playlist_tracks (playlist_id, position, track_id)
              VALUES (21, 3, 3), (21, 1, 1), (21, 2, 2);
              COMMIT;",
        )
        .unwrap();
        let mut rt = rune::App::new(ui::spec())
            .init(move || App::new(catalog::open(&path)))
            .headless_runtime((640.0, 640.0), Env::default());
        rt.frame(0.0);
        let click = |rt: &mut Runtime<App>, key: &str| {
            let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.3);
        };
        let bounds = |rt: &Runtime<App>, key: &str| {
            rt.elements()
                .iter()
                .find(|element| !element.exiting && element.key.as_deref() == Some(key))
                .unwrap_or_else(|| panic!("missing {key}"))
                .rect
        };
        let check_search_layout = |rt: &Runtime<App>| {
            let [search_x, search_y, search_width, search_height] = bounds(rt, "music-search");
            let [button_x, button_y, button_width, button_height] =
                bounds(rt, "music-advanced-search");
            let [import_x, import_y, import_width, import_height] =
                bounds(rt, "music-import-tracks");
            assert!(search_x + search_width <= button_x);
            assert!(button_x + button_width <= import_x && import_x + import_width <= 624.0);
            assert!((search_y + search_height / 2.0 - button_y - button_height / 2.0).abs() <= 1.0);
            assert!((search_y + search_height / 2.0 - import_y - import_height / 2.0).abs() <= 1.0);
            let [_, sidebar_y, _, _] = bounds(rt, PLAYLIST_SIDEBAR);
            let [_, tracks_y, _, _] = bounds(rt, TRACK_SCROLL);
            for key in [
                "music-tag-filter-trigger",
                "music-rating-filter-trigger",
                "music-year-0",
                "music-year-1",
                "music-bpm-min",
                "music-bpm-max",
                "music-reset-filters",
            ] {
                let [x, y, width, height] = bounds(rt, key);
                assert!(x >= 16.0 && x + width <= 624.0, "{key}: {x}..{}", x + width);
                assert!(y >= search_y + search_height, "{key} overlaps search");
                assert!(y + height <= sidebar_y.min(tracks_y), "{key} overlaps results");
            }
        };
        let check_library_header = |rt: &Runtime<App>, window_width: f32| {
            let [title_x, title_y, title_width, title_height] = bounds(rt, "music-list-title");
            let [sort_x, sort_y, sort_width, sort_height] = bounds(rt, "music-track-sort-trigger");
            let [count_x, count_y, count_width, count_height] = bounds(rt, "music-select-all");
            let right_edge = window_width - ui::TAB_CONTENT_INSET - 16.0;
            assert!(title_x + title_width <= sort_x);
            assert!((title_y + title_height / 2.0 - sort_y - sort_height / 2.0).abs() <= 1.0);
            assert!((sort_x + sort_width - right_edge).abs() <= 1.0);
            assert!(count_y >= sort_y + sort_height);
            assert!(count_x + count_width <= right_edge && count_height > 0.);
            for key in ["music-orphan-filter", "music-without-tanda-filter",
                        "music-duplicate-filter", "music-karaoke-filter", "music-restored-filter"] {
                assert!(rt.find(key).is_none());
            }
        };
        let sort = |rt: &mut Runtime<App>, option| {
            click(rt, "music-track-sort-trigger");
            click(rt, option);
        };
        let visible = |rt: &Runtime<App>| {
            rt.state.music.results.iter().map(|row| row.track).collect::<Vec<_>>()
        };
        let has_date = |rt: &Runtime<App>, date: &str| {
            rt.elements().iter().any(|element| {
                !element.exiting
                    && element.visible[2] > 0.0
                    && element.visible[3] > 0.0
                    && element.text.as_deref() == Some(date)
            })
        };

        click(&mut rt, "t-music");
        check_library_header(&rt, 640.0);
        assert!(rt.find("music-track-number").is_none());
        let numbers = |rt: &Runtime<App>| {
            rt.state.music.results.iter().map(|r| r.number).collect::<Vec<_>>()
        };
        rt.state.catalog.as_mut().unwrap().1.set_show_track_numbers(true).unwrap();
        assert!(rt.find("music-track-number").is_none());
        rt.set_viewport((1024.0, 640.0), 1.0);
        rt.frame(0.3);
        check_library_header(&rt, 1024.0);
        click(&mut rt, "music-select-track-0");
        for key in ["music-restored-filter", "music-without-tanda-filter", "music-duplicate-filter"] {
            assert!(rt.find(key).is_none());
        }
        let [sort_x, _, sort_w, _] = bounds(&rt, "music-track-sort-trigger");
        let [x, y, w, h] = bounds(&rt, "music-selection-actions-trigger");
        let [clear_x, clear_y, clear_w, clear_h] = bounds(&rt, "music-selection-clear-button");
        assert!(x + w <= clear_x);
        assert!((y + h / 2.0 - clear_y - clear_h / 2.0).abs() <= 1.0);
        assert!((clear_x + clear_w - sort_x - sort_w).abs() <= 1.0);
        click(&mut rt, "music-selection-clear-button");
        check_library_header(&rt, 1024.0);
        rt.set_viewport((640.0, 640.0), 1.0);
        rt.frame(0.3);
        assert!(rt.find("music-track-sort-trigger").is_some());
        assert_eq!(visible(&rt), [2, 3, 1]);
        assert!(rt.find("music-tag-filter-trigger").is_none());
        assert!(rt.find("music-reset-filters").is_none());
        click(&mut rt, "music-advanced-search");
        for key in ["music-type-trigger", "music-orchestra-filter-trigger", "music-voice-trigger"] {
            assert!(rt.find(key).is_none());
        }
        check_search_layout(&rt);
        assert!(!has_date(&rt, "2024-06-03"));
        click(&mut rt, "music-playlist-root-21/select-playlist");
        assert_eq!(visible(&rt), [1, 2, 3]);
        assert!(rt.find("music-track-number").is_some());
        assert!(rt.state.music.can_reorder_tracks(Tab::Music));
        sort(&mut rt, "option1");
        assert_eq!(visible(&rt), [2, 3, 1]);
        assert_eq!(numbers(&rt), [3, 1, 2]);
        let [_, count_y, _, _] = bounds(&rt, "music-select-all");
        let [_, preview_y, _, preview_h] = bounds(&rt, "playlist-preview");
        assert!(count_y >= preview_y + preview_h);
        assert!(!rt.state.music.can_reorder_tracks(Tab::Music));
        sort(&mut rt, "option2");
        assert_eq!(visible(&rt), [3, 2, 1]);
        sort(&mut rt, "option3");
        assert_eq!(visible(&rt), [3, 2, 1]);
        sort(&mut rt, "option4");
        assert_eq!(visible(&rt), [2, 1, 3]);
        sort(&mut rt, "option5");
        assert_eq!(visible(&rt), [3, 1, 2]);
        sort(&mut rt, "option0");
        assert_eq!(visible(&rt), [1, 2, 3]);
        assert!(rt.state.music.can_reorder_tracks(Tab::Music));
        assert_eq!(
            track_positions(rt.state.music.active_playlist().unwrap()),
            [(1, 1), (2, 2), (3, 3)],
        );

        click(&mut rt, "t-cortinas");
        assert!(rt.find("music-track-sort-trigger").is_some());
        assert_eq!(visible(&rt), [6, 4, 5]);
        assert_eq!(numbers(&rt), [2, 1, 3]);
        assert!(rt.find("music-reset-filters").is_none());
        click(&mut rt, "music-advanced-search");
        check_search_layout(&rt);
        assert!(!has_date(&rt, "2021-12-11"));
        let info = "music-library-details-4";
        for _ in 0..8 {
            rt.frame(0.15);
        }
        let position = rt.find(info).unwrap();
        assert!(rt.elements().iter().any(|element| {
            !element.exiting
                && element.key.as_deref() == Some("rating-stars")
                && element.label.as_deref() == Some("Rating : 3/5")
        }));
        rt.pointer_move(position.0, position.1);
        rt.frame(0.3);
        let open_position = rt.find(info).unwrap();
        assert!((open_position.1 - position.1).abs() < 0.5);
        assert!(has_date(&rt, "2021-12-11"));
        assert!(has_date(&rt, "Imported cortina comment"));
        assert!(has_date(&rt, "17"));
        assert!(has_date(&rt, "2025-02-09 21:10:00 UTC"));
        rt.pointer_move(0.0, 0.0);
        rt.frame(0.3);
        rt.frame(0.3);
        assert!(!has_date(&rt, "2021-12-11"));
        sort(&mut rt, "option1");
        assert_eq!(visible(&rt), [6, 4, 5]);
        sort(&mut rt, "option2");
        assert_eq!(visible(&rt), [4, 6, 5]);
        sort(&mut rt, "option3");
        assert_eq!(visible(&rt), [6, 4, 5]);
        sort(&mut rt, "option4");
        assert_eq!(visible(&rt), [5, 6, 4]);
        sort(&mut rt, "option5");
        assert_eq!(visible(&rt), [4, 6, 5]);
        click(&mut rt, "t-music");
        assert!(rt.find("music-track-sort-trigger").is_some());
        assert!(rt.state.music.track_sort(Tab::Music) == TrackSort::Usual);
        click(&mut rt, "t-cortinas");
        assert_eq!(visible(&rt), [4, 6, 5]);

        let (_, settings) = rt.state.catalog.as_mut().unwrap();
        settings.set_language(Language::French).unwrap();
        for tab in ["t-music", "t-cortinas"] {
            click(&mut rt, tab);
            click(&mut rt, "music-track-sort-trigger");
            let elements = rt.elements();
            for sort in TrackSort::OPTIONS {
                let label = sort.label(Language::French);
                let option = elements.iter().find(|element| {
                    !element.exiting
                        && element.key.as_deref() == Some("label")
                        && element.text.as_deref() == Some(label)
                });
                let option = option.unwrap_or_else(|| panic!("missing sort label: {label}"));
                assert!(!option.text_cut, "truncated sort label: {label}");
            }
            click(&mut rt, "option3");
            assert!(rt.elements().iter().any(|element| {
                !element.exiting
                    && element.path.contains("music-track-sort-trigger")
                    && element.text.as_deref() == Some("Date d’enregistrement")
                    && !element.text_cut
            }));
        }
    }

    #[test]
    fn cross_tab_drag_inserts_music_inside_a_tanda_and_appends_cortinas() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("drag.sqlite");
        catalog::seed_user_tracks(&path, &[1, 2, 3]).unwrap();
        let file = directory.path().join("music.flac");
        std::fs::write(&file, []).unwrap();
        let mut app = App::new(catalog::open(&path));
        let (_, settings) = app.catalog.as_ref().unwrap();
        settings.db.execute(
            "UPDATE tracks SET is_local=1, is_cortina=(id=3), file_path=?1 WHERE id IN (1,2,3)",
            [file.to_str().unwrap()],
        ).unwrap();
        app.audio.broadcast.add_tanda(settings, &[(4, &file), (5, &file)], None).unwrap();
        let anchor = app.audio.broadcast.entries[1].id;
        let mut rt = rune::App::new(ui::spec())
            .init(move || App::new(catalog::open(&path)))
            .headless_runtime((1200.0, 1000.0), Env::default());
        rt.frame(0.0);
        for key in ["t-music", "music-select-track-1", "music-select-track-0"] {
            rt.click(key);
            rt.frame(0.3);
        }
        let selected: Vec<_> = rt.state.music.selection().map(|r| r.track).collect();
        assert_eq!(selected.len(), 2);
        let start = |rt: &mut Runtime<App>| {
            let (x, y) = rt.find("track-description").unwrap();
            let (u, v) = rt.find("t-broadcast").unwrap();
            rt.pointer_move(x, y);
            rt.pointer_down(x, y);
            rt.frame(0.02);
            assert!(rt.presented("track-drag-preview").is_none());
            rt.pointer_move(x + 12.0, y);
            rt.frame(0.05);
            let multiple = rt.state.music.selected.len() > 1;
            assert!(rt.presented("drag-card-front").is_some());
            assert_eq!(rt.presented("drag-card-left").is_some(), multiple);
            assert_eq!(rt.presented("drag-card-right").is_some(), multiple);
            assert_eq!(rt.presented("drag-card-count").is_some(), multiple);
            rt.pointer_move(u, v);
            rt.frame(0.05);
            assert!(rt.find("track-drag-preview").is_some());
            (u, v)
        };
        start(&mut rt);
        rt.frame(0.4);
        assert!(rt.state.active_tab == Tab::Broadcast);
        assert!(rt.state.music.dragging_tracks());
        assert!(rt.presented("drag-card-left").is_some());
        let ([x, y, w, h], _) = rt.presented(&format!("broadcast-track-{anchor}")).unwrap();
        let (x, y) = (x + w / 2.0, y + h / 4.0);
        rt.pointer_move(x, y);
        rt.frame(0.1);
        assert_eq!(rt.state.music.broadcast_insertion(), Some(QueueTarget::Track { anchor, after: false }));
        rt.pointer_up(x, y);
        rt.frame(0.4);
        let order = |rt: &Runtime<App>| rt.state.audio.broadcast.entries.iter()
            .map(|entry| entry.track).collect::<Vec<_>>();
        assert_eq!(order(&rt), [4, selected[0], selected[1], 5]);
        assert_eq!(crate::broadcast::graph_groups(&rt.state.audio.broadcast.entries).count(), 1);
        assert!(!rt.state.music.dragging_tracks());
        assert!(rt.presented("track-drag-preview").is_none());
        rt.click("t-cortinas");
        rt.frame(0.4);
        start(&mut rt);
        rt.frame(0.4);
        assert!(rt.state.music.dragging_tracks());
        rt.key(KeyEvent { key: Key::Escape, mods: Mods::default() });
        rt.frame(0.3);
        rt.pointer_up(x, y);
        rt.frame(0.3);
        assert_eq!(order(&rt), [4, selected[0], selected[1], 5]);
        rt.click("t-cortinas");
        rt.frame(0.4);
        let (u, v) = start(&mut rt);
        rt.pointer_up(u, v);
        rt.frame(0.4);
        assert_eq!(order(&rt), [4, selected[0], selected[1], 5, 3]);
        assert!(rt.state.audio.broadcast.entries.last().unwrap().cortina);
    }

    #[test]
    fn drops_tangos_and_cortinas_on_sidebar_playlists() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("music.sqlite");
        crate::catalog::seed_user_tracks(&path, &[1, 2, 3]).unwrap();
        let (_, mut settings) = catalog::open(&path).unwrap();
        settings.set_language(Language::French).unwrap();
        let db = catalog::connect(&path).unwrap();
        db.execute_batch(
            "UPDATE tracks SET is_local = 1, is_cortina = (id = 2)
             WHERE id IN (1, 2, 3);
             INSERT INTO playlists (id, name, is_cortina)
             VALUES (21, 'Tangos', 0), (22, 'Cortinas', 1), (23, 'Other tangos', 0);",
        )
        .unwrap();
        let mut rt = rune::App::new(ui::spec())
            .init(move || App::new(catalog::open(&path)))
            .headless_runtime((800.0, 760.0), Env::default());
        rt.frame(0.0);
        let click = |rt: &mut Runtime<App>, key: &str| {
            let (x, y) = rt.find(key).unwrap();
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.3);
        };
        let drag_to = |rt: &mut Runtime<App>, source: &str, destination: &str| {
            let (x, y) = rt.find(source).unwrap();
            let (to_x, to_y) = rt.find(destination).unwrap();
            rt.pointer_move(x, y);
            rt.pointer_down(x, y);
            rt.pointer_move(to_x, to_y);
            rt.frame(0.05);
            (to_x, to_y)
        };
        let tracks_in = |playlist| {
            db.prepare(
                "SELECT track_id FROM playlist_tracks WHERE playlist_id = ?1 ORDER BY position",
            )
            .unwrap()
            .query_map([playlist], |row| row.get::<_, i64>(0))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap()
        };

        for (tab, playlist, track) in [("t-music", 21, 1), ("t-cortinas", 22, 2)] {
            click(&mut rt, tab);
            let row = rt
                .state
                .music
                .results
                .iter()
                .position(|result| result.track == track)
                .unwrap();
            let index = rt.state.music.results[row].index;
            let source = format!("music-track-{index}-{row}/track-description");
            let target = format!("music-playlist-root-{playlist}/select-playlist");
            let (x, y) = drag_to(&mut rt, &source, &target);
            assert!(rt.find("music-track-drop-highlight").is_some());
            assert!(tracks_in(playlist).is_empty());
            rt.pointer_up(x, y);
            rt.frame(0.3);
            assert_eq!(tracks_in(playlist), [track]);
            assert!(rt.elements().iter().any(|item| {
                !item.exiting && item.text.as_deref() == Some("1 morceau ajouté à la playlist")
            }));
            assert!(rt.state.music.active.is_none());
            assert!(rt.find("music-track-drop-highlight").is_none());

            let (x, y) = drag_to(&mut rt, &source, &target);
            assert!(rt.find("music-track-drop-highlight").is_none());
            rt.pointer_up(x, y);
            rt.frame(0.3);
            assert_eq!(tracks_in(playlist), [track]);
            assert!(rt.elements().iter().any(|item| {
                !item.exiting && item.text.as_deref() == Some("Déjà dans la playlist")
            }));
        }

        click(&mut rt, "t-music");
        click(&mut rt, "music-playlist-root-21/select-playlist");
        let target = "music-playlist-root-23/select-playlist";
        assert!(rt.find("playlist-preview").unwrap().0 < rt.find("music-list-title").unwrap().0);
        assert!(rt.find("music-track-grip").is_none());
        drag_to(&mut rt, "track-description", target);
        assert!(rt.find("music-track-drop-highlight").is_some());
        rt.key(KeyEvent {
            key: Key::Escape,
            mods: Mods::default(),
        });
        rt.frame(0.3);
        assert!(tracks_in(23).is_empty());
        assert!(rt.find("music-track-drop-highlight").is_none());
        let (x, y) = drag_to(&mut rt, "track-description", target);
        rt.pointer_up(x, y);
        rt.frame(0.3);
        assert_eq!(tracks_in(23), [1]);
        assert_eq!(tracks_in(21), [1]);
        assert!(rt.state.error.is_none(), "{:?}", rt.state.error);

        click(&mut rt, "music-all-tracks");
        click(&mut rt, "music-select-track-0");
        click(&mut rt, "music-select-track-1");
        let row = rt.state.music.results.iter().position(|result| result.track == 1).unwrap();
        let index = rt.state.music.results[row].index;
        let source = format!("music-track-{index}-{row}/track-description");
        let (x, y) = drag_to(&mut rt, &source, target);
        assert!(rt.presented("drag-card-right").is_some());
        assert!(rt.find("music-track-drop-highlight").is_some());
        rt.pointer_up(x, y);
        rt.frame(0.3);
        assert_eq!(tracks_in(23), [1, 3]);
    }

    #[test]
    fn restores_each_library_tabs_playlist_and_scroll_position() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("music.sqlite");
        crate::catalog::seed_user_tracks(&path, &[1, 2]).unwrap();
        catalog::open(&path).unwrap();
        catalog::connect(&path)
            .unwrap()
            .execute_batch(
                "UPDATE tracks SET is_local = 1, is_cortina = (id = 2), title = 'Nuit'
                 WHERE id IN (1, 2);
                 INSERT INTO playlists (id, name, is_cortina)
                 VALUES (21, 'Tangos', 0), (22, 'Cortinas', 1);
                 WITH RECURSIVE slots(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM slots WHERE n < 40)
                 INSERT INTO playlist_tracks (playlist_id, position, track_id, is_cortina)
                 SELECT id, n, 1 + is_cortina, is_cortina FROM playlists, slots WHERE id IN (21, 22);",
            )
            .unwrap();
        let mut rt = rune::App::new(ui::spec())
            .init(move || App::new(catalog::open(&path)))
            .headless_runtime((640.0, 640.0), Env::default());
        rt.frame(0.0);
        let click = |rt: &mut Runtime<App>, key: &str| {
            let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.3);
        };
        let offset = |rt: &Runtime<App>| rt.state.music.track_viewport.scroll.get().offset[1];

        for (tab, playlist, position) in [("t-music", 21, 720.0), ("t-cortinas", 22, 1440.0)] {
            click(&mut rt, tab);
            click(&mut rt, &format!("music-playlist-root-{playlist}/select-playlist"));
            if playlist == 21 {
                rt.update(|app, _| app.music.search_mut(Tab::Music).query.text = "nuit".into());
                rt.frame(0.3);
            }
            assert_eq!(offset(&rt), 0.0);
            rt.update(|_, tx| tx.scroll_to_instant(TRACK_SCROLL, 0.0, position));
            rt.frame(0.0);
            assert_eq!(offset(&rt), position);
            if playlist == 21 {
                let entry = rt.state.music.results[11].entry.unwrap();
                let star = format!("music-playlist-track-{}/rating-stars/star-4", entry.id);
                for rating in [Some(4), None] {
                    click(&mut rt, &star);
                    assert_eq!(offset(&rt), position);
                    let index = rt.state.music.results[11].index;
                    assert_eq!(rt.state.catalog.as_ref().unwrap().0.music_tracks[index].rating, rating);
                }
            }
            rt.update(|app, _| app.tracks_updated());
            rt.frame(0.3);
            assert_eq!(offset(&rt), position);
        }

        click(&mut rt, "t-database");
        for (tab, playlist, position) in [("t-music", 21, 720.0), ("t-cortinas", 22, 1440.0)] {
            click(&mut rt, tab);
            assert_eq!(rt.state.music.active, Some(playlist));
            assert_eq!(offset(&rt), position);
        }
    }

    #[test]
    fn selects_playlist_occurrences_with_modified_clicks_across_virtual_rows() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("music.sqlite");
        crate::catalog::seed_user_tracks(&path, &[1]).unwrap();
        let db = catalog::connect(&path).unwrap();
        catalog::open(&path).unwrap();
        db.execute_batch(
            "UPDATE tracks SET is_local = 1 WHERE id = 1;
             INSERT INTO playlists (id, name) VALUES (21, 'Source');
             WITH RECURSIVE slots(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM slots WHERE n < 40)
             INSERT INTO playlist_tracks (playlist_id, position, track_id)
             SELECT 21, n, 1 FROM slots;",
        ).unwrap();
        let mut rt = rune::App::new(ui::spec())
            .init(move || App::new(catalog::open(&path)))
            .headless_runtime((900.0, 640.0), Env::default());
        rt.frame(0.0);
        let click = |rt: &mut Runtime<App>, key: &str, dx: f32, mods: Mods| {
            let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
            rt.physical_input(rune::PhysicalInput::Modifiers(mods));
            rt.pointer_down(x + dx, y);
            rt.pointer_up(x + dx, y);
            rt.frame(0.3);
            rt.physical_input(rune::PhysicalInput::Modifiers(Mods::default()));
        };
        let selected = |rt: &Runtime<App>| {
            rt.state.music.selection().map(|result| result.entry.unwrap().position).collect::<Vec<_>>()
        };
        let plain = Mods::default();
        let toggle = Mods { cmd: true, ..plain };
        let range = Mods { shift: true, ..plain };

        click(&mut rt, "t-music", 0.0, plain);
        click(&mut rt, "music-playlist-root-21/select-playlist", 0.0, plain);
        assert_eq!(rt.state.music.results[39].number, 40);
        click(&mut rt, "music-select-track-0", 0.0, plain);
        click(&mut rt, "music-select-track-2", 15.0, plain);
        assert_eq!(selected(&rt), [1, 3]);
        let (x, y) = rt.find("music-select-track-1").unwrap();
        rt.pointer_down(x - 15.0, y + 22.0);
        rt.pointer_up(x - 15.0, y + 22.0);
        rt.frame(0.3);
        assert_eq!(selected(&rt), [1, 2, 3]);
        click(&mut rt, "music-select-track-2", -15.0, plain);
        assert_eq!(selected(&rt), [1, 2]);
        // The text area is immediately to the right of each row's checkbox.
        click(&mut rt, "music-select-track-0", 40.0, plain);
        assert_eq!(selected(&rt), [1]);
        click(&mut rt, "music-select-track-2", 40.0, toggle);
        assert_eq!(selected(&rt), [1, 3]);
        click(&mut rt, "music-select-track-0", 40.0, toggle);
        assert_eq!(selected(&rt), [3]);
        click(&mut rt, "music-select-track-0", 40.0, plain);
        assert_eq!(selected(&rt), [1]);

        rt.update(|_, tx| tx.scroll_to_instant(TRACK_SCROLL, 0.0, 14.0 * ui::TRACK_ROW_HEIGHT));
        rt.frame(0.0);
        click(&mut rt, "music-select-track-16", 40.0, range);
        assert_eq!(selected(&rt), (1..=17).collect::<Vec<_>>());
        click(&mut rt, "music-select-track-15", 0.0, range);
        assert_eq!(selected(&rt), (1..=16).collect::<Vec<_>>());
        right_click_track(&mut rt, "music-track-actions-15-trigger");
        assert!(rt.state.music.track_menu.is_some());
        assert_eq!(selected(&rt), (1..=16).collect::<Vec<_>>());
    }

    #[test]
    fn drags_selected_playlist_occurrences_offscreen_and_persists_the_block() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("music.sqlite");
        crate::catalog::seed_user_tracks(&path, &[1, 2]).unwrap();
        let db = catalog::connect(&path).unwrap();
        catalog::open(&path).unwrap();
        db.execute_batch(
            "UPDATE tracks SET is_local = 1 WHERE id IN (1, 2);
             INSERT INTO playlists (id, name) VALUES (21, 'Source');
             WITH RECURSIVE slots(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM slots WHERE n < 40)
             INSERT INTO playlist_tracks (playlist_id, position, track_id, is_cortina)
             SELECT 21, n * 2, CASE WHEN n IN (1, 3) THEN 1 ELSE 2 END, n = 1 FROM slots;",
        ).unwrap();
        let app_path = path.clone();
        let mut rt = rune::App::new(ui::spec())
            .on_key_capture(ui::commands::capture)
            .init(move || App::new(catalog::open(&app_path)))
            .headless_runtime((640.0, 640.0), Env::default());
        rt.frame(0.0);
        let click = |rt: &mut Runtime<App>, key: &str| {
            let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.3);
        };
        click(&mut rt, "t-music");
        assert!(rt.find("music-track-reorder-hint").is_none());
        click(&mut rt, "music-playlist-root-21/select-playlist");
        assert!(rt.find("music-track-reorder-hint").is_none());
        click(&mut rt, "music-select-track-0");
        let before = rt.state.music.active_playlist().unwrap().tracks.clone();
        for (key, count) in [(Key::Down, 2), (Key::Up, 1)] {
            rt.key(KeyEvent { key, mods: Mods { shift: true, ..Default::default() } });
            rt.frame(0.3);
            assert_eq!(rt.state.music.selected.len(), count);
            assert_eq!(rt.state.music.active_playlist().unwrap().tracks, before);
        }
        for (key, index) in [(Key::Down, 1), (Key::Down, 2), (Key::Up, 1), (Key::Up, 0), (Key::Up, 0)] {
            rt.key(KeyEvent { key, mods: Mods { cmd: true, ..Default::default() } });
            rt.frame(0.3);
            assert_eq!(rt.state.music.active_playlist().unwrap().tracks[index].id, before[0].id);
            assert_eq!(rt.state.music.selected.len(), 1);
        }
        let key = format!("music-playlist-track-{}/track-description", before[0].id);
        let (x, y) = rt.find(&key).unwrap();
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_move(x, y + ui::TRACK_ROW_HEIGHT + 5.0);
        rt.frame(0.05);
        assert_eq!(
            rt.state.music.track_drag.as_ref().unwrap().target,
            Some((before[1].id, true))
        );
        assert!(rt.find("music-track-insertion").is_some());
        rt.key(KeyEvent {
            key: Key::Escape,
            mods: Mods::default(),
        });
        rt.frame(0.05);
        assert!(rt.state.music.track_drag.is_none());
        assert_eq!(rt.state.music.active_playlist().unwrap().tracks, before);

        click(&mut rt, "music-select-track-2");
        assert!(rt.find("music-track-block-hint").is_none());
        let second_row = format!("music-playlist-track-{}/track-description", before[2].id);
        let (x, y) = rt.find(&second_row).unwrap();
        let [_, top, _, height] = rt.state.music.track_viewport.rect.get();
        let bottom = top + height - 1.0;
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_move(x, bottom);
        for _ in 0..350 {
            rt.frame(1.0 / 30.0);
        }
        assert_eq!(
            rt.state.music.track_drag.as_ref().unwrap().target,
            Some((before[39].id, true))
        );
        rt.pointer_up(x, bottom);
        rt.frame(0.3);
        assert!(rt.state.error.is_none(), "{:?}", rt.state.error);
        let (_, mut settings) = catalog::open(&path).unwrap();
        let persisted = settings.playlists().unwrap();
        let after = &persisted.items.iter().find(|p| p.id == 21).unwrap().tracks;
        assert_eq!(
            after.iter().map(|entry| entry.id).collect::<Vec<_>>(),
            before[1..2]
                .iter()
                .chain(&before[3..])
                .chain([&before[0], &before[2]])
                .map(|entry| entry.id)
                .collect::<Vec<_>>(),
        );
        assert_eq!(after[38].position, 78);
        assert_eq!(after[39].position, 80);
        assert_eq!(
            rt.state.music.selection()
                .filter_map(|result| result.entry)
                .collect::<Vec<_>>(),
            after[38..],
        );
        assert!(db.query_row(
            "SELECT is_cortina FROM playlist_tracks WHERE rowid = ?1",
            [before[0].id],
            |row| row.get::<_, bool>(0),
        ).unwrap());

        let unselected_row = format!("music-playlist-track-{}/track-description", after[37].id);
        let (x, y) = rt.find(&unselected_row).unwrap();
        let [_, top, _, height] = rt.state.music.track_viewport.rect.get();
        let bottom = top + height - 1.0;
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_move(x, bottom);
        rt.frame(0.05);
        assert_eq!(
            rt.state.music.track_drag.as_ref().unwrap().ids,
            HashSet::from([after[37].id]),
        );
        rt.pointer_up(x, bottom);
        rt.frame(0.3);
        let reordered = &rt.state.music.active_playlist().unwrap().tracks;
        assert_eq!(reordered[37].id, after[38].id);
        assert_eq!(reordered[38].id, after[39].id);
        assert_eq!(reordered[39].id, after[37].id);
    }

    #[test]
    fn edits_selected_tracks_once_each_and_rolls_back_on_error() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("music.sqlite");
        crate::catalog::seed_user_tracks(&path, &[1, 2, 3]).unwrap();
        catalog::open(&path).unwrap();
        let db = catalog::connect(&path).unwrap();
        db.execute_batch(
            "UPDATE tracks SET is_local = 1, is_cortina = 0,
                 title = 'Track ' || id, genre = 'Genre ' || id, rating = id WHERE id IN (1, 2, 3);
             INSERT INTO playlists (id, name) VALUES (21, 'Source');
             INSERT INTO playlist_tracks (playlist_id, position, track_id)
             VALUES (21, 1, 1), (21, 2, 2), (21, 3, 1), (21, 4, 3);
             CREATE TABLE edits (track_id INTEGER);
             CREATE TRIGGER log_edit AFTER UPDATE OF genre ON tracks
             BEGIN INSERT INTO edits VALUES (NEW.id); END;
             CREATE TRIGGER fail_edit BEFORE UPDATE OF genre ON tracks WHEN OLD.id = 2
             BEGIN SELECT RAISE(ABORT, 'Could not write track 2'); END;",
        )
        .unwrap();
        let app_path = path.clone();
        let mut rt = rune::App::new(ui::spec())
            .init(move || App::new(catalog::open(&app_path)))
            .headless_runtime((900.0, 760.0), Env::default());
        rt.frame(0.0);
        let click = |rt: &mut Runtime<App>, key: &str| {
            let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
            rt.pointer_move(x, y);
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.3);
        };
        let tracks = || {
            db.prepare("SELECT title, genre, rating FROM tracks WHERE id IN (1, 2, 3) ORDER BY id")
                .unwrap()
                .query_map([], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, i64>(2)?,
                    ))
                })
                .unwrap()
                .collect::<rusqlite::Result<Vec<_>>>()
                .unwrap()
        };
        let edit_count = || {
            db.query_row("SELECT count(*) FROM edits", [], |row| row.get::<_, i64>(0))
                .unwrap()
        };
        let before = tracks();
        click(&mut rt, "t-music");
        click(&mut rt, "music-playlist-root-21/select-playlist");
        for key in [
            "music-select-track-0",
            "music-select-track-1",
            "music-select-track-2",
        ] {
            click(&mut rt, key);
        }
        click(&mut rt, "music-selection-actions-trigger");
        click(&mut rt, "music-selection-edit");
        assert!(rt.state.music.bulk_track_form.is_some());
        assert!(rt.find("bulk-genre").is_none());
        let info = rt.find("track-tab-information").unwrap();
        let playback = rt.find("track-tab-playback").unwrap();
        assert_eq!(info.0, playback.0);
        assert!(info.1 < playback.1);
        assert!(rt.find("bulk-enable-genre").unwrap().0 > info.0);
        click(&mut rt, "bulk-enable-genre");
        click(&mut rt, "bulk-genre");
        rt.paste("New genre");
        rt.frame(0.3);
        click(&mut rt, "track-tab-playback");
        click(&mut rt, "bulk-enable-equalizer");
        click(&mut rt, "bulk-enable-speed");
        for (key, value) in [("bulk-eq-bass", 4.0), ("track-audio-speed", 110.0)] {
            use rune::a11y::{Action, ActionData};
            assert!(rt.accessibility_action(key, Action::SetValue, Some(ActionData::NumericValue(value))));
            rt.frame(0.3);
        }
        let playback = |id| catalog::Settings::read_track_playback(&db, id).unwrap();
        click(&mut rt, "music-bulk-save");
        assert!(rt.state.music.bulk_track_form.is_some());
        assert_eq!(tracks(), before);
        assert_eq!(edit_count(), 0);
        assert_eq!(playback(1).audio, catalog::TrackAudio::default());

        db.execute_batch("DROP TRIGGER fail_edit").unwrap();
        click(&mut rt, "music-bulk-save");
        assert!(rt.state.music.bulk_track_form.is_none());
        let mut expected = before;
        expected[0].1 = "New genre".into();
        expected[1].1 = "New genre".into();
        assert_eq!(tracks(), expected);
        assert_eq!(edit_count(), 2);
        for id in [1, 2] {
            assert_eq!(playback(id).audio, catalog::TrackAudio { gains: [4, 0, 0], speed: 110, gain_db: 0 });
        }
        assert_eq!(playback(3).audio, catalog::TrackAudio::default());
    }

    #[test]
    fn reclassifies_selected_tracks_from_both_music_tabs() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("music.sqlite");
        crate::catalog::seed_user_tracks(&path, &[1, 2, 3]).unwrap();
        let db = catalog::connect(&path).unwrap();
        let (_, mut settings) = catalog::open(&path).unwrap();
        settings.set_language(Language::French).unwrap();
        db.execute_batch(
            "UPDATE tracks SET is_local = 1, is_cortina = 0 WHERE id IN (1, 2, 3);",
        )
        .unwrap();
        let app_path = path.clone();
        let mut rt = rune::App::new(ui::spec())
            .init(move || App::new(catalog::open(&app_path)))
            .headless_runtime((800.0, 760.0), Env::default());
        rt.frame(0.0);
        let click = |rt: &mut Runtime<App>, key: &str| {
            let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
            rt.pointer_move(x, y);
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.3);
        };
        let reclassify = |rt: &mut Runtime<App>| {
            rt.frame(0.3);
            click(rt, "music-selection-actions-trigger");
            click(rt, "music-selection-cortina");
        };
        let clear_selection = |rt: &mut Runtime<App>| {
            assert_eq!(rt.state.music.selected.len(), 2);
            rt.set_viewport((640.0, 480.0), 1.0);
            rt.frame(0.3);
            let (actions_x, actions_y) = rt.find("music-selection-actions-trigger").unwrap();
            let create = rt.find("music-selection-create-tanda");
            if rt.state.active_tab == Tab::Music {
                let (x, y) = create.unwrap();
                assert!(y < actions_y || x < actions_x);
            } else {
                assert!(create.is_none());
            }
            let (clear_x, clear_y) = rt.find("music-selection-clear-button").unwrap();
            let ([left, _, width, _], _) = rt.presented("music-selection-clear-button").unwrap();
            assert!(
                clear_x > actions_x && left + width <= 640.0 && (clear_y - actions_y).abs() < 1.0,
                "actions at ({actions_x}, {actions_y}), clear at ({clear_x}, {clear_y})"
            );
            click(rt, "music-selection-clear-button");
            assert!(rt.state.music.selected.is_empty());
            assert!(rt.find("music-selection-clear-button").is_none());
            rt.set_viewport((800.0, 760.0), 1.0);
            rt.frame(0.3);
        };
        let cortina_ids = || {
            db.prepare("SELECT id FROM tracks WHERE id IN (1, 2, 3) AND is_cortina = 1")
                .unwrap()
                .query_map([], |row| row.get::<_, i64>(0))
                .unwrap()
                .collect::<rusqlite::Result<HashSet<_>>>()
                .unwrap()
        };

        click(&mut rt, "t-music");
        let selected: HashSet<_> = rt.state.music.results[..2]
            .iter()
            .map(|result| result.track)
            .collect();
        click(&mut rt, "music-select-track-0");
        assert!(rt.find("music-selection-create-tanda").is_none());
        click(&mut rt, "music-select-track-1");
        clear_selection(&mut rt);
        click(&mut rt, "music-select-track-0");
        click(&mut rt, "music-select-track-1");
        reclassify(&mut rt);
        assert!(rt.state.error.is_none());
        assert!(rt.state.music.selected.is_empty());
        assert_eq!(cortina_ids(), selected);
        assert_eq!(rt.state.music.results.len(), 1);
        assert!(!selected.contains(&rt.state.music.results[0].track));

        click(&mut rt, "t-cortinas");
        assert_eq!(rt.state.music.results.len(), 2);
        click(&mut rt, "music-select-all/content/label");
        clear_selection(&mut rt);
        click(&mut rt, "music-select-all/content/label");
        reclassify(&mut rt);
        assert!(rt.state.error.is_none());
        assert!(rt.state.music.results.is_empty());
        assert!(cortina_ids().is_empty());

        click(&mut rt, "t-music");
        click(&mut rt, "music-select-track-0");
        click(&mut rt, "music-select-track-1");
        reclassify(&mut rt);
        click(&mut rt, "t-cortinas");
        db.execute(
            "INSERT INTO playlists (id, name, is_cortina) VALUES (21, 'Cortinas', 1)",
            [],
        )
        .unwrap();
        db.execute(
            "INSERT INTO playlist_tracks (playlist_id, position, track_id) VALUES (21, 1, ?1)",
            [rt.state.music.results[1].track],
        )
        .unwrap();
        click(&mut rt, "music-select-all");
        reclassify(&mut rt);
        assert!(rt.state.error.is_some());
        assert_eq!(rt.state.music.selected.len(), 2);
        assert_eq!(cortina_ids(), selected);
    }

    #[test]
    fn applies_music_selection_in_playlist_order_and_only_removes_selected_occurrences() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("music.sqlite");
        crate::catalog::seed_user_tracks(&path, &[1, 2, 3, 4]).unwrap();
        catalog::open(&path).unwrap();
        let files = [
            directory.path().join("one.flac"),
            directory.path().join("two.flac"),
        ];
        let db = catalog::connect(&path).unwrap();
        for (index, file) in files.iter().enumerate() {
            std::fs::write(file, []).unwrap();
            db.execute(
                "UPDATE tracks SET file_path = ?1, is_local = 1 WHERE id = ?2",
                rusqlite::params![file.to_str().unwrap(), index + 1],
            )
            .unwrap();
        }
        db.execute_batch(
            "INSERT OR IGNORE INTO track_orchestras (track_id, orchestra_id) VALUES (1, 1);
             UPDATE tracks SET date = '1941-01-01', musical_type_id = 1, primary_orchestra_id = 1
             WHERE id = 1;
             UPDATE tracks SET date = '1944-01-01', musical_type_id = 3, primary_orchestra_id = 2
             WHERE id = 2;
             UPDATE tracks SET is_local = 1, is_cortina = 1,
                 date = CASE id WHEN 3 THEN '1954' END, musical_type_id = 6, primary_orchestra_id = 2
             WHERE id IN (3, 4);
             INSERT INTO playlists (id, name) VALUES (21, 'Source'), (22, 'Destination');
             INSERT INTO playlist_folders (id, name, is_cortina, parent_id) VALUES
                 (31, 'Archives', 0, NULL), (32, 'Soirées', 0, 31);
             INSERT INTO playlist_folder_playlists (folder_id, playlist_id) VALUES (32, 22);
             INSERT INTO playlist_tracks (playlist_id, position, track_id)
             VALUES (21, 1, 2), (21, 2, 1), (21, 3, 2);",
        )
        .unwrap();
        let mut rt = rune::App::new(ui::spec())
            .init(move || App::new(catalog::open(&path)))
            .headless_runtime((800.0, 760.0), Env::default());
        rt.frame(0.0);
        let click = |rt: &mut Runtime<App>, key: &str| {
            rt.click(key);
            rt.frame(0.3);
        };
        let select_and_run = |rt: &mut Runtime<App>, key| {
            click(rt, "music-select-all");
            click(rt, "music-selection-actions-trigger");
            click(rt, key);
        };
        click(&mut rt, "t-music");
        click(&mut rt, "music-playlist-root-21/select-playlist");
        select_and_run(&mut rt, "music-selection-broadcast");
        assert_eq!(
            rt.state
                .audio
                .broadcast
                .entries
                .iter()
                .map(|entry| entry.track)
                .collect::<Vec<_>>(),
            [2, 1, 2],
        );
        select_and_run(&mut rt, "music-selection-playlist");
        let dialog_bounds = |rt: &Runtime<App>| {
            rt.elements()
                .into_iter()
                .find(|item| item.key.as_deref() == Some("music-edit-dialog") && !item.exiting)
                .unwrap()
                .rect
        };
        let [_, _, width, height] = dialog_bounds(&rt);
        assert!(width >= 590.0 && height >= 480.0);
        rt.set_viewport((500.0, 400.0), 1.0);
        rt.frame(0.3);
        let [left, top, width, height] = dialog_bounds(&rt);
        assert!(left >= 15.0 && top >= 15.0);
        assert!(left + width <= 485.0 && top + height <= 385.0);
        rt.set_viewport((800.0, 760.0), 1.0);
        rt.frame(0.3);
        assert!(rt.find("music-add-to-21").is_none());
        assert!(rt.find("music-add-to-22").is_none());
        click(&mut rt, "music-add-folder-31/toggle-folder");
        click(&mut rt, "music-add-folder-32/toggle-folder");
        let parent_x = rt.find("music-add-folder-31/toggle-folder").unwrap().0;
        let child_x = rt.find("music-add-folder-32/toggle-folder").unwrap().0;
        let playlist_x = rt.find("music-add-to-22").unwrap().0;
        assert!(parent_x < child_x && child_x < playlist_x);
        click(&mut rt, "music-add-folder-31/toggle-folder");
        assert!(rt.find("music-add-to-22").is_none());
        click(&mut rt, "music-add-playlist-search");
        rt.key(KeyEvent {
            key: Key::Text("not found".into()),
            mods: Mods::default(),
        });
        rt.frame(0.3);
        assert!(rt.find("music-add-to-22").is_none());
        assert!(rt.find("music-add-no-matches").is_some());
        rt.key(KeyEvent {
            key: Key::Command('a'),
            mods: Mods {
                cmd: true,
                ..Mods::default()
            },
        });
        rt.key(KeyEvent {
            key: Key::Text("DÉST INATION".into()),
            mods: Mods::default(),
        });
        rt.frame(0.3);
        assert!(rt.find("music-add-no-matches").is_none());
        click(&mut rt, "music-add-to-22");
        assert!(rt.state.music.add_playlist_query.text.is_empty());
        let destination = rt
            .state
            .music
            .playlists
            .items
            .iter()
            .find(|p| p.id == 22)
            .unwrap();
        assert_eq!(
            destination
                .tracks
                .iter()
                .map(|entry| entry.track)
                .collect::<Vec<_>>(),
            [2, 1]
        );

        click(&mut rt, "music-select-all");
        click(&mut rt, "music-selection-create-tanda");
        let type_text = |rt: &mut Runtime<App>, value: &str| {
            for character in value.chars() {
                rt.key(KeyEvent {
                    key: Key::Text(character.to_string()),
                    mods: Mods::default(),
                });
            }
            rt.frame(0.3);
        };
        click(&mut rt, "tanda-name");
        assert!(rt
            .elements()
            .iter()
            .any(|item| item.text.as_deref() == Some("Milonga · Rodolfo BIAGI · 1941–1944")));
        rt.key(KeyEvent {
            key: Key::Command('a'),
            mods: Mods {
                cmd: true,
                ..Mods::default()
            },
        });
        type_text(&mut rt, "My tanda");
        click(&mut rt, "tanda-tags-trigger");
        click(&mut rt, "option1");
        click(&mut rt, "tanda-tags-trigger");
        click(&mut rt, "option0");
        click(&mut rt, "tanda-tags-new");
        type_text(&mut rt, "Milonga en plein air");
        click(&mut rt, "tanda-tags-add");
        click(&mut rt, "tanda-comment");
        type_text(&mut rt, "My comment");
        click(&mut rt, "tanda-rating/rating-stars/star-3");
        click(&mut rt, "tanda-create");
        assert!(rt.state.error.is_none(), "{:?}", rt.state.error);
        let created = db
            .query_row(
                "SELECT id FROM tandas WHERE title = 'My tanda' AND description = 'My comment'
             AND primary_orchestra_id = 2 AND musical_type_id = 3 AND rating = 3",
                [],
                |row| row.get::<_, i64>(0),
            )
            .unwrap();
        let tanda_tracks = || {
            db.prepare("SELECT track_id FROM tanda_tracks WHERE tanda_id = ?1 ORDER BY position")
                .unwrap()
                .query_map([created], |row| row.get::<_, i64>(0))
                .unwrap()
                .collect::<rusqlite::Result<Vec<_>>>()
                .unwrap()
        };
        assert_eq!(tanda_tracks(), [2, 1, 2]);
        let both = HashSet::from([1, 2]);
        let removed = track_memberships(&mut rt.state, &both, true).unwrap();
        let kept = track_memberships(&mut rt.state, &both, false).unwrap();
        assert_eq!(removed.len(), 3);
        assert!(removed[0].starts_with(&kept[0]) && removed[0] != kept[0]);
        assert_eq!(removed[1..], kept[1..]);
        click(&mut rt, "t-tandas");
        assert!(rt.find(&format!("tanda-{created}/tanda-tags")).is_some());
        assert!(rt
            .elements()
            .iter()
            .any(|item| item.text.as_deref() == Some("complex · Milonga en plein air")));
        assert!(rt
            .elements()
            .iter()
            .any(|item| item.text.as_deref() == Some("My tanda")));
        click(&mut rt, "t-music");

        click(&mut rt, "music-select-track-0");
        click(&mut rt, "music-select-track-1");
        click(&mut rt, "music-selection-actions-trigger");
        click(&mut rt, "music-selection-remove");
        assert_eq!(
            track_positions(rt.state.music.active_playlist().unwrap()),
            [(2, 3)]
        );
        assert!(files.iter().all(|file| file.is_file()));

        // The first selected track is also first in the tanda. Its removal must keep the tanda valid.
        select_and_run(&mut rt, "music-selection-delete");
        let elements = rt.elements();
        let labels = elements.iter().filter_map(|item| item.text.as_deref()).collect::<Vec<_>>();
        for name in ["My tanda", "Source", "Destination"] {
            assert_eq!(labels.iter().filter(|s| s.contains(':') && s.contains(name)).count(), 1);
        }
        rt.update(|_, tx| tx.focus("music-delete-confirm", true));
        rt.frame(0.3);
        rt.key(KeyEvent { key: Key::Enter, mods: Mods::default() });
        rt.frame(0.3);
        assert!(rt.find("music-delete-confirm").is_some());
        assert!(files[1].is_file());
        click(&mut rt, "music-delete-cancel");
        assert!(files[1].is_file());
        click(&mut rt, "music-selection-actions-trigger");
        click(&mut rt, "music-selection-delete");
        click(&mut rt, "music-delete-confirm");
        assert!(rt.state.error.is_none(), "{:?}", rt.state.error);
        assert!(!files[1].exists());
        assert_eq!(tanda_tracks(), [1]);
        assert_eq!(rt.state.music.tandas.iter().find(|t| t.id() == created).unwrap().tracks(), &[1]);
        assert_eq!(
            db.query_row(
                "SELECT position FROM tanda_tracks WHERE tanda_id = ?1",
                [created],
                |row| row.get::<_, i64>(0)
            )
            .unwrap(),
            1
        );

        click(&mut rt, "t-cortinas");
        select_and_run(&mut rt, "music-selection-tanda");
        click(&mut rt, "tanda-create");
        assert!(rt.state.error.is_none(), "{:?}", rt.state.error);
        assert!(db
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM tandas WHERE title = 'Other · Rodolfo BIAGI · 1954'
                    AND primary_orchestra_id = 2 AND musical_type_id = 6)",
                [],
                |row| row.get::<_, bool>(0),
            )
            .unwrap());
    }

    #[test]
    fn imports_only_selected_mixxx_playlists_and_preserves_track_metadata_and_order() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("music.sqlite");
        crate::catalog::seed_user_tracks(&path, &[1]).unwrap();
        let existing = directory.path().join("existing.mp3");
        std::fs::write(&existing, []).unwrap();
        let existing = existing.canonicalize().unwrap();
        let db = catalog::connect(&path).unwrap();
        db.execute(
            "UPDATE tracks SET title = 'My title', file_path = ?1, is_local = 1,
                 added_at = '2024-02-01 09:00:00'
             WHERE id = 1",
            [existing.to_str().unwrap()],
        )
        .unwrap();

        let mixxx_path = directory.path().join("mixxxdb.sqlite");
        let source = rusqlite::Connection::open(&mixxx_path).unwrap();
        source.execute_batch(
            "CREATE TABLE Playlists (id INTEGER PRIMARY KEY, name TEXT, position INTEGER, hidden INTEGER);
             CREATE TABLE PlaylistTracks (id INTEGER PRIMARY KEY, playlist_id INTEGER, track_id INTEGER, position INTEGER);
             CREATE TABLE track_locations (id INTEGER PRIMARY KEY, location TEXT);
             CREATE TABLE library (id INTEGER PRIMARY KEY, location INTEGER, title TEXT, artist TEXT,
                 album_artist TEXT, genre TEXT, year TEXT, bpm REAL, rating INTEGER, timesplayed INTEGER,
                 datetime_added TEXT, last_played_at TEXT);
             INSERT INTO Playlists VALUES (1, 'Same tracks', 1, 0), (2, 'Unselected', 3, 0),
                 (3, 'Empty', 2, 0), (4, 'Auto DJ', 0, 1), (5, 'Past session', 4, 2);
             INSERT INTO PlaylistTracks VALUES (1, 1, 10, 2), (2, 1, 11, 1), (3, 1, 11, 3),
                 (4, 1, 99, 4), (5, 2, 10, 1);
             INSERT INTO library VALUES
                 (10, 1, 'Mixxx title', NULL, NULL, NULL, NULL, NULL, 0, 0, '2019-01-08T10:00:00+01:00', NULL),
                 (11, 2, 'Un tango', 'Orquesta – Cantante', 'Orquesta', 'Tango', '1942-03-14',
                  128.5, 4, 3, '2020-03-10T22:00:00Z', '2024-01-10 21:00:00');",
        ).unwrap();
        source.execute_batch(
            "ALTER TABLE library ADD COLUMN comment TEXT;
             INSERT INTO PlaylistTracks VALUES (6, 1, 12, 5);
             INSERT INTO library (id, location, title, artist, genre, comment)
             VALUES (12, 3, 'Enregistrements du test', 'Francisco Fiorentino', 'Milonga', 'Instrumental');",
        ).unwrap();
        let missing = directory.path().join("cortinas").join("Un tango.flac");
        let milonga = directory.path().join("Biagi - Fiorentino - Vals.flac");
        std::fs::write(&milonga, []).unwrap();
        source.execute(
            "INSERT INTO track_locations VALUES (1, ?1), (2, ?2), (3, ?3)",
            [existing.to_str().unwrap(), missing.to_str().unwrap(), milonga.to_str().unwrap()],
        ).unwrap();
        drop(source);

        let app_path = path.clone();
        let mut rt = rune::App::new(ui::spec())
            .init(move || App::new(catalog::open(&app_path)))
            .headless_runtime((800.0, 640.0), Env::default());
        rt.frame(0.0);
        let click = |rt: &mut Runtime<App>, key: &str| {
            let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.3);
        };
        click(&mut rt, "t-music");
        click(&mut rt, "music-playlist-create-trigger");
        click(&mut rt, "music-import-playlist");
        #[cfg(target_os = "macos")]
        assert!(rt.find("music-import-apple-music").is_some());
        click(&mut rt, "music-import-mixxx");
        let (kind, options) = rt.file_dialog().unwrap();
        assert_eq!(kind, rune::FileDialogKind::Open);
        assert_eq!(options.filters[0].1, ["sqlite"]);
        rt.resolve_file_dialog(Some(mixxx_path)).unwrap();
        rt.frame(0.3);
        assert!(rt.find("music-mixxx-playlist-4").is_none());
        assert!(rt.find("music-mixxx-playlist-5").is_none());
        click(&mut rt, "music-mixxx-confirm");
        assert!(rt.state.music.playlists.items.is_empty());
        click(&mut rt, "music-mixxx-select-all");
        assert!(matches!(
            &rt.state.music.import_dialog,
            Some(ImportDialog::Playlists { selected, .. }) if *selected == ["1", "2", "3"].map(str::to_owned).into()
        ));
        click(&mut rt, "music-mixxx-select-all");
        assert!(matches!(
            &rt.state.music.import_dialog,
            Some(ImportDialog::Playlists { selected, .. }) if selected.is_empty()
        ));
        click(&mut rt, "music-mixxx-playlist-3");
        click(&mut rt, "music-mixxx-search");
        rt.key(KeyEvent {
            key: Key::Text("TRACK SÁME".into()),
            mods: Mods::default(),
        });
        rt.frame(0.3);
        assert!(rt.find("music-mixxx-playlist-3").is_none());
        assert!(rt.find("music-mixxx-playlist-2").is_none());
        click(&mut rt, "music-mixxx-playlist-1");
        click(&mut rt, "music-mixxx-confirm");
        wait_for_playlist_import(&mut rt);
        assert!(rt.state.error.is_none(), "{:?}", rt.state.error);
        assert!(matches!(
            &rt.state.music.import_dialog,
            Some(ImportDialog::MissingFiles(files)) if files == &[missing.to_str().unwrap()]
        ));
        click(&mut rt, "music-import-missing-close");
        let items = &rt.state.music.playlists.items;
        assert_eq!(items.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["Same tracks", "Empty"]);
        let playlist = rt.state.music.active_playlist().unwrap();
        let imported = playlist.tracks[0].track;
        let milonga = playlist.tracks[3].track;
        assert_eq!(playlist.tracks.iter().map(|entry| entry.track).collect::<Vec<_>>(), [imported, 1, imported, milonga]);
        assert!(items[1].tracks.is_empty());
        assert_eq!(rt.state.music.import_skipped.get(&playlist.id), Some(&1));
        assert_eq!(
            rt.state.music.results
                .iter()
                .map(|row| row.entry.unwrap())
                .collect::<Vec<_>>(),
            playlist.tracks
        );
        for index in [0, 2] {
            let entry = playlist.tracks[index];
            assert!(rt.find(&format!("music-playlist-track-{}", entry.id)).is_some());
        }
        assert!(rt.elements().iter().any(|element| {
            !element.exiting
                && element.text.as_deref().is_some_and(|text| {
                    text.starts_with(ui::missing_file_label(rt.state.language()))
                })
        }));
        let (catalog, _) = rt.state.catalog.as_ref().unwrap();
        let milonga = catalog.music_tracks.iter().find(|track| track.id == milonga).unwrap();
        assert_eq!(milonga.primary, "Rodolfo BIAGI");
        assert_eq!(milonga.track_type, "Milonga");
        assert!(milonga.singers.is_empty());
        assert!(milonga.added_at.is_some());
        let track = catalog.music_tracks.iter().find(|track| track.id == imported).unwrap();
        assert_eq!(track.file_path.as_deref(), Some(missing.as_path()));
        assert_eq!(track.title, "Un tango");
        assert_eq!(track.artist.as_deref(), Some("Orquesta – Cantante"));
        assert_eq!(track.primary, crate::library::UNKNOWN_ORCHESTRA);
        assert_eq!(track.track_type, "Tango");
        assert_eq!(track.genre.as_deref(), Some("Tango"));
        assert_eq!(track.date, "1942-03-14");
        assert_eq!(track.rating, Some(4));
        assert!(track.is_cortina);
        let existing = catalog.music_tracks.iter().find(|track| track.id == 1).unwrap();
        assert_eq!(existing.title, "My title");
        assert_eq!(existing.added_at.as_deref(), Some("2019-01-08 09:00:00"));
        let metadata = db.query_row(
            "SELECT bpm, play_count, added_at, last_played_at FROM tracks WHERE id = ?1",
            [imported],
            |row| Ok((row.get::<_, f64>(0)?, row.get::<_, i64>(1)?,
                      row.get::<_, String>(2)?, row.get::<_, String>(3)?)),
        ).unwrap();
        assert_eq!(metadata, (128.5, 3, "2020-03-10 22:00:00".into(), "2024-01-10 21:00:00".into()));
    }

    #[test]
    fn imports_multiple_files_without_suggesting_or_creating_tandas() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("music.sqlite");
        std::fs::write(&path, include_bytes!("../tandalibredb.sqlite")).unwrap();
        let fixture = |name: &str, samples: u32| {
            let size = samples * 2;
            let mut wav = b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1f\0\0\x80\x3e\0\0\x02\0\x10\0data\0\0\0\0".to_vec();
            wav[4..8].copy_from_slice(&(36 + size).to_le_bytes());
            wav[40..44].copy_from_slice(&size.to_le_bytes());
            wav.resize(44 + size as usize, 0);
            std::fs::write(directory.path().join(name), wav).unwrap();
        };
        for i in 1..=10 {
            fixture(&format!("Track {i}.wav"), 8_000);
        }
        fixture("Cortina.wav", 2_000);
        let set = directory.path().join("Set.m3u");
        std::fs::write(&set, concat!(
            "Track 1.wav\nTrack 2.wav\nTrack 3.wav\nCortina.wav\n",
            "Track 4.wav\nTrack 5.wav\nTrack 6.wav\nTrack 7.wav\nCortina.wav\n",
            "Track 8.wav\nTrack 9.wav\nTrack 10.wav\n",
        )).unwrap();
        let other = directory.path().join("Other.m3u");
        std::fs::write(&other, "Track 1.wav\nTrack 2.wav\nTrack 3.wav\nCortina.wav\nmissing.wav\n").unwrap();

        let mut rt = rune::App::new(ui::spec())
            .init(move || App::new(catalog::open(&path)))
            .headless_runtime((800.0, 640.0), Env::default());
        rt.frame(0.0);
        let click = |rt: &mut Runtime<App>, key: &str| {
            let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.3);
        };
        click(&mut rt, "t-music");
        assert!(rt.find("music-playlists-empty").is_some());
        click(&mut rt, "music-playlist-create-trigger");
        click(&mut rt, "music-import-playlist");
        click(&mut rt, "music-import-file");
        rt.resolve_file_dialog_files(Some(vec![set, other])).unwrap();
        wait_for_playlist_import(&mut rt);
        assert!(rt.state.error.is_none(), "{:?}", rt.state.error);
        assert_eq!(rt.state.music.playlists.items.len(), 2);
        assert!(rt.find("music-playlists-empty").is_none());
        let playlist = rt.state.music.playlists.items.iter().find(|item| item.name == "Set").unwrap();
        let order: Vec<_> = playlist.tracks.iter().map(|entry| entry.track).collect();
        assert_eq!(order.len(), 12);
        assert_eq!(order[3], order[8]);
        assert!(matches!(rt.state.music.import_dialog, Some(ImportDialog::MissingFiles(_))));
        assert!(rt.state.music.tandas.is_empty());
        let (_, settings) = rt.state.catalog.as_ref().unwrap();
        let saved: usize = settings.db.query_row("SELECT count(*) FROM tandas", [], |row| row.get(0)).unwrap();
        assert_eq!(saved, 0);
    }

    #[test]
    fn imports_only_selected_virtual_dj_playlists_into_nested_folders_in_track_order() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("music.sqlite");
        std::fs::write(&path, include_bytes!("../tandalibredb.sqlite")).unwrap();
        let (_, settings) = catalog::open(&path).unwrap();
        let parent: i64 = settings.db
            .query_row(
                "INSERT INTO playlist_folders (name, is_cortina) VALUES ('Milongas', 0) RETURNING id",
                [],
                |row| row.get(0),
            )
            .unwrap();
        drop(settings);
        let virtual_dj = directory.path().join("VirtualDJ");
        let modern = virtual_dj.join("MyLists");
        let lists = modern.join("Milongas.subfolders").join("2026.subfolders");
        let unused = modern.join("Other.subfolders");
        let legacy = virtual_dj.join("Playlists");
        let history = virtual_dj.join("History");
        for folder in [&lists, &unused, &legacy, &history] {
            std::fs::create_dir_all(folder).unwrap();
        }
        std::fs::write(
            lists.join("Noche.vdjfolder"),
            r#"<VirtualFolder ordered="yes">
                <song idx="2" path="cafe.mp3"/>
                <song idx="0" path="cafe.mp3" title="Café &amp; tango" artist="Biagi"/>
                <song idx="1" path="vals.mp3" title="Vals"/>
            </VirtualFolder>"#,
        )
        .unwrap();
        std::fs::write(unused.join("Unused.vdjfolder"), "invalid XML").unwrap();
        std::fs::write(legacy.join("Old.m3u8"), "#EXTM3U\nold.mp3\n").unwrap();
        std::fs::write(history.join("Session.m3u"), "session.mp3\n").unwrap();

        let mut rt = rune::App::new(ui::spec())
            .init(move || App::new(catalog::open(&path)))
            .headless_runtime((800.0, 640.0), Env::default());
        rt.frame(0.0);
        let click = |rt: &mut Runtime<App>, key: &str| {
            let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.3);
        };
        click(&mut rt, "t-music");
        click(&mut rt, "music-playlist-create-trigger");
        click(&mut rt, "music-import-playlist");
        click(&mut rt, "music-import-virtual-dj");
        assert_eq!(rt.file_dialog().unwrap().0, rune::FileDialogKind::Folder);
        rt.resolve_file_dialog(Some(virtual_dj)).unwrap();
        wait_for_playlist_import(&mut rt);
        assert!(rt.find("music-virtual-dj-playlist-3").is_none());
        click(&mut rt, "music-virtual-dj-confirm");
        assert!(rt.state.music.playlists.items.is_empty());
        click(&mut rt, "music-virtual-dj-playlist-2");
        click(&mut rt, "music-virtual-dj-search");
        rt.key(KeyEvent {
            key: Key::Text("noche".into()),
            mods: Mods::default(),
        });
        rt.frame(0.3);
        assert!(rt.find("music-virtual-dj-playlist-2").is_none());
        click(&mut rt, "music-virtual-dj-playlist-0");
        click(&mut rt, "music-virtual-dj-confirm");
        wait_for_playlist_import(&mut rt);
        assert!(rt.state.error.is_none(), "{:?}", rt.state.error);

        let playlists = &rt.state.music.playlists.items;
        assert_eq!(
            playlists.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(),
            ["Noche", "Old"]
        );
        let folders = &rt.state.music.playlists.folders;
        assert_eq!(folders.len(), 2);
        let nested = folders.iter().find(|folder| folder.name == "2026").unwrap();
        assert_eq!(nested.parent, Some(parent));
        assert_eq!(playlists[0].folders, [nested.id]);
        assert!(playlists[1].folders.is_empty());
        assert!(rt.state.music.expanded_folders.contains(&parent));
        assert!(rt.state.music.expanded_folders.contains(&nested.id));
        let (catalog, settings) = rt.state.catalog.as_ref().unwrap();
        let titles: Vec<_> = playlists[0]
            .tracks
            .iter()
            .map(|entry| {
                let track = catalog.music_tracks.iter().find(|t| t.id == entry.track).unwrap();
                track.title.as_str()
            })
            .collect();
        assert_eq!(titles, ["Café & tango", "Vals", "Café & tango"]);
        assert_eq!(playlists[1].tracks.len(), 1);
        assert!(matches!(
            &rt.state.music.import_dialog,
            Some(ImportDialog::MissingFiles(files)) if files.len() == 3
        ));
        let tandas: i64 = settings.db
            .query_row("SELECT count(*) FROM tandas", [], |row| row.get(0))
            .unwrap();
        assert_eq!(tandas, 0);
    }

    #[test]
    fn imports_selected_traktor_playlist_with_nested_folder_and_track_order() {
        let directory = tempfile::tempdir().unwrap();
        let db_path = directory.path().join("music.sqlite");
        std::fs::write(&db_path, include_bytes!("../tandalibredb.sqlite")).unwrap();
        let nml = directory.path().join("collection.nml");
        std::fs::write(
            directory.path().join("Café.wav"),
            include_bytes!("test_audio/tone.wav"),
        )
        .unwrap();
        std::fs::write(
            &nml,
            r#"<NML VERSION="20">
                <COLLECTION>
                    <ENTRY TITLE="Café &amp; tango" ARTIST="Biagi">
                        <LOCATION DIR="/:" FILE="Café.wav" VOLUME=""/>
                    </ENTRY>
                </COLLECTION>
                <PLAYLISTS>
                    <NODE TYPE="FOLDER" NAME="$ROOT"><SUBNODES>
                        <NODE TYPE="FOLDER" NAME="Milongas"><SUBNODES>
                            <NODE TYPE="PLAYLIST" NAME="Noche"><PLAYLIST>
                                <ENTRY><PRIMARYKEY TYPE="TRACK" KEY="/:Café.wav"/></ENTRY>
                                <ENTRY><PRIMARYKEY TYPE="TRACK" KEY="/:Absent.mp3"/></ENTRY>
                                <ENTRY><PRIMARYKEY TYPE="TRACK" KEY="/:Café.wav"/></ENTRY>
                                <ENTRY><PRIMARYKEY TYPE="TRACK" KEY="/:Unsupported.txt"/></ENTRY>
                            </PLAYLIST></NODE>
                        </SUBNODES></NODE>
                        <NODE TYPE="PLAYLIST" NAME="Other"><PLAYLIST/></NODE>
                        <NODE TYPE="SMARTLIST" NAME="Smart"><SMARTLIST/></NODE>
                    </SUBNODES></NODE>
                </PLAYLISTS>
            </NML>"#,
        )
        .unwrap();
        let mut rt = rune::App::new(ui::spec())
            .init(move || App::new(catalog::open(&db_path)))
            .headless_runtime((800.0, 640.0), Env::default());
        rt.frame(0.0);
        let click = |rt: &mut Runtime<App>, key: &str| {
            let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.3);
        };
        click(&mut rt, "t-music");
        click(&mut rt, "music-playlist-create-trigger");
        click(&mut rt, "music-import-playlist");
        click(&mut rt, "music-import-traktor");
        assert_eq!(rt.file_dialog().unwrap().0, rune::FileDialogKind::Open);
        rt.resolve_file_dialog(Some(nml)).unwrap();
        wait_for_playlist_import(&mut rt);
        assert!(rt.find("music-traktor-playlist-1").is_some());
        assert!(rt.find("music-traktor-playlist-2").is_none());
        click(&mut rt, "music-traktor-playlist-0");
        click(&mut rt, "music-traktor-confirm");
        wait_for_playlist_import(&mut rt);
        assert!(rt.state.error.is_none(), "{:?}", rt.state.error);

        let playlists = &rt.state.music.playlists;
        assert_eq!(playlists.items.len(), 1);
        let playlist = &playlists.items[0];
        assert_eq!(playlist.name, "Noche");
        assert_eq!(playlists.folders.len(), 1);
        assert_eq!(playlists.folders[0].name, "Milongas");
        assert_eq!(playlist.folders, [playlists.folders[0].id]);
        let tracks = &playlist.tracks;
        assert_eq!(tracks.len(), 3);
        assert_eq!(tracks[0].track, tracks[2].track);
        assert_ne!(tracks[0].track, tracks[1].track);
        assert_eq!(rt.state.music.import_skipped.get(&playlist.id), Some(&1));
        assert!(matches!(
            &rt.state.music.import_dialog,
            Some(ImportDialog::MissingFiles(files))
                if files == &[directory.path().join("Absent.mp3").to_str().unwrap()]
        ));
    }

    #[test]
    fn imports_and_exports_a_playlist_preserving_file_order_and_repeated_tracks() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("music.sqlite");
        crate::catalog::seed_user_tracks(&path, &[1]).unwrap();
        let existing = directory.path().join("Café.flac");
        std::fs::write(&existing, []).unwrap();
        let mut tagged = b"ID3\x03\0\0\0\0\0\x0fTBPM\0\0\0\x05\0\0\0".to_vec();
        tagged.extend_from_slice(b"93.5");
        library::tests::write_click_track(&mut tagged);
        std::fs::write(directory.path().join("Vals.wav"), tagged).unwrap();
        let db = catalog::connect(&path).unwrap();
        db.execute(
            "UPDATE tracks SET file_path = ?1, is_local = 1, bpm = 111 WHERE id = 1",
            [existing.to_str().unwrap()],
        )
        .unwrap();
        let playlist_path = directory.path().join("Milonga.m3u8");
        std::fs::write(
            &playlist_path,
            "\u{feff}#EXTM3U\nVals.wav\n#EXTINF:120,Café\nCafé.flac\n\
             absent.mp3\nhttps://example.com/live.mp3\nVals.wav\n",
        )
        .unwrap();

        let app_path = path.clone();
        let mut rt = rune::App::new(ui::spec())
            .init(move || App::new(catalog::open(&app_path)))
            .headless_runtime((800.0, 640.0), Env::default());
        rt.frame(0.0);
        let click = |rt: &mut Runtime<App>, key: &str| {
            let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.3);
        };
        click(&mut rt, "t-music");
        let (_, trigger_y) = rt.find("music-playlist-create-trigger").unwrap();
        let root_y = rt.find("music-all-tracks").unwrap().1;
        assert!(rt.find("music-playlist-search").unwrap().1 < root_y);
        assert!(root_y < rt.find("music-playlists-empty").unwrap().1);
        assert!(rt.find("music-playlists-empty").unwrap().1 < trigger_y);
        assert!(rt.find("music-all-tracks-check").is_some());
        click(&mut rt, "music-playlist-create-trigger");
        assert!(rt.find("music-import-playlist").unwrap().1 < trigger_y);
        assert!(rt.find("music-new-playlist").unwrap().1 < rt.find("music-import-playlist").unwrap().1);
        click(&mut rt, "music-import-playlist");
        click(&mut rt, "music-import-file");
        assert_eq!(rt.file_dialog().unwrap().0, rune::FileDialogKind::Open);
        rt.resolve_file_dialog_files(None).unwrap();
        rt.frame(0.3);
        assert!(rt.state.music.playlists.items.is_empty());
        click(&mut rt, "music-playlist-create-trigger");
        click(&mut rt, "music-import-playlist");
        click(&mut rt, "music-import-file");
        rt.resolve_file_dialog_files(Some(vec![playlist_path])).unwrap();
        wait_for_playlist_import(&mut rt);
        assert!(matches!(
            &rt.state.music.import_dialog,
            Some(ImportDialog::MissingFiles(files))
                if files == &[directory.path().join("absent.mp3").to_str().unwrap()]
        ));
        click(&mut rt, "music-import-missing-management");
        assert!(matches!(
            rt.state.audio.reference_panel_mut().map(|panel| &panel.section),
            Some(crate::reference_ui::SettingsSection::Management)
        ));
        assert!(rt.find("repair-check").is_some());
        rt.key(KeyEvent {
            key: Key::Escape,
            mods: Mods::default(),
        });
        rt.frame(0.3);

        let playlist = rt.state.music.active_playlist().unwrap();
        assert_eq!(playlist.name, "Milonga");
        let (catalog, _) = rt.state.catalog.as_ref().unwrap();
        assert_eq!(catalog.music_tracks.len(), 3);
        let added = catalog.music_tracks.iter().find(|t| t.title == "Vals").unwrap();
        assert_eq!(added.bpm, Some(93.5));
        assert_eq!(catalog.find_track(1).unwrap().bpm, Some(111.0));
        let added_id = added.id;
        let missing_id = catalog.music_tracks.iter().find(|t| t.title == "absent").unwrap().id;
        let playlist_id = playlist.id;
        assert_eq!(
            playlist
                .tracks
                .iter()
                .map(|entry| entry.track)
                .collect::<Vec<_>>(),
            [added_id, 1, missing_id, added_id]
        );
        assert_eq!(rt.state.music.results.len(), 4);
        assert_eq!(rt.state.music.import_skipped.get(&playlist.id), Some(&1));

        let (reopened, mut settings) = catalog::open(&path).unwrap();
        assert_eq!(reopened.find_track(added_id).unwrap().bpm, Some(93.5));
        assert_eq!(
            settings.playlists().unwrap().items[0].tracks,
            playlist.tracks
        );
        assert!(rt.find("music-all-tracks-check").is_none());
        click(&mut rt, "music-all-tracks");
        assert!(rt.find("music-all-tracks-check").is_some());
        assert!(rt.elements().iter().any(|element| {
            !element.exiting
                && element.text.as_deref().is_some_and(|text| {
                    text.strip_prefix(ui::missing_file_label(rt.state.language()))
                        .and_then(|heading| heading.strip_prefix(" — "))
                        .and_then(|heading| heading.split(" · ").next())
                        == Some("absent")
                })
        }));
        click(&mut rt, &format!("music-playlist-root-{playlist_id}/select-playlist"));
        let edit = format!("music-playlist-root-{playlist_id}/edit-playlist");
        click(&mut rt, &edit);
        click(&mut rt, "music-export-playlist");
        let (kind, options) = rt.file_dialog().unwrap();
        assert_eq!(kind, rune::FileDialogKind::Save);
        assert_eq!(options.file_name.as_deref(), Some("Milonga.m3u8"));
        rt.resolve_file_dialog(None).unwrap();
        rt.frame(0.3);
        let export_dir = directory.path().join("exports");
        std::fs::create_dir(&export_dir).unwrap();
        let exported = export_dir.join("copy.m3u8");
        click(&mut rt, "music-export-playlist");
        rt.resolve_file_dialog(Some(exported.clone())).unwrap();
        rt.frame(0.3);
        let exported = playlist_import::read(&exported, Language::French).unwrap();
        assert_eq!(exported.name, "Milonga");
        let vals = directory.path().join("Vals.wav").canonicalize().unwrap();
        assert_eq!(
            exported.tracks.into_iter().map(|track| PathBuf::from(track.file)).collect::<Vec<_>>(),
            [
                vals.clone(),
                existing.canonicalize().unwrap(),
                directory.path().join("absent.mp3"),
                vals,
            ]
        );
        rt.key(KeyEvent {
            key: Key::Escape,
            mods: Mods::default(),
        });
        rt.frame(0.3);

        right_click_track(&mut rt, "music-track-actions-0-trigger");
        click(&mut rt, "music-menu-remove-track");
        let playlist = rt.state.music.active_playlist().unwrap();
        assert_eq!(
            playlist
                .tracks
                .iter()
                .map(|entry| entry.position)
                .collect::<Vec<_>>(),
            [2, 3, 4]
        );
        let added_file = directory.path().join("Vals.wav");
        assert!(added_file.is_file());
        assert_eq!(rt.state.catalog.as_ref().unwrap().0.music_tracks.len(), 3);

        right_click_track(&mut rt, "music-track-actions-2-trigger");
        click(&mut rt, "music-menu-delete-track");
        assert!(added_file.is_file());
        click(&mut rt, "music-delete-cancel");
        assert!(added_file.is_file());
        right_click_track(&mut rt, "music-track-actions-2-trigger");
        click(&mut rt, "music-menu-delete-track");
        click(&mut rt, "music-delete-confirm");
        assert!(!added_file.exists());
        assert_eq!(
            track_positions(rt.state.music.active_playlist().unwrap()),
            [(1, 2), (missing_id, 3)]
        );
        let gone: bool = db
            .query_row(
                "SELECT NOT EXISTS (SELECT 1 FROM tracks WHERE id = ?1)",
                [added_id],
                |r| r.get(0),
            )
            .unwrap();
        assert!(gone);

        click(&mut rt, &edit);
        click(&mut rt, "music-delete-playlist");
        click(&mut rt, "music-delete-cancel");
        assert!(rt.state.music.active_playlist().is_some());
        click(&mut rt, &edit);
        click(&mut rt, "music-delete-playlist");
        click(&mut rt, "music-delete-confirm");
        assert!(rt.state.music.playlists.items.is_empty());
        assert!(rt.state.music.active.is_none());
        assert!(settings.playlists().unwrap().items.is_empty());
        assert!(existing.is_file());
        assert!(rt.state.catalog.as_ref().unwrap().0.music_tracks.iter().any(|track| track.id == 1));
    }

    #[test]
    fn music_filters_local_user_tracks_and_persists_playlist_edits_through_the_ui() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("music.sqlite");
        crate::catalog::seed_user_tracks(&path, &[1, 2, 3]).unwrap();
        let db = catalog::connect(&path).unwrap();
        db.execute_batch(
            "UPDATE tracks SET title = 'Café du bal', file_path = '/music/cafe.flac', bpm = 123.5,
                is_local = 1 WHERE id = 1;
             UPDATE tracks SET title = 'Valse du soir', is_local = 1 WHERE id = 2;
             UPDATE tracks SET is_local = 0 WHERE id = 3;
             UPDATE builtin_tracks SET is_local = 1 WHERE id = 4;
             INSERT INTO playlists (id, name) VALUES (10, 'Milongá');
             INSERT INTO playlist_tracks (playlist_id, track_id, position)
             VALUES (10, 2, 1), (10, 3, 2), (10, 4, 3), (10, 1, 4);",
        )
        .unwrap();

        let app_path = path.clone();
        let mut rt = rune::App::new(ui::spec())
            .init(move || App::new(catalog::open(&app_path)))
            .headless_runtime((640.0, 560.0), Env::default());
        rt.frame(0.0);
        let click = |rt: &mut Runtime<App>, key: &str| {
            let (x, y) = rt
                .find(key)
                .unwrap_or_else(|| panic!("Missing control: {key}"));
            rt.pointer_move(x, y);
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.3);
        };
        let type_text = |rt: &mut Runtime<App>, value: &str| {
            for character in value.chars() {
                rt.key(KeyEvent {
                    key: Key::Text(character.to_string()),
                    mods: Mods::default(),
                });
                rt.frame(1.0 / 60.0);
            }
            rt.frame(0.3);
        };
        let select_all = |rt: &mut Runtime<App>| {
            rt.key(KeyEvent {
                key: Key::Command('a'),
                mods: Mods {
                    cmd: true,
                    ..Mods::default()
                },
            });
            rt.frame(1.0 / 60.0);
        };
        let drag = |rt: &mut Runtime<App>, from: &str, to: &str, dy: f32| {
            let (x, y) = rt
                .find(from)
                .unwrap_or_else(|| panic!("Missing drag source: {from}"));
            let (to_x, to_y) = rt
                .find(to)
                .unwrap_or_else(|| panic!("Missing drop target: {to}"));
            rt.pointer_move(x, y);
            rt.pointer_down(x, y);
            rt.frame(1.0 / 60.0);
            rt.pointer_move(to_x, to_y + dy);
            rt.frame(1.0 / 60.0);
            assert!(
                rt.state.music.drop_target().is_some(),
                "could not drag {from} to {to}"
            );
            rt.pointer_up(to_x, to_y + dy);
            rt.frame(0.3);
        };
        let result_ids = |rt: &Runtime<App>| {
            let (catalog, _) = rt.state.catalog.as_ref().unwrap();
            rt.state
                .music
                .results
                .iter()
                .map(|result| catalog.music_tracks[result.index].id)
                .collect::<Vec<_>>()
        };

        click(&mut rt, "t-music");
        assert_eq!(
            rt.state
                .music
                .playlists
                .items
                .iter()
                .map(|p| p.id)
                .collect::<Vec<_>>(),
            [10]
        );
        assert_eq!(rt.state.music.results.len(), 2);
        click(&mut rt, "music-playlist-root-10/select-playlist");
        assert_eq!(result_ids(&rt), [2, 1]);
        click(&mut rt, "music-search");
        type_text(&mut rt, "cafe bal");
        assert_eq!(result_ids(&rt), [1]);

        click(&mut rt, "music-playlist-create-trigger");
        click(&mut rt, "music-new-playlist");
        click(&mut rt, "music-edit-name");
        type_text(&mut rt, "Soirée");
        click(&mut rt, "playlist-icon-record");
        click(&mut rt, "music-edit-description");
        type_text(&mut rt, "Première description");
        click(&mut rt, "music-edit-create");
        let new_playlist = rt.state.music.active.unwrap();
        assert_ne!(new_playlist, 10);
        assert!(rt.state.music.results.is_empty());
        let root_playlist = format!("music-playlist-root-{new_playlist}");
        let root_source = format!("{root_playlist}/select-playlist");
        let saved_icon = || {
            db.query_row("SELECT icon FROM playlists WHERE id = ?1", [new_playlist], |row| {
                row.get::<_, Option<String>>(0)
            })
            .unwrap()
        };
        assert_eq!(saved_icon().as_deref(), Some("record"));
        assert!(rt.find(&format!("{root_source}/icon")).is_some());
        assert!(rt.find("playlist-title-icon").unwrap().0 < rt.find("music-list-title").unwrap().0);
        drag(
            &mut rt,
            &root_source,
            "music-playlist-root-10/select-playlist",
            -8.0,
        );
        assert_eq!(rt.state.music.playlists.items[0].id, new_playlist);
        let edit_playlist = format!("{root_playlist}/edit-playlist");
        click(&mut rt, &edit_playlist);
        assert_eq!(rt.state.music.playlist_icon.as_deref(), Some("record"));
        click(&mut rt, "music-edit-name");
        select_all(&mut rt);
        type_text(&mut rt, "Soirée Tango");
        click(&mut rt, "music-edit-description");
        select_all(&mut rt);
        type_text(&mut rt, "Playlist du samedi");
        click(&mut rt, "music-edit-create");
        assert_eq!(saved_icon().as_deref(), Some("record"));

        click(&mut rt, &edit_playlist);
        click(&mut rt, "playlist-icon-default");
        click(&mut rt, "music-edit-create");
        assert_eq!(saved_icon(), None);

        click(&mut rt, "music-new-folder");
        click(&mut rt, "music-edit-name");
        type_text(&mut rt, "Archives");
        click(&mut rt, "music-edit-create");
        let folder = rt.state.music.playlists.folders[0].id;
        let drop_folder = format!("music-drop-folder-{folder}");
        let other_playlist = "music-playlist-root-10/select-playlist";
        assert!(rt.find(&drop_folder).unwrap().1 < rt.find(&root_source).unwrap().1);
        click(&mut rt, &drop_folder);
        drag(&mut rt, &root_source, &drop_folder, 0.0);
        let grouped_playlist = format!("music-playlist-{folder}-{new_playlist}/select-playlist");
        assert!(rt.find(&grouped_playlist).is_some());
        drag(&mut rt, &grouped_playlist, "music-all-tracks", 0.0);
        assert!(rt.find(&root_source).is_some());
        drag(&mut rt, &root_source, &drop_folder, 0.0);

        click(&mut rt, "music-all-tracks");
        click(&mut rt, "music-search");
        type_text(&mut rt, "cafe");
        right_click_track(&mut rt, "music-track-actions-0-trigger");
        click(&mut rt, "music-menu-add-existing");
        click(&mut rt, &format!("music-add-to-{new_playlist}"));
        click(&mut rt, "music-playlist-search");
        type_text(&mut rt, "soiree");
        assert!(rt.find("music-playlist-root-10").is_none());
        click(&mut rt, &grouped_playlist);
        assert_eq!(result_ids(&rt), [1]);

        right_click_track(&mut rt, "music-track-actions-0-trigger");
        click(&mut rt, "music-menu-create-playlist");
        click(&mut rt, "music-edit-name");
        type_text(&mut rt, "Nouvelle sélection");
        click(&mut rt, "music-edit-create");
        let with_track = rt.state.music.active.unwrap();
        assert_eq!(result_ids(&rt), [1]);
        let created = format!("music-playlist-root-{with_track}/select-playlist");
        drag(&mut rt, &created, other_playlist, -8.0);
        right_click_track(&mut rt, "music-track-actions-0-trigger");
        click(&mut rt, "music-menu-edit-track");
        click(&mut rt, "music-track-title");
        select_all(&mut rt);
        type_text(&mut rt, "Café renommé");
        assert!(rt.find("music-track-artist").is_none());
        click(&mut rt, "music-track-cortina");
        assert!(rt.find("music-track-orchestra-trigger").is_none());
        assert!(rt.find("music-track-artist").is_some());
        click(&mut rt, "music-track-cortina");
        assert!(rt.find("music-track-orchestra-trigger").is_some());
        click(&mut rt, "music-track-type-trigger");
        assert!(!rt
            .elements()
            .iter()
            .any(|e| e.text.as_deref() == Some("Cortina")));
        click(&mut rt, "option1");
        click(&mut rt, "music-track-type-trigger");
        click(&mut rt, "option0");
        click(&mut rt, "music-track-type-new");
        type_text(&mut rt, "Type personnel");
        rt.key(KeyEvent {
            key: Key::Enter,
            mods: Mods::default(),
        });
        rt.frame(0.3);
        assert!(rt.find("music-track-type-new").is_none());
        click(&mut rt, "music-track-orchestra-create");
        click(&mut rt, "music-track-orchestra-new");
        type_text(&mut rt, "Orchestre personnel");
        click(&mut rt, "music-track-orchestra-add");
        click(&mut rt, "music-track-color-trigger");
        click(&mut rt, "music-track-color-content/body/raspberry");
        click(&mut rt, "music-track-save");
        let (catalog, _) = rt.state.catalog.as_ref().unwrap();
        let edited = catalog.music_tracks.iter().find(|t| t.id == 1).unwrap();
        assert_eq!(edited.track_type, "Type personnel");
        assert_eq!(edited.primary, "Orchestre personnel");
        assert_eq!(edited.bpm, Some(123.5));

        right_click_track(&mut rt, "music-track-actions-0-trigger");
        click(&mut rt, "music-menu-edit-track");
        assert!(rt.find("music-track-orchestra-trigger").is_some());
        click(&mut rt, "music-track-cortina");
        assert!(rt.find("music-track-orchestra-trigger").is_none());
        click(&mut rt, "music-track-artist");
        type_text(&mut rt, "Artiste privé");
        click(&mut rt, "music-track-genre");
        type_text(&mut rt, "Soul");
        click(&mut rt, "music-track-date");
        select_all(&mut rt);
        type_text(&mut rt, "1945-02-30");
        click(&mut rt, "music-track-save");
        assert!(rt.state.music.track_form.is_some());
        click(&mut rt, "music-track-date");
        select_all(&mut rt);
        type_text(&mut rt, "1945-02");
        let (x, y) = rt.find("music-track-form-scroll").unwrap();
        rt.wheel(x, y, -140.0);
        rt.frame(0.3);
        assert!(rt.find("music-track-singers-new").is_none());
        click(&mut rt, "music-track-singers-trigger");
        click(&mut rt, "music-track-singers-option-1");
        click(&mut rt, "music-track-singers-create");
        rt.wheel(x, y, -90.0);
        rt.frame(0.3);
        click(&mut rt, "music-track-singers-new");
        type_text(&mut rt, "Voix personnelle");
        click(&mut rt, "music-track-singers-add");
        assert!(rt.find("music-track-singers-new").is_none());
        let (x, y) = rt.find("music-track-form-scroll").unwrap();
        rt.wheel(x, y, -400.0);
        rt.frame(0.3);
        assert!(rt.find("music-track-tags-new").is_none());
        click(&mut rt, "music-track-tags-trigger");
        click(&mut rt, "option1");
        click(&mut rt, "music-track-tags-create");
        click(&mut rt, "music-track-tags-new");
        type_text(&mut rt, "Tag personnel");
        click(&mut rt, "music-track-tags-add");
        rt.wheel(x, y, -160.0);
        rt.frame(0.3);
        click(&mut rt, "music-track-comments");
        type_text(&mut rt, "À jouer en fin de soirée");
        click(&mut rt, "music-track-save");
        assert!(rt.state.music.track_form.is_none());
        assert_eq!(result_ids(&rt), [1]);
        click(&mut rt, "music-all-tracks");
        assert!(!result_ids(&rt).contains(&1));

        let (catalog, mut settings) = catalog::open(&path).unwrap();
        let edited = catalog.music_tracks.iter().find(|t| t.id == 1).unwrap();
        assert_eq!(edited.title, "Café renommé");
        assert_eq!(edited.artist.as_deref(), Some("Artiste privé"));
        assert!(edited.is_cortina);
        assert_eq!(edited.track_type, "Type personnel");
        assert_eq!(edited.genre.as_deref(), Some("Soul"));
        assert!(edited.singers.len() >= 2);
        assert!(edited.singers.iter().any(|name| name == "Voix personnelle"));
        let (comments, tags, color): (String, i64, String) = settings.db.query_row(
            "SELECT comments, (SELECT count(*) FROM track_tags WHERE track_id = 1), display_color
             FROM tracks WHERE id = 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        ).unwrap();
        assert_eq!(comments, "À jouer en fin de soirée");
        assert_eq!(tags, 2);
        assert_eq!(color, "raspberry");
        assert_eq!(edited.date, "1945-02");
        assert_eq!(edited.primary, crate::library::UNKNOWN_ORCHESTRA);
        assert_eq!(edited.credit(), "Artiste privé");
        assert_eq!(
            edited.file_path.as_deref(),
            Some(std::path::Path::new("/music/cafe.flac"))
        );
        assert!(!catalog.orchestras.iter().any(|o| o.name == edited.primary));
        let playlists = settings.playlists().unwrap();
        assert_eq!(
            playlists.items.iter().map(|p| p.id).collect::<Vec<_>>(),
            [with_track, 10, new_playlist]
        );
        assert_eq!(track_positions(&playlists.items[0]), [(1, 1)]);
        assert_eq!(playlists.items[2].folders, [folder]);
        assert_eq!(track_positions(&playlists.items[2]), [(1, 1)]);
        assert_eq!(playlists.items[2].name, "Soirée Tango");
        assert_eq!(
            playlists.items[2].description.as_deref(),
            Some("Playlist du samedi")
        );

        click(&mut rt, "t-cortinas");
        assert_eq!(result_ids(&rt), [1]);
        assert!(rt.find("music-playlists-empty").is_some());
        click(&mut rt, "music-playlist-search");
        type_text(&mut rt, "introuvable");
        assert!(rt.find("music-playlists-empty").is_none());
        select_all(&mut rt);
        rt.key(KeyEvent {
            key: Key::Backspace,
            mods: Mods::default(),
        });
        rt.frame(0.3);
        assert!(rt.find("music-playlists-empty").is_some());
        click(&mut rt, "music-search");
        type_text(&mut rt, "tag personnel");
        assert_eq!(result_ids(&rt), [1]);
        click(&mut rt, "music-advanced-search");
        click(&mut rt, "music-tag-filter-trigger");
        click(&mut rt, "option1");
        assert_eq!(result_ids(&rt), [1]);
        click(&mut rt, "clear-search");
        click(&mut rt, "music-reset-filters");
        assert!(rt.find(other_playlist).is_none());
        right_click_track(&mut rt, "music-track-actions-0-trigger");
        click(&mut rt, "music-menu-create-playlist");
        click(&mut rt, "music-edit-name");
        type_text(&mut rt, "Fin de bal");
        click(&mut rt, "music-edit-create");
        assert!(rt.find("music-playlists-empty").is_none());
        assert_eq!(result_ids(&rt), [1]);
        let cortina_playlist = rt.state.music.active_playlist().unwrap();
        assert!(cortina_playlist.is_cortina);
        let id = cortina_playlist.id;
        let (_, export) = settings.export_playlist(id).unwrap();
        assert!(export.contains("/music/cafe.flac"));

        assert!(rt.find(&drop_folder).is_none());
        click(&mut rt, "music-new-folder");
        click(&mut rt, "music-edit-name");
        type_text(&mut rt, "Archives");
        click(&mut rt, "music-edit-create");
        let cortina_folder = rt
            .state
            .music
            .playlists
            .folders
            .iter()
            .find(|folder| folder.is_cortina)
            .unwrap()
            .id;
        let cortina_root = format!("music-drop-folder-{cortina_folder}");
        let root_cortina = format!("music-playlist-root-{id}/select-playlist");
        assert!(rt.find(&cortina_root).unwrap().1 < rt.find(&root_cortina).unwrap().1);
        drag(&mut rt, &root_cortina, &cortina_root, 0.0);
        let edit_cortina_folder = format!("music-folder-{cortina_folder}/edit-folder");
        click(&mut rt, &edit_cortina_folder);
        assert_eq!(rt.state.music.name.text, "Archives");
        assert!(rt.find("music-edit-description").is_none());
        click(&mut rt, "music-edit-name");
        select_all(&mut rt);
        type_text(&mut rt, "Archives du bal");
        click(&mut rt, "music-edit-create");
        let grouped_cortina = format!("music-playlist-{cortina_folder}-{id}/select-playlist");
        assert!(rt.find(&grouped_cortina).is_some());

        let create_subfolder = |rt: &mut Runtime<App>, parent, name| {
            click(rt, &format!("music-folder-create-{parent}-trigger"));
            click(rt, "music-folder-new-subfolder");
            click(rt, "music-edit-name");
            type_text(rt, name);
            click(rt, "music-edit-create");
            let folder = rt
                .state
                .music
                .playlists
                .folders
                .iter()
                .find(|folder| folder.name == name)
                .unwrap();
            assert!(folder.is_cortina);
            assert_eq!(folder.parent, Some(parent));
            folder.id
        };
        click(&mut rt, &cortina_root);
        let evening = create_subfolder(&mut rt, cortina_folder, "Soirée");
        let evening_drop = format!("music-drop-folder-{evening}");
        assert!(rt.find(&evening_drop).unwrap().1 < rt.find(&grouped_cortina).unwrap().1);
        let end = create_subfolder(&mut rt, evening, "Dernière heure");
        let end_drop = format!("music-drop-folder-{end}");
        rt.frame(0.3);
        drag(&mut rt, &grouped_cortina, &end_drop, 0.0);
        let nested_cortina = format!("music-playlist-{end}-{id}/select-playlist");
        click(&mut rt, &end_drop);
        assert!(rt.find(&nested_cortina).is_none());
        click(&mut rt, &format!("music-folder-create-{end}-trigger"));
        click(&mut rt, "music-folder-new-playlist");
        click(&mut rt, "music-edit-name");
        type_text(&mut rt, "Dernière danse");
        click(&mut rt, "music-edit-create");
        let new_cortina = rt.state.music.active_playlist().unwrap();
        assert!(new_cortina.is_cortina);
        assert_eq!(new_cortina.folders, [end]);
        let new_cortina = new_cortina.id;
        assert!(rt.find(&format!("music-playlist-{end}-{new_cortina}/select-playlist")).is_some());

        click(&mut rt, &cortina_root);
        assert!(rt.find(&end_drop).is_none());
        click(&mut rt, "music-playlist-search");
        type_text(&mut rt, "fin de bal");
        assert!(rt.find(&nested_cortina).is_some());
        click(&mut rt, &format!("music-folder-{evening}/edit-folder"));
        click(&mut rt, "music-delete-folder");
        click(&mut rt, "music-delete-confirm");
        assert!(rt.find(&nested_cortina).is_some());
        click(&mut rt, "music-playlist-search");
        select_all(&mut rt);
        rt.key(KeyEvent {
            key: Key::Backspace,
            mods: Mods::default(),
        });
        rt.frame(0.3);
        assert!(rt.find(&nested_cortina).is_none());

        click(&mut rt, "t-music");
        assert!(rt.find(&edit_cortina_folder).is_none());
        assert!(rt.find(&end_drop).is_none());
        let edit_folder = format!("music-folder-{folder}/edit-folder");
        click(&mut rt, &edit_folder);
        assert_eq!(rt.state.music.name.text, "Archives");
        click(&mut rt, "music-delete-folder");
        click(&mut rt, "music-delete-cancel");
        assert!(rt.find(&grouped_playlist).is_some());
        click(&mut rt, &edit_folder);
        click(&mut rt, "music-delete-folder");
        click(&mut rt, "music-delete-confirm");
        assert!(rt.find(&root_source).is_some());
        let playlists = settings.playlists().unwrap();
        assert_eq!(playlists.folders.len(), 2);
        assert_eq!(playlists.folders[0].id, cortina_folder);
        assert_eq!(playlists.folders[0].name, "Archives du bal");
        assert_eq!(playlists.folders[1].id, end);
        assert_eq!(playlists.folders[1].parent, Some(cortina_folder));
        let created_in_folder = playlists.items.iter().find(|p| p.id == new_cortina).unwrap();
        assert_eq!(created_in_folder.folders, [end]);
        for (playlist_id, folders) in [(new_playlist, &[][..]), (id, &[end][..])] {
            let playlist = playlists
                .items
                .iter()
                .find(|p| p.id == playlist_id)
                .unwrap();
            assert_eq!(playlist.folders, folders);
            assert_eq!(track_positions(playlist), [(1, 1)]);
        }
        click(&mut rt, other_playlist);
        assert_eq!(result_ids(&rt), [2, 1]);
        click(&mut rt, "t-cortinas");
        click(&mut rt, &cortina_root);
        assert!(rt.find(&nested_cortina).is_some());
    }

    #[test]
    fn dragging_near_the_sidebar_edge_reaches_playlists_below_the_fold() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("music.sqlite");
        std::fs::write(&path, include_bytes!("../tandalibredb.sqlite")).unwrap();
        let db = catalog::connect(&path).unwrap();
        db.execute_batch(
            "WITH RECURSIVE ids(id) AS (
                 SELECT 10 UNION ALL SELECT id + 1 FROM ids WHERE id < 40
             )
             INSERT INTO playlists (id, name) SELECT id, 'Playlist ' || id FROM ids;",
        )
        .unwrap();
        let mut rt = rune::App::new(ui::spec())
            .init(move || App::new(catalog::open(&path)))
            .headless_runtime((640.0, 480.0), Env::default());
        rt.frame(0.0);
        let (x, y) = rt.find("t-music").unwrap();
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.3);
        let (x, y) = rt.find("music-playlist-root-10/select-playlist").unwrap();
        let [_, top, _, height] = rt.state.music.viewport.rect.get();
        let bottom = top + height - 1.0;
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.frame(1.0 / 60.0);
        rt.pointer_move(x, bottom);
        for _ in 0..150 {
            rt.frame(1.0 / 60.0);
        }
        let scroll = rt.state.music.viewport.scroll.get();
        assert!(scroll.max[1] > 0.0 && scroll.offset[1] == scroll.max[1]);
        rt.pointer_up(x, bottom);
        rt.frame(0.3);
        assert_eq!(rt.state.music.playlists.items.last().unwrap().id, 10);
    }

    #[test]
    fn tangos_and_cortinas_keep_independent_searches() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("music.sqlite");
        crate::catalog::seed_user_tracks(&path, &[1, 2, 3, 4]).unwrap();
        catalog::open(&path).unwrap();
        let db = catalog::connect(&path).unwrap();
        db.execute_batch(
            "UPDATE tracks SET is_local = 1, is_cortina = (id IN (3, 4)),
                title = CASE id WHEN 1 THEN 'Nuit' WHEN 2 THEN 'Nuit bleue'
                                WHEN 3 THEN 'Matin' ELSE 'Midi' END,
                bpm = CASE id WHEN 1 THEN 120 ELSE 80 END
             WHERE id IN (1, 2, 3, 4);
             INSERT INTO track_singers (track_id, singer_id) VALUES (3, 1);
             INSERT INTO playlists (id, name, is_cortina) VALUES
                 (10, 'Soirée', 0), (11, 'Intermèdes', 1);",
        )
        .unwrap();
        let mut rt = rune::App::new(ui::spec())
            .init(move || App::new(catalog::open(&path)))
            .headless_runtime((900.0, 700.0), Env::default());
        rt.frame(0.0);
        let click = |rt: &mut Runtime<App>, key| {
            let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
            rt.pointer_move(x, y);
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.3);
        };
        let ids = |rt: &Runtime<App>| {
            let mut ids: Vec<_> = rt.state.music.results.iter().map(|row| row.track).collect();
            ids.sort_unstable();
            ids
        };
        let enter = |rt: &mut Runtime<App>, key, value| {
            click(rt, key);
            rt.paste(value);
            rt.frame(0.3);
        };

        click(&mut rt, "t-music");
        enter(&mut rt, "music-search", "nuit");
        enter(&mut rt, "music-playlist-search", "soiree");
        click(&mut rt, "music-advanced-search");
        click(&mut rt, "music-bpm-min/value/input");
        rt.key(KeyEvent {
            key: Key::Command('a'),
            mods: Mods { cmd: true, ..Mods::default() },
        });
        rt.paste("100");
        rt.frame(0.3);
        assert_eq!(ids(&rt), [1]);

        rt.set_viewport((640.0, 480.0), 1.0);
        rt.frame(0.3);
        click(&mut rt, "t-cortinas");
        assert_eq!(ids(&rt), [3, 4]);
        assert!(rt.find("music-playlist-root-11/select-playlist").is_some());
        enter(&mut rt, "music-playlist-search", "soiree");
        assert!(rt.find("music-playlist-root-11/select-playlist").is_none());
        click(&mut rt, "music-playlist-search/action");
        assert!(rt.state.music.search(Tab::Cortinas).playlist_query.text.is_empty());
        assert!(rt.find("music-playlist-root-11/select-playlist").is_some());
        assert!(rt.find("music-bpm-min/value/input").is_none());
        enter(&mut rt, "music-search", "matin");
        assert_eq!(ids(&rt), [3]);
        click(&mut rt, "clear-search");
        assert_eq!(ids(&rt), [3, 4]);
        let (search_x, _) = rt.find("music-search").unwrap();
        let (checkbox_x, checkbox_y) = rt.find("music-instrumentals-filter").unwrap();
        let (advanced_x, advanced_y) = rt.find("music-advanced-search").unwrap();
        assert!(search_x < checkbox_x && checkbox_x < advanced_x);
        assert!((checkbox_y - advanced_y).abs() <= 1.0);
        click(&mut rt, "music-instrumentals-filter");
        assert_eq!(ids(&rt), [4]);
        click(&mut rt, "music-instrumentals-filter");
        enter(&mut rt, "music-search", "instrumental");
        assert_eq!(ids(&rt), [4]);
        click(&mut rt, "clear-search");
        enter(&mut rt, "music-search", "midi");

        click(&mut rt, "t-music");
        assert_eq!(ids(&rt), [1]);
        assert_eq!(rt.state.music.search(Tab::Music).query.text, "nuit");
        assert_eq!(rt.state.music.search(Tab::Music).playlist_query.text, "soiree");
        click(&mut rt, "music-playlist-search/action");
        assert!(rt.state.music.search(Tab::Music).playlist_query.text.is_empty());
        assert_eq!(ids(&rt), [1]);
        click(&mut rt, "music-reset-filters");
        assert_eq!(ids(&rt), [1, 2]);

        click(&mut rt, "t-cortinas");
        assert_eq!(ids(&rt), [4]);
    }

    #[test]
    fn music_combines_filters_and_search_and_saves_row_ratings() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("music.sqlite");
        crate::catalog::seed_user_tracks(&path, &[1, 2, 3, 4]).unwrap();
        let db = catalog::connect(&path).unwrap();
        db.execute_batch(
            "BEGIN;
             INSERT INTO orchestras (id, name) VALUES (20001, 'Alpha'), (20002, 'Beta');
             INSERT INTO musical_types (id, name) VALUES (20001, 'Type A'), (20002, 'Type B');
             INSERT INTO singers (id, name) VALUES (20001, 'Voix Test');
             INSERT INTO tags (id, name) VALUES (20001, 'Soirée de test'), (20002, 'Tag du jour');
             DELETE FROM track_tags WHERE track_id IN (1, 2, 3, 4);
             INSERT INTO track_tags (track_id, tag_id) VALUES (1, 20001), (3, 20002);
             DELETE FROM track_singers WHERE track_id IN (1, 2, 3, 4);
             DELETE FROM track_orchestras WHERE track_id IN (1, 2, 3, 4);
             INSERT INTO track_singers VALUES (1, 20001);
             INSERT INTO track_orchestras VALUES (1, 20001), (2, 20002), (3, 20001), (4, 20001);
             UPDATE tracks SET is_local = 1,
                 primary_orchestra_id = CASE id WHEN 2 THEN 20002 ELSE 20001 END,
                 musical_type_id = CASE id WHEN 2 THEN 20002 ELSE 20001 END,
                 title = CASE id WHEN 1 THEN 'Nuit café' WHEN 2 THEN 'Nuit vals'
                                 WHEN 3 THEN 'Jour clair' ELSE 'Nuit dimanche' END,
                   date = CASE id WHEN 1 THEN '1940' WHEN 2 THEN '1942'
                                  WHEN 3 THEN '1950' WHEN 4 THEN '1945' END,
                   genre = CASE id WHEN 1 THEN 'Tango medium' END,
                   bpm = CASE id WHEN 1 THEN 123 WHEN 4 THEN 140 END,
                  rating = CASE id WHEN 1 THEN 2 END
             WHERE id IN (1, 2, 3, 4);
             COMMIT;",
        )
        .unwrap();
        let app_path = path.clone();
        let mut rt = rune::App::new(ui::spec())
            .init(move || App::new(catalog::open(&app_path)))
            .headless_runtime((640.0, 480.0), Env::default());
        rt.frame(0.0);
        let click = |rt: &mut Runtime<App>, key: &str| {
            let (x, y) = rt
                .find(key)
                .unwrap_or_else(|| panic!("Missing control: {key}"));
            rt.pointer_move(x, y);
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.3);
        };
        let ids = |rt: &Runtime<App>| {
            let (db, _) = rt.state.catalog.as_ref().unwrap();
            rt.state
                .music
                .results
                .iter()
                .map(|result| db.music_tracks[result.index].id)
                .collect::<Vec<_>>()
        };
        click(&mut rt, "t-music");
        assert_eq!(ids(&rt), [1, 2, 4, 3]);
        let elements = rt.elements();
        assert!(elements
            .iter()
            .any(|e| e.text.as_deref() == Some("Nuit café · Alpha · Voix Test")));
        assert!(elements
            .iter()
            .any(|e| e.text.as_deref() == Some("Type A - 1940 - Tango medium - 123 BPM")));
        assert!(elements
            .iter()
            .any(|e| e.text.as_deref() == Some("Nuit vals · Beta · Instrumental")));
        assert!(elements
            .iter()
            .any(|e| e.text.as_deref() == Some("Type B - 1942")));
        assert!(rt.find("youtube").is_none());
        let (star_x, _) = rt.find("music-track-0-0/rating-stars/star-5").unwrap();
        let (preview_x, _) = rt.find("music-track-0-0/preview_output").unwrap();
        let (broadcast_x, _) = rt.find("music-track-0-0/broadcast_output").unwrap();
        assert!(star_x < preview_x && preview_x < broadcast_x);

        click(&mut rt, "music-search");
        for ch in "nuit".chars() {
            rt.key(KeyEvent {
                key: Key::Text(ch.to_string()),
                mods: Mods::default(),
            });
            rt.frame(1.0 / 60.0);
        }
        assert_eq!(ids(&rt), [1, 2, 4]);
        click(&mut rt, "music-advanced-search");
        for (field, value) in [
            ("music-year-0", "1940"),
            ("music-year-1", "1945"),
            ("music-bpm-min", "123"),
            ("music-bpm-max", "140"),
        ] {
            assert!(rt.elements().iter().any(|e| {
                e.path.contains(field) && e.text.as_deref() == Some(value)
            }), "Missing {value} in {field}");
        }
        click(&mut rt, "music-instrumentals-filter");
        assert_eq!(ids(&rt), [2, 4]);
        click(&mut rt, "music-reset-filters");
        assert_eq!(ids(&rt), [1, 2, 4]);
        click(&mut rt, "clear-search");
        click(&mut rt, "music-search");
        rt.paste("Instrumental nuit");
        rt.frame(0.3);
        assert_eq!(ids(&rt), [2, 4]);
        click(&mut rt, "clear-search");
        click(&mut rt, "music-search");
        rt.paste("nuit");
        rt.frame(0.3);
        click(&mut rt, "music-tag-filter-trigger");
        assert!(rt.find("option2").is_none());
        click(&mut rt, "option1");
        assert_eq!(ids(&rt), [1]);
        click(&mut rt, "music-advanced-search");
        assert!(rt.find("music-tag-filter-trigger").is_none());
        assert!(rt.find("music-reset-filters").is_none());
        assert_eq!(ids(&rt), [1]);
        click(&mut rt, "music-advanced-search");
        click(&mut rt, "music-reset-filters");
        assert_eq!(ids(&rt), [1, 2, 4]);
        click(&mut rt, "music-year-0/stepper/increment");
        assert_eq!(ids(&rt), [2, 4]);
        click(&mut rt, "music-reset-filters");
        assert_eq!(ids(&rt), [1, 2, 4]);

        click(&mut rt, "music-rating-filter-trigger");
        click(&mut rt, "option1");
        assert_eq!(ids(&rt), [2, 4]);
        click(&mut rt, "music-rating-filter-trigger");
        assert!(rt.find("option3").is_none());
        click(&mut rt, "option2");
        assert_eq!(ids(&rt), [1]);
        click(&mut rt, "music-track-0-0/rating-stars/star-2");
        assert!(ids(&rt).is_empty());
        click(&mut rt, "music-reset-filters");
        click(&mut rt, "music-track-0-0/rating-stars/star-2");

        right_click_track(&mut rt, "music-track-actions-0-trigger");
        assert!(rt.find("music-menu-youtube").is_some());
        assert!(rt.find("music-menu-spotify").is_none());
        assert!(rt.find("music-menu-reveal").is_some());
        rt.key(KeyEvent {
            key: Key::Escape,
            mods: Mods::default(),
        });
        rt.frame(0.3);
        assert!(rt.state.music.track_menu.is_none());

        let rating = || {
            db.query_row("SELECT rating FROM tracks WHERE id = 1", [], |row| {
                row.get::<_, Option<u8>>(0)
            })
            .unwrap()
        };
        assert_eq!(rating(), Some(2));
        click(&mut rt, "music-track-0-0/rating-stars/star-4");
        assert_eq!(rating(), Some(4));
        click(&mut rt, "music-track-0-0/rating-stars/star-4");
        assert_eq!(rating(), None);
        click(&mut rt, "music-track-0-0/rating-stars/star-3");
        let (db, _) = catalog::open(&path).unwrap();
        assert_eq!(db.music_tracks[0].rating, Some(3));
    }
}
