use crate::i18n::Language;
use crate::track_color::TrackColor;
use rusqlite::{params, Connection, OpenFlags, OptionalExtension, TransactionBehavior, MAIN_DB};
use std::{
    collections::{HashMap, HashSet},
    error::Error,
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};
use unicode_normalization::{char::is_combining_mark, UnicodeNormalization};

mod builtin_tracks;
pub(crate) mod distribution;
mod split;
pub(crate) mod review;

pub(crate) const SHIPPED_DATABASE: &[u8] = include_bytes!("../tandalibredb.sqlite");

pub struct Orchestra {
    pub id: i64,
    pub name: String,
    pub count: usize,
    pub is_modern: bool,
}

pub struct Track {
    pub id: i64,
    pub(crate) audio: TrackAudio,
    pub(crate) start_ms: u32,
    pub(crate) end_ms: Option<u32>,
    pub is_local: bool,
    pub is_cortina: bool,
    pub file_path: Option<PathBuf>,
    pub(crate) alternate_files: Vec<PathBuf>,
    pub(crate) version: crate::restoration::Version,
    pub rating: Option<u8>,
    pub(crate) color: Option<TrackColor>,
    pub title: String,
    pub artist: Option<String>,
    pub date: String,
    pub added_at: Option<String>,
    pub year: Option<i32>,
    pub track_type: String,
    pub genre: Option<String>,
    pub bpm: Option<f64>,
    pub comments: Option<String>,
    pub primary: String,
    pub(crate) primary_orchestra_id: i64,
    pub orchestras: Vec<i64>,
    pub orchestra_names: Vec<String>,
    pub singers: Vec<String>,
    pub(crate) instrumental: bool,
    pub tags: Vec<String>,
    pub search: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TrackAudio {
    pub(crate) gains: [i8; 3],
    pub(crate) speed: u8,
    pub(crate) gain_db: i8,
}

pub(crate) fn read_equalizer_override(
    row: &rusqlite::Row<'_>,
    offset: usize,
) -> rusqlite::Result<Option<[i8; 3]>> {
    let Some(bass) = row.get(offset)? else {
        return Ok(None);
    };
    Ok(Some([bass, row.get(offset + 1)?, row.get(offset + 2)?]))
}

#[derive(Default)]
pub(crate) struct TrackPlayback {
    pub(crate) audio: TrackAudio,
    pub(crate) start_ms: u32,
    pub(crate) end_ms: Option<u32>,
}

impl Default for TrackAudio {
    fn default() -> Self {
        Self {
            gains: [0; 3],
            speed: crate::audio::NORMAL_SPEED,
            gain_db: 0,
        }
    }
}

impl TrackAudio {
    pub(crate) fn read(row: &rusqlite::Row<'_>, offset: usize) -> rusqlite::Result<Self> {
        Ok(Self {
            gains: [row.get(offset)?, row.get(offset + 1)?, row.get(offset + 2)?],
            speed: row.get(offset + 3)?,
            gain_db: row.get(offset + 4)?,
        })
    }
}

impl Track {
    pub(crate) fn is_instrumental(&self) -> bool {
        self.instrumental
    }

    pub(crate) fn singer_credit(&self, lang: Language) -> String {
        if self.is_instrumental() {
            voice_label(lang, true).to_owned()
        } else if self.singers.is_empty() {
            unknown_singer(lang).to_owned()
        } else {
            self.singers.join(", ")
        }
    }

    pub(crate) fn matches_search(&self, words: &[String]) -> bool {
        words.iter().all(|word| {
            if instrumental_search_word(word) {
                self.is_instrumental()
            } else {
                self.search.contains(word)
            }
        })
    }

    pub(crate) fn playback_path(&self) -> Option<&Path> {
        self.version.chosen().or(self.file_path.as_deref())
    }

    pub(crate) fn display_title(&self, lang: Language) -> String {
        let title = if self.title.is_empty() {lang.tr("Untitled","Sans titre","Sin título")} else {&self.title};
        if self.version.restored() {format!("{title} · {}", crate::restoration::badge(lang))} else {title.to_owned()}
    }
    pub(crate) fn credit(&self) -> &str {
        self.artist
            .as_deref()
            .unwrap_or(if self.is_cortina { "" } else { &self.primary })
    }

    pub(crate) fn can_find_file(&self) -> bool {
        self.file_path.is_some() || !key(&self.title).is_empty()
    }

    pub(crate) fn missing_file(&self) -> bool {
        self.playback_path()
            .is_some_and(|path| !crate::audio::local_file_available(path))
            && !self.alternate_files.iter().any(|p| crate::audio::local_file_available(p))
    }
}

pub struct Catalog {
    pub(crate) liked_tracks: HashSet<i64>,
    pub orchestras: Vec<Orchestra>,
    pub tracks: Vec<Track>,
    pub music_tracks: Vec<Track>,
    pub years: (i32, i32),
    pub(crate) pending_review: Vec<&'static review::Recording>,
}

impl Catalog {
    pub(crate) fn find_track(&self, id: i64) -> Option<&Track> {
        self.music_tracks
            .iter()
            .chain(&self.tracks)
            .find(|track| track.id == id)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PlaybackMode {
    Preview,
    Broadcast,
}

impl PlaybackMode {
    pub const ALL: [Self; 2] = [Self::Preview, Self::Broadcast];

    pub(crate) fn default_volume(self) -> u8 {
        match self {
            Self::Preview => 100,
            Self::Broadcast => 70,
        }
    }

    pub(crate) fn output_key(self) -> &'static str {
        match self {
            Self::Preview => "preview_output",
            Self::Broadcast => "broadcast_output",
        }
    }

    fn volume_key(self) -> &'static str {
        match self {
            Self::Preview => "preview_volume",
            Self::Broadcast => "broadcast_volume",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tab {
    Database,
    #[default]
    Music,
    Cortinas,
    Tandas,
    Broadcast,
}

impl Tab {
    pub const ALL: [Self; 5] = [
        Self::Music,
        Self::Cortinas,
        Self::Tandas,
        Self::Broadcast,
        Self::Database,
    ];

    pub(crate) fn is_music_library(self) -> bool {
        matches!(self, Self::Music | Self::Cortinas)
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::Database => "database",
            Self::Music => "music",
            Self::Cortinas => "cortinas",
            Self::Tandas => "tandas",
            Self::Broadcast => "broadcast",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|tab| tab.id() == id)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ListeningService {
    YouTube,
    Spotify,
    Deezer,
    AppleMusic,
    Custom,
}

impl ListeningService {
    pub(crate) const ALL: [Self; 5] = [
        Self::YouTube,
        Self::Spotify,
        Self::Deezer,
        Self::AppleMusic,
        Self::Custom,
    ];

    pub(crate) fn id(self) -> &'static str {
        match self {
            Self::YouTube => "youtube",
            Self::Spotify => "spotify",
            Self::Deezer => "deezer",
            Self::AppleMusic => "apple-music",
            Self::Custom => "custom",
        }
    }

    pub(crate) fn name(self, lang: Language) -> &'static str {
        match self {
            Self::YouTube => "YouTube",
            Self::Spotify => "Spotify",
            Self::Deezer => "Deezer",
            Self::AppleMusic => "Apple Music",
            Self::Custom => lang.tr("Custom URL", "URL personnalisée", "URL personalizada"),
        }
    }

    fn settings_key(self) -> String {
        format!("listening-service-{}", self.id())
    }

    pub(crate) fn search_url(self, track: &Track, custom_url: Option<&url::Url>) -> Option<url::Url> {
        let credit = match self {
            Self::Deezer | Self::AppleMusic | Self::Custom if !track.is_cortina => &track.primary,
            _ => track.credit(),
        };
        self.search_url_for(&track.title, Some(credit), custom_url)
    }

    pub(crate) fn search_url_for(
        self,
        title: &str,
        credit: Option<&str>,
        custom_url: Option<&url::Url>,
    ) -> Option<url::Url> {
        let term = match credit {
            Some(credit) => format!("{credit} {title}"),
            None => title.to_owned(),
        };
        Some(match self {
            Self::YouTube => {
                let mut url = url::Url::parse("https://www.youtube.com/results").unwrap();
                url.query_pairs_mut().append_pair("search_query", &term);
                url
            }
            Self::Spotify | Self::Deezer => {
                let base = if self == Self::Spotify {
                    "https://open.spotify.com/search"
                } else {
                    "https://www.deezer.com/search"
                };
                let mut url = url::Url::parse(base).unwrap();
                url.path_segments_mut().unwrap().push(&term);
                url
            }
            Self::AppleMusic => {
                let mut url = url::Url::parse("https://music.apple.com/fr/search").unwrap();
                url.set_query(Some(&format!("term={}", encoded_search_term(&term))));
                url
            }
            Self::Custom => {
                let base = custom_url?;
                url::Url::parse(&format!("{base}{}", encoded_search_term(&term))).ok()?
            }
        })
    }
}

fn encoded_search_term(term: &str) -> String {
    let encoded: String = url::form_urlencoded::byte_serialize(term.as_bytes()).collect();
    encoded.replace('+', "%20")
}

pub(crate) fn parse_custom_listening_url(value: &str) -> Option<url::Url> {
    url::Url::parse(value.trim())
        .ok()
        .filter(|url| matches!(url.scheme(), "http" | "https") && url.has_host())
}

pub struct Settings {
    pub(crate) upgraded: bool,
    pub(crate) first_launch: bool,
    pub(crate) secondary_display: crate::secondary_display::Preferences,
    pub(crate) history: std::cell::RefCell<crate::history::History>,
    pub(crate) db: Connection,
    database_path: PathBuf,
    music_directory: Option<PathBuf>,
    pub(crate) cortina_directory: Option<PathBuf>,
    pub(crate) startup_scans: [bool; 2],
    pub(crate) folders_deferred: bool,
    audio_outputs: [Option<String>; 2],
    audio_volumes: [u8; 2],
    normalize_playback: bool,
    broadcast_eq: [i8; 3],
    language: Language,
    listening_services: [bool; ListeningService::ALL.len()],
    custom_listening_url: Option<url::Url>,
    dark_mode: bool,
    interface_zoom: u8,
    pub(crate) animations: crate::motion::Mode,
    show_track_colors: bool,
    show_track_numbers: bool,
    pub(crate) always_restored: bool,
    palettes: [crate::appearance::Palette; 2],
    tab_order: [Tab; Tab::ALL.len()],
}

impl Settings {
    pub(crate) const DEFAULT_INTERFACE_ZOOM: u8 = 100;
    pub(crate) const MIN_INTERFACE_ZOOM: u8 = 80;
    pub(crate) const MAX_INTERFACE_ZOOM: u8 = 150;

    pub(crate) fn restore_database(&mut self, snapshot: &Path) -> Result<Catalog, Box<dyn Error>> {
        // Validate and migrate the private copy before writing any pages to the live database.
        let (catalog, mut restored) = open(snapshot)?;
        let integrity: String = restored
            .db
            .query_row("PRAGMA quick_check", [], |row| row.get(0))?;
        if integrity != "ok" {
            return Err(integrity.into());
        }

        // SQLite rolls back an incomplete restore and manages the live journal or WAL.
        self.db
            .restore(MAIN_DB, snapshot, None::<fn(rusqlite::backup::Progress)>)?;
        std::mem::swap(&mut self.db, &mut restored.db);
        std::mem::swap(&mut self.database_path, &mut restored.database_path);
        *self = restored;
        Ok(catalog)
    }

    pub(crate) fn reset_personal_data(&mut self) -> rusqlite::Result<Catalog> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute_batch(
            "DELETE FROM settings WHERE key='smart_playlists_v1';
             DELETE FROM version_notes;
             DELETE FROM liked_tracks;
             DELETE FROM broadcast_plays;
             DELETE FROM playlist_folders;
             DELETE FROM playlists WHERE NOT is_system;
             DELETE FROM playlist_tracks WHERE playlist_id IN (
                 SELECT id FROM playlists WHERE is_system AND name = 'broadcast'
             );
             DELETE FROM tandas;
             DELETE FROM tracks;",
        )?;

        // A retained catalogue track can reference a personal entry. Give required
        // references their built-in defaults and unlink optional ones before deleting.
        tx.execute(
            "UPDATE builtin_tracks SET musical_type_id = (
                 SELECT id FROM musical_types WHERE is_builtin AND name = ?1 COLLATE NOCASE
             ) WHERE musical_type_id IN (SELECT id FROM musical_types WHERE NOT is_builtin)",
            [crate::library::OTHER_TYPE],
        )?;
        tx.execute(
            "UPDATE builtin_tracks SET primary_orchestra_id = (
                 SELECT id FROM orchestras WHERE is_builtin AND name = ?1 COLLATE NOCASE
             ) WHERE primary_orchestra_id IN (SELECT id FROM orchestras WHERE NOT is_builtin)",
            [crate::library::UNKNOWN_ORCHESTRA],
        )?;
        tx.execute_batch(
            "INSERT INTO track_orchestras (track_id, orchestra_id)
             SELECT t.id, t.primary_orchestra_id FROM builtin_tracks t
             WHERE NOT EXISTS (
                 SELECT 1 FROM track_orchestras link
                 WHERE link.track_id = t.id AND link.orchestra_id = t.primary_orchestra_id
             );
             DELETE FROM track_orchestras
             WHERE orchestra_id IN (SELECT id FROM orchestras WHERE NOT is_builtin);
             DELETE FROM track_singers
             WHERE singer_id IN (SELECT id FROM singers WHERE NOT is_builtin);
             DELETE FROM track_tags
             WHERE tag_id IN (SELECT id FROM tags WHERE NOT is_builtin);",
        )?;
        for kind in crate::reference_data::Kind::ALL {
            tx.execute(
                &format!("DELETE FROM {} WHERE NOT is_builtin", kind.table()),
                [],
            )?;
        }

        let catalog = read(&tx)?;
        tx.commit()?;
        *self.history.get_mut() = Default::default();
        Ok(catalog)
    }

    pub(crate) fn set_liked(&self, id: i64, liked: bool) -> rusqlite::Result<()> {
        self.db.execute(
            if liked {
                "INSERT INTO liked_tracks(track_id) VALUES (?1) ON CONFLICT DO NOTHING"
            } else {
                "DELETE FROM liked_tracks WHERE track_id = ?1"
            },
            [id],
        )?;
        Ok(())
    }

    pub(crate) fn set_track_rating(
        &self,
        track: i64,
        rating: Option<u8>,
        discovery_file: bool,
    ) -> rusqlite::Result<()> {
        let mut changed = self.db.execute(
            "UPDATE tracks SET rating = ?2 WHERE id = ?1 AND is_local",
            params![track, rating],
        )?;
        if changed == 0 {
            changed = self.db.execute(
                "UPDATE builtin_tracks SET rating = ?2 WHERE id = ?1 AND (is_local OR ?3)",
                params![track, rating, discovery_file],
            )?;
        }
        if changed == 0 {
            return Err(rusqlite::Error::QueryReturnedNoRows);
        }
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn track_audio(&self, id: i64) -> rusqlite::Result<TrackAudio> {
        self.track_playback(id).map(|playback| playback.audio)
    }

    pub(crate) fn track_playback(&self, id: i64) -> rusqlite::Result<TrackPlayback> {
        Self::read_track_playback(&self.db, id)
    }

    pub(crate) fn read_track_playback(db: &Connection, id: i64) -> rusqlite::Result<TrackPlayback> {
        db.query_row(
            "SELECT eq_bass, eq_mid, eq_treble, playback_speed, playback_gain_db,
                    playback_start_ms, playback_end_ms
             FROM all_tracks WHERE id = ?1",
            [id],
            |row| {
                Ok(TrackPlayback {
                    audio: TrackAudio::read(row, 0)?,
                    start_ms: row.get(5)?,
                    end_ms: row.get(6)?,
                })
            },
        )
    }

    #[cfg(test)]
    pub(crate) fn set_track_audio(
        &self,
        id: i64,
        audio: TrackAudio,
        times: Option<(u32, Option<u32>)>,
    ) -> rusqlite::Result<()> {
        let tx = self.db.unchecked_transaction()?;
        Self::write_track_audio(
            &tx, id, Some(audio.gains), Some(audio.speed), Some(audio.gain_db), times, true,
        )?;
        tx.commit()
    }

    pub(crate) fn write_track_audio(
        db: &Connection,
        id: i64,
        gains: Option<[i8; 3]>,
        speed: Option<u8>,
        gain_db: Option<i8>,
        times: Option<(u32, Option<u32>)>,
        clear_speed_override: bool,
    ) -> rusqlite::Result<()> {
        let [bass, mid, treble] = gains.map_or([None; 3], |gains| gains.map(Some));
        let (start, end) = times.unwrap_or_default();
        let updated = db.execute(
            "UPDATE tracks SET eq_bass = coalesce(?2, eq_bass), eq_mid = coalesce(?3, eq_mid),
                eq_treble = coalesce(?4, eq_treble), playback_speed = coalesce(?5, playback_speed),
                 playback_gain_db = coalesce(?6, playback_gain_db),
                 playback_start_ms = CASE WHEN ?7 THEN ?8 ELSE playback_start_ms END,
                 playback_end_ms = CASE WHEN ?7 THEN ?9 ELSE playback_end_ms END
             WHERE id = ?1 AND is_local = 1",
             params![id, bass, mid, treble, speed, gain_db, times.is_some(), start, end],
        )?;
        if updated == 0 {
            return Err(rusqlite::Error::QueryReturnedNoRows);
        }
        if clear_speed_override {
            db.execute(
                "UPDATE playlist_tracks SET has_broadcast_speed_override = 0
                 WHERE track_id = ?1 AND has_broadcast_speed_override AND playlist_id = (
                     SELECT id FROM playlists WHERE name = 'broadcast' AND is_system = 1
                 )",
                [id],
            )?;
        }
        Ok(())
    }

    pub(crate) fn has_track_speed_override(&self, id: i64) -> rusqlite::Result<bool> {
        self.db.query_row(
            "SELECT EXISTS (SELECT 1 FROM playlist_tracks pt JOIN playlists p ON p.id = pt.playlist_id
             WHERE pt.track_id = ?1 AND pt.has_broadcast_speed_override AND p.is_system AND p.name = 'broadcast')",
            [id],
            |row| row.get(0),
        )
    }

    pub(crate) fn refresh_local_tracks(&self, catalog: &mut Catalog) -> rusqlite::Result<()> {
        let local_ids = self
            .db
            .prepare("SELECT id FROM builtin_tracks WHERE is_local = 1")?
            .query_map([], |row| row.get::<_, i64>(0))?
            .collect::<Result<HashSet<_>, _>>()?;
        catalog.music_tracks = read_tracks(&self.db, true)?;
        for track in &mut catalog.tracks {
            track.is_local = local_ids.contains(&track.id);
        }
        Ok(())
    }

    pub(crate) fn refresh_bpms(&self, catalog: &mut Catalog) -> rusqlite::Result<()> {
        let bpms: HashMap<i64, Option<f64>> = self
            .db
            .prepare("SELECT id, bpm FROM tracks")?
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<Result<_, _>>()?;
        for track in catalog.tracks.iter_mut().chain(&mut catalog.music_tracks) {
            if let Some(bpm) = bpms.get(&track.id) {
                track.bpm = *bpm;
            }
        }
        Ok(())
    }

    pub(crate) fn write(&self, key: &str, value: &str) -> rusqlite::Result<()> {
        self.db.execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            [key, value],
        )?;
        Ok(())
    }

    pub(crate) fn local_ai(&self) -> Option<bool> {
        self.db.query_row(
            "SELECT value = '1' FROM settings WHERE key = 'local_ai'",
            [],
            |row| row.get::<_, bool>(0),
        ).ok()
    }

    pub(crate) fn set_local_ai(&self, enabled: bool) -> rusqlite::Result<()> {
        self.write("local_ai", if enabled { "1" } else { "0" })
    }

    pub fn language(&self) -> Language {
        self.language
    }

    pub fn set_language(&mut self, language: Language) -> rusqlite::Result<()> {
        self.write("language", language.code())?;
        self.language = language;
        Ok(())
    }

    pub(crate) fn listening_service_enabled(&self, service: ListeningService) -> bool {
        self.listening_services[service as usize]
    }

    pub(crate) fn listening_services(&self) -> impl Iterator<Item = ListeningService> + '_ {
        ListeningService::ALL
            .into_iter()
            .filter(|&service| self.listening_service_enabled(service))
            .filter(|&service| {
                service != ListeningService::Custom || self.custom_listening_url.is_some()
            })
    }

    pub(crate) fn listening_links<'a>(
        &'a self,
        track: &'a Track,
    ) -> impl Iterator<Item = (ListeningService, url::Url)> + 'a {
        self.listening_links_with(move |service, custom_url| service.search_url(track, custom_url))
    }

    pub(crate) fn listening_links_for<'a>(
        &'a self,
        title: &'a str,
        credit: Option<&'a str>,
    ) -> impl Iterator<Item = (ListeningService, url::Url)> + 'a {
        self.listening_links_with(move |service, custom_url| {
            service.search_url_for(title, credit, custom_url)
        })
    }

    fn listening_links_with<'a>(
        &'a self,
        search_url: impl Fn(ListeningService, Option<&url::Url>) -> Option<url::Url> + 'a,
    ) -> impl Iterator<Item = (ListeningService, url::Url)> + 'a {
        self.listening_services().filter_map(move |service| {
            search_url(service, self.custom_listening_url()).map(|url| (service, url))
        })
    }

    pub(crate) fn custom_listening_url(&self) -> Option<&url::Url> {
        self.custom_listening_url.as_ref()
    }

    pub(crate) fn set_custom_listening_url(
        &mut self,
        url: Option<url::Url>,
    ) -> rusqlite::Result<()> {
        self.write(
            "custom_listening_url",
            url.as_ref().map_or("", url::Url::as_str),
        )?;
        self.custom_listening_url = url;
        Ok(())
    }

    pub(crate) fn set_listening_service(
        &mut self,
        service: ListeningService,
        enabled: bool,
    ) -> rusqlite::Result<()> {
        self.write(
            &service.settings_key(),
            if enabled { "true" } else { "false" },
        )?;
        self.listening_services[service as usize] = enabled;
        Ok(())
    }

    pub fn dark_mode(&self) -> bool {
        self.dark_mode
    }

    pub fn set_dark_mode(&mut self, enabled: bool) -> rusqlite::Result<()> {
        self.write("dark_mode", if enabled { "true" } else { "false" })?;
        self.dark_mode = enabled;
        Ok(())
    }

    pub(crate) fn interface_zoom(&self) -> u8 {
        self.interface_zoom
    }

    pub(crate) fn set_animations(&mut self, mode: crate::motion::Mode) -> rusqlite::Result<()> {
        self.write("animations", mode.id())?;
        self.animations = mode;
        Ok(())
    }

    pub(crate) fn set_interface_zoom(&mut self, percent: u8) -> rusqlite::Result<()> {
        let percent = percent.clamp(Self::MIN_INTERFACE_ZOOM, Self::MAX_INTERFACE_ZOOM);
        self.write("interface_zoom", &percent.to_string())?;
        self.interface_zoom = percent;
        Ok(())
    }

    pub(crate) fn show_track_colors(&self) -> bool {
        self.show_track_colors
    }

    pub(crate) fn set_show_track_colors(&mut self, enabled: bool) -> rusqlite::Result<()> {
        self.write("show_track_colors", if enabled { "true" } else { "false" })?;
        self.show_track_colors = enabled;
        Ok(())
    }

    pub(crate) fn show_track_numbers(&self) -> bool {
        self.show_track_numbers
    }

    pub(crate) fn set_show_track_numbers(&mut self, enabled: bool) -> rusqlite::Result<()> {
        self.write("show_track_numbers", if enabled { "true" } else { "false" })?;
        self.show_track_numbers = enabled;
        Ok(())
    }

    pub(crate) fn palette(&self) -> crate::appearance::Palette {
        self.palette_overrides().with_defaults(self.dark_mode)
    }

    pub(crate) fn palette_overrides(&self) -> crate::appearance::Palette {
        self.palettes[usize::from(self.dark_mode)]
    }

    pub(crate) fn set_palette(&mut self, palette: crate::appearance::Palette) -> rusqlite::Result<()> {
        self.write(crate::appearance::settings_key(self.dark_mode), &palette.encode())?;
        self.palettes[usize::from(self.dark_mode)] = palette;
        Ok(())
    }

    pub fn tab_order(&self) -> [Tab; Tab::ALL.len()] {
        self.tab_order
    }

    pub fn move_tab(&mut self, tab: Tab, to: usize) -> rusqlite::Result<()> {
        let mut order = self.tab_order;
        let from = order.iter().position(|item| *item == tab).unwrap();
        if to >= order.len() || from == to {
            return Ok(());
        }
        if from < to {
            order[from..=to].rotate_left(1);
        } else {
            order[to..=from].rotate_right(1);
        }
        self.write("tab_order", &order.map(Tab::id).join(","))?;
        self.tab_order = order;
        Ok(())
    }

    pub fn music_directory(&self) -> Option<&Path> {
        self.music_directory.as_deref()
    }

    pub(crate) fn toggle_scan(&mut self, index: usize) -> rusqlite::Result<()> {
        let value = !self.startup_scans[index];
        self.write(["scan_music", "scan_cortinas"][index], &value.to_string())?;
        self.startup_scans[index] = value;
        Ok(())
    }

    pub(crate) fn validate_roots(&self, music: &Path, cortinas: &Path) -> Result<(), Box<dyn Error>> {
        if music.starts_with(cortinas) || same_file::is_same_file(music, cortinas).unwrap_or(false) {
            return Err(self.language.tr(
                "Choose a cortina folder separate from or inside the music folder.",
                "Choisissez un dossier de cortinas distinct ou situé dans le dossier musical.",
                "Elige una carpeta de cortinas independiente o dentro de la carpeta musical.",
            ).into());
        }
        Ok(())
    }

    pub fn database_path(&self) -> &Path {
        &self.database_path
    }

    pub(crate) fn relocate_music(&mut self, plan: crate::library_repair::relocation::Plan) -> Result<(), Box<dyn Error>> {
        if let Some(root) = &self.cortina_directory {
            self.validate_roots(&plan.directory, root)?;
        }
        let lang = self.language();
        std::fs::read_dir(&plan.directory)?;
        let tx = self.db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let current: String = tx.query_row(
            "SELECT value FROM settings WHERE key = 'music_directory'", [], |row| row.get(0),
        )?;
        if Path::new(&current) != plan.previous || !plan.current(&tx)? {
            return Err(lang.tr(
                "The library changed. Choose the folder again.",
                "La bibliothèque a changé. Sélectionnez à nouveau le dossier.",
                "La biblioteca ha cambiado. Vuelve a elegir la carpeta.",
            ).into());
        }
        plan.write(&tx)?;
        if let Some(path) = &plan.nested_cortinas {
            tx.execute("UPDATE settings SET value=?1 WHERE key='cortina_directory'",
                [path.to_str().ok_or("Invalid UTF-8 path")?])?;
        }
        tx.execute("UPDATE settings SET value = ?1 WHERE key = 'music_directory'",
            [plan.directory.to_str().ok_or("Invalid UTF-8 path")?])?;
        tx.commit()?;
        if let Some(path) = plan.nested_cortinas {
            self.cortina_directory = Some(path);
        }
        self.music_directory = Some(plan.directory);
        Ok(())
    }

    pub(crate) fn initialize_folders(&mut self, music: PathBuf, cortinas: PathBuf) -> Result<(), Box<dyn Error>> {
        std::fs::read_dir(&music)?;
        std::fs::read_dir(&cortinas)?;
        self.validate_roots(&music, &cortinas)?;
        // A single statement prevents a partial setup if either insert fails.
        self.db.execute(
            "INSERT INTO settings (key, value) VALUES ('music_directory', ?1), ('cortina_directory', ?2)",
            [music.to_str().ok_or("Invalid UTF-8 path")?, cortinas.to_str().ok_or("Invalid UTF-8 path")?],
        )?;
        self.music_directory = Some(music);
        self.cortina_directory = Some(cortinas);
        Ok(())
    }

    pub fn set_music_directory(&mut self, directory: PathBuf) -> Result<(), Box<dyn Error>> {
        let value = directory.to_str().ok_or(self.language.tr(
            "The path is not valid UTF-8.",
            "Le chemin n’est pas du texte UTF-8.",
            "La ruta no es texto UTF-8 válido.",
        ))?;
        self.write("music_directory", value)?;
        self.music_directory = Some(directory);
        Ok(())
    }

    pub fn audio_output(&self, mode: PlaybackMode) -> Option<&str> {
        self.audio_outputs[mode as usize].as_deref()
    }

    pub(crate) fn audio_volume(&self, mode: PlaybackMode) -> u8 {
        self.audio_volumes[mode as usize]
    }

    pub(crate) fn normalize_playback(&self) -> bool {
        self.normalize_playback
    }

    pub(crate) fn set_normalize_playback(&mut self, enabled: bool) -> rusqlite::Result<()> {
        self.write("normalize_playback", if enabled { "true" } else { "false" })?;
        self.normalize_playback = enabled;
        Ok(())
    }

    pub(crate) fn set_audio_volume(
        &mut self,
        mode: PlaybackMode,
        value: u8,
        done: bool,
    ) -> rusqlite::Result<()> {
        self.audio_volumes[mode as usize] = value;
        if done {
            self.write(mode.volume_key(), &value.to_string())?;
        }
        Ok(())
    }

    pub(crate) fn broadcast_eq(&self) -> [i8; 3] {
        self.broadcast_eq
    }

    pub(crate) fn set_broadcast_eq(&mut self, gains: [i8; 3], done: bool) -> rusqlite::Result<()> {
        self.broadcast_eq = gains;
        if done {
            let [bass, mid, treble] = gains;
            self.write("broadcast_eq", &format!("{bass},{mid},{treble}"))?;
        }
        Ok(())
    }

    pub fn set_audio_output(
        &mut self,
        mode: PlaybackMode,
        device_id: Option<String>,
    ) -> rusqlite::Result<()> {
        let key = mode.output_key();
        if let Some(id) = &device_id {
            self.write(key, id)?;
        } else {
            self.db
                .execute("DELETE FROM settings WHERE key = ?1", [key])?;
        }
        self.audio_outputs[mode as usize] = device_id;
        Ok(())
    }
}

pub fn key(text: &str) -> String {
    text.nfkd()
        .filter(|&c| !is_combining_mark(c) && c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect::<String>()
        .replace('œ', "oe")
        .replace('æ', "ae")
        .replace('ß', "ss")
}

pub(crate) fn one_edit_apart(left: &str, right: &str) -> bool {
    if left.len().min(right.len()) < 6 || left.len().abs_diff(right.len()) > 4 {
        return false;
    }
    let (mut left, mut right) = (left.chars(), right.chars());
    loop {
        let (a, b) = (left.next(), right.next());
        match (a, b) {
            (Some(a), Some(b)) if a == b => continue,
            (Some(a), Some(b)) => {
                let (l, r) = (left.as_str(), right.as_str());
                return l == r
                    || l.strip_prefix(b) == Some(r)
                    || r.strip_prefix(a) == Some(l)
                    || match (left.next(), right.next()) {
                        (Some(c), Some(d)) => a == d && b == c && left.as_str() == right.as_str(),
                        _ => false,
                    };
            }
            (None, None) => return false,
            _ => return left.as_str().is_empty() && right.as_str().is_empty(),
        }
    }
}

pub(crate) fn search_words(query: &str) -> Vec<String> {
    query
        .split_whitespace()
        .map(key)
        .filter(|word| !word.is_empty())
        .collect()
}

pub(crate) fn instrumental_search_word(word: &str) -> bool {
    matches!(
        word,
        "instru" | "instrumental" | "instrumentals" | "instrumentale" | "instrumentales" | "instrumentaux"
    )
}

pub(crate) fn instrumental_label(label: &str) -> bool {
    let word = key(label);
    instrumental_search_word(&word) || word == "instr"
}

pub(crate) fn voice_label(lang: Language, instrumental: bool) -> &'static str {
    if instrumental {
        lang.tr("Instrumental", "Instrumental", "Instrumental")
    } else {
        lang.tr("Sung", "Chanté", "Cantado")
    }
}

pub(crate) fn unknown_singer(lang: Language) -> &'static str {
    lang.tr("Unknown singer", "Chanteur inconnu", "Cantante desconocido")
}

pub fn load(path: Option<PathBuf>) -> Result<(Catalog, Settings), Box<dyn Error>> {
    let installed = path.is_none() && crate::update::Platform::installed().is_some();
    let (path, created) = match path {
        Some(path) => (path, false),
        None => {
            let project = directories::ProjectDirs::from("", "", "TangoDB")
                .ok_or("Could not find the user data directory.")?;
            user_catalog(project.data_local_dir())?
        }
    };
    let record_version = installed && (created || protect_migration(&path)?);
    let mut result = open(&path)?;
    if installed {
        distribution::apply_pending(&mut result);
    }
    result.1.first_launch = created;
    if record_version {
        record_app_version(&mut result.1, created)?;
    }
    Ok(result)
}

fn user_catalog(directory: &Path) -> Result<(PathBuf, bool), Box<dyn Error>> {
    let path = directory.join("tandalibredb.sqlite");
    if path.try_exists()? {
        return Ok((path, false));
    }
    let legacy = directory.join("tangodb.sqlite");
    if legacy.try_exists()? {
        // Install the catalogue last so an interrupted migration can be retried.
        let lyrics = legacy.with_extension("lyrics.sqlite");
        if lyrics.try_exists()? {
            migrate_database(&lyrics, &path.with_extension("lyrics.sqlite"))?;
        }
        migrate_database(&legacy, &path)?;
        return Ok((path, false));
    }
    fs::create_dir_all(directory)?;
    let mut file = tempfile::NamedTempFile::new_in(directory)?;
    file.write_all(SHIPPED_DATABASE)?;
    file.as_file().sync_all()?;
    // Only the instance that installed the catalogue should offer the tour.
    match file.persist_noclobber(&path) {
        Ok(_) => Ok((path, true)),
        Err(error) if error.error.kind() == io::ErrorKind::AlreadyExists => Ok((path, false)),
        Err(error) => Err(error.into()),
    }
}

fn migrate_database(source: &Path, target: &Path) -> Result<(), Box<dyn Error>> {
    if target.try_exists()? {
        return Ok(());
    }
    let db = Connection::open_with_flags(source, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let file = tempfile::NamedTempFile::new_in(target.parent().unwrap())?;
    db.backup(rusqlite::MAIN_DB, file.path(), None::<fn(_)>)?;
    match file.persist_noclobber(target) {
        Ok(_) => Ok(()),
        Err(error) if error.error.kind() == io::ErrorKind::AlreadyExists => Ok(()),
        Err(error) => Err(error.into()),
    }
}

#[test]
fn user_catalog_migrates_catalog_and_lyrics_once() {
    let dir = tempfile::tempdir().unwrap();
    let legacy = dir.path().join("tangodb.sqlite");
    for path in [&legacy, &legacy.with_extension("lyrics.sqlite")] {
        Connection::open(path).unwrap().execute_batch("CREATE TABLE saved(id INTEGER)").unwrap();
    }
    let (path, created) = user_catalog(dir.path()).unwrap();
    assert!(!created);
    assert_eq!(path, dir.path().join("tandalibredb.sqlite"));
    for db in [&path, &path.with_extension("lyrics.sqlite")] {
        assert!(Connection::open(db).unwrap().table_exists(None, "saved").unwrap());
    }
    fs::write(legacy, b"obsolete").unwrap();
    assert_eq!(user_catalog(dir.path()).unwrap(), (path, false));
}

#[test]
fn tour_only_on_catalog_creation() {
    let dir = tempfile::tempdir().unwrap();
    let (path, created) = user_catalog(dir.path()).unwrap();
    assert!(created);
    assert_eq!(user_catalog(dir.path()).unwrap(), (path.clone(), false));
    assert!(!load(Some(path)).unwrap().1.first_launch);
}

// Increment before shipping a migration incompatible with previous clients.
const LIBRARY_FORMAT: u32 = 2;

fn record_app_version(settings: &mut Settings, created: bool) -> rusqlite::Result<()> {
    let current = env!("CARGO_PKG_VERSION");
    let previous: Option<String> = settings.db.query_row(
        "SELECT value FROM settings WHERE key='last_app_version'", [], |row| row.get(0),
    ).optional()?;
    settings.upgraded = !created && previous
        .and_then(|value| semver::Version::parse(&value).ok())
        .is_some_and(|version| version < semver::Version::parse(current).unwrap());
    settings.write("library_format", &LIBRARY_FORMAT.to_string())?;
    settings.write("last_app_version", current)
}

#[test]
fn release_notes_only_on_first_launch_after_upgrade() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("library.sqlite");
    fs::write(&path, SHIPPED_DATABASE).unwrap();
    let (_, mut settings) = open(&path).unwrap();
    record_app_version(&mut settings, true).unwrap();
    assert!(!settings.upgraded);
    settings.write("last_app_version", "0.1.0").unwrap();
    assert!(protect_migration(&path).unwrap());
    record_app_version(&mut settings, false).unwrap();
    assert!(settings.upgraded);
    assert!(!protect_migration(&path).unwrap());
    assert!(!open(&path).unwrap().1.upgraded);
    settings.write("last_app_version", "999.0.0").unwrap();
    record_app_version(&mut settings, false).unwrap();
    assert!(!settings.upgraded);
}

fn protect_migration(path: &Path) -> Result<bool, Box<dyn Error>> {
    let db = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    if db.table_exists(None, "settings")? {
        let value = |key: &str| {
            db.query_row("SELECT value FROM settings WHERE key=?1", [key],
                |row| row.get::<_, String>(0)).optional()
        };
        if value("library_format")?.unwrap_or_else(|| "0".into()).parse::<u32>()? > LIBRARY_FORMAT {
            return Err("This library requires a newer version of Tanda Libre.".into());
        }
        if value("last_app_version")?.as_deref() == Some(env!("CARGO_PKG_VERSION"))
            && (!db.table_exists(None, "tracks")? || has_track_column(&db, "instrumental")?)
        {
            return Ok(false);
        }
    }
    let directory = path.parent().ok_or("Missing library directory")?.join("backups");
    fs::create_dir_all(&directory)?;
    let file = tempfile::NamedTempFile::new_in(&directory)?;
    db.backup(rusqlite::MAIN_DB, file.path(), None::<fn(_)>)?;
    remove_legacy_lyrics(&Connection::open(file.path())?)?;
    file.persist(directory.join("before-migration.sqlite"))?;
    Ok(true)
}

#[test]
fn update_guard_snapshots_changed_versions_and_rejects_future_formats() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("library.sqlite");
    let db = Connection::open(&path).unwrap();
    db.execute_batch("CREATE TABLE settings(key TEXT, value TEXT);").unwrap();
    assert!(protect_migration(&path).unwrap());
    assert!(root.path().join("backups/before-migration.sqlite").is_file());
    db.execute("INSERT INTO settings VALUES ('last_app_version', ?1)", [env!("CARGO_PKG_VERSION")]).unwrap();
    assert!(!protect_migration(&path).unwrap());
    db.execute("INSERT INTO settings VALUES ('library_format', ?1)", [LIBRARY_FORMAT + 1]).unwrap();
    assert!(protect_migration(&path).is_err());
}

#[cfg(test)]
pub(crate) fn seed_user_tracks(path: &Path, ids: &[i64]) -> anyhow::Result<()> {
    fs::write(path, SHIPPED_DATABASE)?;
    let mut db = connect(path)?;
    // Legacy positive IDs belong to test fixtures, not to the current discography.
    db.pragma_update(None, "foreign_keys", false)?;
    let tx = db.transaction()?;
    tx.execute_batch(
        "WITH RECURSIVE numbers(id) AS (
             VALUES(1) UNION ALL SELECT id+1 FROM numbers WHERE id<21
         ), fixtures(id) AS (
             SELECT id FROM numbers UNION ALL VALUES(176),(2202),(2213),(2231),(3682),(4660),(6649)
         )
         INSERT INTO builtin_tracks(id,title,date,primary_orchestra_id,musical_type_id,genre)
         SELECT id, 'Fixture ' || id, CASE id WHEN 12 THEN '1940' WHEN 3 THEN '1941'
                 WHEN 21 THEN '1942' WHEN 176 THEN '1944' ELSE '1960' END,
                CASE WHEN id IN (2202,2213,2231) THEN 11 WHEN id=176 THEN 3
                     WHEN id=3682 THEN 7 ELSE 2 END,
                CASE WHEN id IN (2213,2231) THEN 2 WHEN id IN (2,176) THEN 3 ELSE 1 END, 'Tango'
         FROM fixtures;
         INSERT INTO track_orchestras SELECT id, primary_orchestra_id FROM builtin_tracks WHERE id>0;
         INSERT INTO track_singers SELECT id, (SELECT id FROM singers WHERE name='Hugo Duval')
            FROM builtin_tracks WHERE id IN (1,19,2202);
         INSERT INTO track_singers SELECT 2,id FROM singers WHERE name='Jorge Ortiz';
         INSERT INTO track_singers SELECT 176,id FROM singers WHERE name='Raúl Berón';
         CREATE TEMP TABLE fixture AS SELECT * FROM builtin_tracks LIMIT 0;",
    )?;
    for id in ids {
        assert_eq!(
            tx.execute(
                "INSERT INTO fixture SELECT * FROM builtin_tracks WHERE id = ?1",
                [id]
            )?,
            1
        );
        tx.execute("DELETE FROM builtin_tracks WHERE id = ?1", [id])?;
    }
    tx.execute("UPDATE fixture SET genre=NULL", [])?;
    tx.execute("INSERT INTO tracks SELECT * FROM fixture", [])?;
    assert!(!tx.prepare("PRAGMA foreign_key_check")?.exists([])?);
    tx.commit()?;
    Ok(())
}

pub(crate) fn connect(path: &Path) -> rusqlite::Result<Connection> {
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    db.pragma_update(None, "foreign_keys", true)?;
    Ok(db)
}

pub(crate) fn open(path: &Path) -> Result<(Catalog, Settings), Box<dyn Error>> {
    let path = std::path::absolute(path)?;
    let mut db = connect(&path)?;
    if db.is_readonly("main")? {
        return Err(format!("{} is read-only; settings cannot be saved.", path.display()).into());
    }
    if !db.table_exists(None,"audio_versions")? && has_track_column(&db,"file_path")?
        && db.query_row("SELECT EXISTS(SELECT 1 FROM tracks WHERE file_path IS NOT NULL)", [], |r|r.get::<_,bool>(0))? {
        let backup = tempfile::Builder::new().prefix("TandaLibre-before-versions-")
            .suffix(".sqlite").tempfile_in(path.parent().unwrap())?;
        db.backup(rusqlite::MAIN_DB, backup.path(), None::<fn(_)>)?;
        backup.keep()?;
    }
    migrate(&mut db)?;
    let catalog = read(&db)?;
    let read_setting = |key: &str| {
        db.query_row("SELECT value FROM settings WHERE key = ?1", [key], |row| {
            row.get::<_, String>(0)
        })
        .optional()
    };
    let music_directory = read_setting("music_directory")?.map(PathBuf::from);
    let cortina_directory = read_setting("cortina_directory")?.map(PathBuf::from);
    let folders_deferred = read_setting("folders_deferred")?.as_deref() == Some("true");
    let startup_scans = [
        read_setting("scan_music")?.as_deref() == Some("true"),
        read_setting("scan_cortinas")?.as_deref() == Some("true"),
    ];
    let audio_outputs = [
        read_setting(PlaybackMode::Preview.output_key())?,
        read_setting(PlaybackMode::Broadcast.output_key())?,
    ];
    let read_volume = |mode: PlaybackMode| -> rusqlite::Result<u8> {
        Ok(read_setting(mode.volume_key())?
            .and_then(|value| value.parse::<u8>().ok())
            .filter(|&value| value <= 100)
            .unwrap_or_else(|| mode.default_volume()))
    };
    let audio_volumes = [
        read_volume(PlaybackMode::Preview)?,
        read_volume(PlaybackMode::Broadcast)?,
    ];
    let mut broadcast_eq = [0; 3];
    if let Some(value) = read_setting("broadcast_eq")? {
        for (gain, value) in broadcast_eq.iter_mut().zip(value.split(',')) {
            if let Ok(value) = value.parse::<i8>() {
                *gain = value.clamp(-crate::equalizer::MAX_GAIN, crate::equalizer::MAX_GAIN);
            }
        }
    }
    let language = read_setting("language")?
        .as_deref()
        .and_then(Language::from_code)
        .unwrap_or_default();
    let mut listening_services = [false; ListeningService::ALL.len()];
    for service in ListeningService::ALL {
        listening_services[service as usize] =
            match read_setting(&service.settings_key())?.as_deref() {
                Some("true") => true,
                Some("false") => false,
                _ => service == ListeningService::YouTube,
            };
    }
    let custom_listening_url = read_setting("custom_listening_url")?
        .as_deref()
        .and_then(parse_custom_listening_url);
    let dark_mode = read_setting("dark_mode")?.as_deref() == Some("true");
    let animations = crate::motion::Mode::read(read_setting("animations")?.as_deref());
    let interface_zoom = read_setting("interface_zoom")?
        .and_then(|value| value.parse::<u8>().ok())
        .filter(|value| {
            (Settings::MIN_INTERFACE_ZOOM..=Settings::MAX_INTERFACE_ZOOM).contains(value)
        })
        .unwrap_or(Settings::DEFAULT_INTERFACE_ZOOM);
    let show_track_colors = read_setting("show_track_colors")?.as_deref() != Some("false");
    let show_track_numbers = read_setting("show_track_numbers")?.as_deref() == Some("true");
    let always_restored = read_setting("always_restored")?.as_deref() == Some("true");
    let normalize_playback = read_setting("normalize_playback")?.as_deref() != Some("false");
    let read_palette = |dark| -> rusqlite::Result<_> {
        Ok(read_setting(crate::appearance::settings_key(dark))?
            .as_deref()
            .map(crate::appearance::Palette::read)
            .unwrap_or_default())
    };
    let palettes = [read_palette(false)?, read_palette(true)?];
    let mut tab_order = Tab::ALL;
    if let Some(value) = read_setting("tab_order")? {
        // Ignore unknown and duplicate IDs. Tabs absent from older settings stay at the end.
        let mut next = 0;
        for tab in value.split(',').filter_map(Tab::from_id) {
            if let Some(offset) = tab_order[next..].iter().position(|item| *item == tab) {
                tab_order[next..=next + offset].rotate_right(1);
                next += 1;
            }
        }
    }
    Ok((
        catalog,
        Settings {
            upgraded: false,
            first_launch: false,
            secondary_display: read_setting("secondary_display")?
                .and_then(|value| serde_json::from_str(&value).ok())
                .unwrap_or_default(),
            history: Default::default(),
            db,
            database_path: path,
            music_directory,
            cortina_directory,
            startup_scans,
            folders_deferred,
            audio_outputs,
            audio_volumes,
            normalize_playback,
            broadcast_eq,
            language,
            listening_services,
            custom_listening_url,
            dark_mode,
            interface_zoom,
            animations,
            show_track_colors,
            show_track_numbers,
            always_restored,
            palettes,
            tab_order,
        },
    ))
}

pub(crate) fn has_track_column(db: &Connection, column: &str) -> rusqlite::Result<bool> {
    db.query_row(
        "SELECT EXISTS (SELECT 1 FROM pragma_table_info('tracks') WHERE name = ?1)",
        [column],
        |row| row.get(0),
    )
}

fn prepare_legacy_voice(db: &Connection) -> rusqlite::Result<()> {
    if !has_track_column(db, "instrumental")? && !has_track_column(db, "instrumental_override")? {
        db.execute(
            "ALTER TABLE tracks ADD COLUMN instrumental_override INTEGER
                 CHECK (instrumental_override IN (0, 1))",
            [],
        )?;
    }
    Ok(())
}

#[test]
fn migration_preserves_voice_and_removing_a_singer_keeps_the_track_vocal() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("voice.sqlite");
    seed_user_tracks(&path, &[1, 2, 3, 4]).unwrap();
    let mut db = connect(&path).unwrap();
    db.execute_batch(
        "UPDATE tracks SET instrumental_override=1 WHERE id=2;
         UPDATE tracks SET instrumental_override=0 WHERE id=3;
         CREATE TEMP TABLE expected AS
            SELECT id, coalesce(instrumental_override,
                NOT EXISTS (SELECT 1 FROM track_singers WHERE track_id=t.id)) AS voice
            FROM all_tracks t;"
    ).unwrap();
    migrate(&mut db).unwrap();
    migrate(&mut db).unwrap();
    assert!(!db.prepare(
        "SELECT id, voice FROM expected EXCEPT SELECT id, instrumental FROM all_tracks"
    ).unwrap().exists([]).unwrap());
    assert!(!db.prepare(
        "SELECT 1 FROM track_singers s JOIN all_tracks t ON t.id=s.track_id WHERE t.instrumental"
    ).unwrap().exists([]).unwrap());
    for invalid in ["NULL", "2"] {
        assert!(db.execute(&format!("UPDATE tracks SET instrumental={invalid} WHERE id=1"), []).is_err());
    }
    db.execute_batch(
        "INSERT INTO track_singers SELECT 4, singer_id FROM track_singers WHERE track_id=1;
         DELETE FROM track_singers WHERE track_id IN (1,4);"
    ).unwrap();
    assert_eq!(db.query_row("SELECT sum(instrumental) FROM tracks", [], |r| r.get::<_, i64>(0)).unwrap(), 1);
}

#[test]
fn reopening_after_legacy_scan_repairs_all_tracks() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("voice.sqlite");
    seed_user_tracks(&path, &[1, 2])?;
    let mut db = connect(&path)?;
    migrate(&mut db)?;
    db.execute_batch(
        "CREATE TEMP TABLE expected AS SELECT * FROM all_tracks;
         ALTER TABLE tracks ADD COLUMN instrumental_override INTEGER
             CHECK (instrumental_override IN (0, 1));
         UPDATE tracks SET instrumental_override = 1 - instrumental WHERE id = 1;
         UPDATE expected SET instrumental = 1 - instrumental WHERE id = 1;"
    )?;
    assert!(db.prepare("SELECT * FROM all_tracks").is_err());
    migrate(&mut db)?;
    migrate(&mut db)?;
    assert!(!has_track_column(&db, "instrumental_override")?);
    assert!(!db.prepare("SELECT * FROM expected EXCEPT SELECT * FROM all_tracks")?.exists([])?);
    Ok(())
}

pub(crate) fn migrate_track_voice(db: &Connection) -> rusqlite::Result<()> {
    let migrated = has_track_column(db, "instrumental")?;
    if migrated && !has_track_column(db, "instrumental_override")? {
        return Ok(());
    }
    prepare_legacy_voice(db)?;
    let split = db.table_exists(None, "builtin_tracks")?;
    let credits = db.table_exists(None, "track_singers")? && db.table_exists(None, "singers")?;
    if credits && !migrated {
        // Old libraries sometimes used a singer named "Instrumental".
        let mut names = db.prepare("SELECT id, name FROM singers")?;
        let mut rows = names.query([])?;
        while let Some(row) = rows.next()? {
            if instrumental_label(&row.get::<_, String>(1)?) {
                db.execute("DELETE FROM track_singers WHERE singer_id=?1", [row.get::<_, i64>(0)?])?;
            }
        }
    }
    if split {
        // The UNION view requires both tables to have the same number of columns.
        db.execute_batch(
            "DROP TRIGGER IF EXISTS cortina_playlist_track_insert;
             DROP TRIGGER IF EXISTS cortina_playlist_track_update;
             DROP TRIGGER IF EXISTS cortina_playlist_type_update;
             DROP VIEW IF EXISTS all_tracks;"
        )?;
    }
    for table in ["tracks", "builtin_tracks"] {
        if !split && table == "builtin_tracks" {
            continue;
        }
        if migrated {
            // Older scanners can re-add the override to personal tracks only.
            if table == "tracks" {
                db.execute_batch(
                    "UPDATE tracks SET instrumental = instrumental_override
                     WHERE instrumental_override IS NOT NULL AND instrumental <> instrumental_override;
                     ALTER TABLE tracks DROP COLUMN instrumental_override;"
                )?;
            }
            continue;
        }
        let fallback = if credits {
            "NOT EXISTS (SELECT 1 FROM track_singers WHERE track_id=t.id)"
        } else {
            "1"
        };
        db.execute_batch(&format!(
            "ALTER TABLE {table} ADD COLUMN instrumental INTEGER NOT NULL DEFAULT 0
                 CHECK (instrumental IN (0, 1));
             UPDATE {table} AS t SET instrumental=1 WHERE coalesce(instrumental_override, {fallback});
             ALTER TABLE {table} DROP COLUMN instrumental_override;"
        ))?;
        if credits {
            db.execute_batch(&format!(
                "DELETE FROM track_singers WHERE track_id IN (SELECT id FROM {table} WHERE instrumental);
                 CREATE TRIGGER {table}_clear_singers AFTER UPDATE OF instrumental ON {table}
                 WHEN NEW.instrumental BEGIN
                     DELETE FROM track_singers WHERE track_id=NEW.id;
                 END;"
            ))?;
            for (event, name) in [("INSERT", "insert"), ("UPDATE OF track_id", "move")] {
                db.execute_batch(&format!(
                    "CREATE TRIGGER {table}_singer_{name} AFTER {event} ON track_singers BEGIN
                         UPDATE {table} SET instrumental=0 WHERE id=NEW.track_id AND instrumental;
                     END;"
                ))?;
            }
        }
    }
    if split {
        db.execute_batch(
            "CREATE VIEW all_tracks AS SELECT *, 1 AS is_user_track FROM tracks
             UNION ALL SELECT *, 0 AS is_user_track FROM builtin_tracks;"
        )?;
        db.execute_batch(&format!(include_str!("playlist_cortina_checks.sql"), table = "all_tracks"))?;
    }
    Ok(())
}

fn remove_legacy_lyrics(db: &Connection) -> rusqlite::Result<()> {
    if db.table_exists(None, "lyric_recordings")? || db.table_exists(None, "lyric_works")? {
        db.execute_batch(
            "PRAGMA secure_delete=ON;
             DROP TABLE IF EXISTS lyric_recordings;
             DROP TABLE IF EXISTS lyric_works;",
        )?;
    }
    if db.table_exists(None, "settings")? {
        db.execute("DELETE FROM settings WHERE key='lyrics_version'", [])?;
    }
    Ok(())
}

fn migrate(db: &mut Connection) -> rusqlite::Result<()> {
    let transaction = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let (has_legacy_user_track, has_user_track, has_local_storage_flag) = transaction.query_row(
        "SELECT EXISTS (SELECT 1 FROM pragma_table_info('tracks') WHERE name = 'isUserTrack'),
                EXISTS (SELECT 1 FROM pragma_table_info('tracks') WHERE name = 'is_user_track'),
                EXISTS (SELECT 1 FROM pragma_table_info('tracks') WHERE name = 'is_local')",
        [],
        |row| {
            Ok((
                row.get::<_, bool>(0)?,
                row.get::<_, bool>(1)?,
                row.get::<_, bool>(2)?,
            ))
        },
    )?;
    if has_legacy_user_track {
        transaction.execute(
            "ALTER TABLE tracks RENAME COLUMN isUserTrack TO is_user_track",
            [],
        )?;
    } else if !has_user_track && !transaction.table_exists(None, "builtin_tracks")? {
        transaction.execute_batch(include_str!("track_metadata.sql"))?;
    }
    if !has_local_storage_flag {
        transaction.execute_batch(include_str!("track_local_storage.sql"))?;
    }
    if !has_track_column(&transaction, "display_color")? {
        transaction.execute("ALTER TABLE tracks ADD COLUMN display_color TEXT", [])?;
    }
    let (has_cortina, has_artist): (bool, bool) = transaction.query_row(
        "SELECT EXISTS (SELECT 1 FROM pragma_table_info('tracks') WHERE name = 'is_cortina'),
                EXISTS (SELECT 1 FROM pragma_table_info('tracks') WHERE name = 'artist')",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    if !has_cortina {
        transaction.execute(
            "ALTER TABLE tracks ADD COLUMN is_cortina INTEGER NOT NULL DEFAULT 0
                CHECK (is_cortina IN (0, 1))",
            [],
        )?;
    }
    if !has_artist {
        transaction.execute("ALTER TABLE tracks ADD COLUMN artist TEXT", [])?;
    }
    let (has_legacy_genres, has_musical_types): (bool, bool) = transaction.query_row(
        "SELECT EXISTS (SELECT 1 FROM sqlite_schema WHERE type = 'table' AND name = 'musical_genres'),
                EXISTS (SELECT 1 FROM sqlite_schema WHERE type = 'table' AND name = 'musical_types')",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    if has_legacy_genres {
        transaction.execute_batch(include_str!("track_details.sql"))?;
    }
    if (has_legacy_genres || has_musical_types)
        && !crate::reference_data::Kind::MusicalType.has_origin(&transaction)?
        && transaction.query_row(
            "SELECT EXISTS (SELECT 1 FROM musical_types WHERE trim(name) = 'Cortina' COLLATE NOCASE)",
            [],
            |row| row.get::<_, bool>(0),
        )?
    {
        transaction.execute_batch(include_str!("cortina_status.sql"))?;
    }
    let (has_tandas, has_tanda_orchestra, has_tanda_date): (bool, bool, bool) = transaction.query_row(
        "SELECT EXISTS (SELECT 1 FROM sqlite_schema WHERE type = 'table' AND name = 'tandas'),
                EXISTS (SELECT 1 FROM pragma_table_info('tandas') WHERE name = 'primary_orchestra_id'),
                EXISTS (SELECT 1 FROM pragma_table_info('tandas') WHERE name = 'created_at')",
        [],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?;
    if has_tandas && !has_tanda_orchestra {
        transaction.execute(
            "ALTER TABLE tandas ADD COLUMN primary_orchestra_id INTEGER
             REFERENCES orchestras(id) ON DELETE SET NULL",
            [],
        )?;
    }
    if has_tandas && !has_tanda_date {
        transaction.execute("ALTER TABLE tandas ADD COLUMN created_at TEXT", [])?;
    }
    if has_tandas {
        transaction.execute_batch(include_str!("tandas/folders.sql"))?;
        let has_membership_id = transaction.query_row(
            "SELECT EXISTS (SELECT 1 FROM pragma_table_info('tanda_folder_tandas') WHERE name = 'id')",
            [],
            |row| row.get::<_, bool>(0),
        )?;
        if !has_membership_id {
            transaction.execute_batch(
                "ALTER TABLE tanda_folder_tandas RENAME TO old_tanda_folder_tandas;
                 DROP INDEX IF EXISTS tanda_folder_tandas_by_folder;",
            )?;
            transaction.execute_batch(include_str!("tandas/folders.sql"))?;
            // Preserve the insertion order of existing memberships using their legacy rowids.
            transaction.execute_batch(
                "INSERT INTO tanda_folder_tandas (id, tanda_id, folder_id)
                 SELECT rowid, tanda_id, folder_id FROM old_tanda_folder_tandas;
                 DROP TABLE old_tanda_folder_tandas;",
            )?;
        }
    }
    transaction.execute_batch(include_str!("playlists.sql"))?;
    let has_playlist_metadata = transaction.query_row(
        "SELECT EXISTS (SELECT 1 FROM pragma_table_info('playlists') WHERE name = 'is_system')",
        [],
        |row| row.get::<_, bool>(0),
    )?;
    if !has_playlist_metadata {
        transaction.execute_batch(include_str!("playlist_metadata.sql"))?;
    }
    transaction.execute_batch(include_str!("playlist_folders.sql"))?;
    let (has_playlist_order, has_playlist_description, has_playlist_icon): (bool, bool, bool) =
        transaction.query_row(
            "SELECT EXISTS (SELECT 1 FROM pragma_table_info('playlists') WHERE name = 'sort_position'),
                    EXISTS (SELECT 1 FROM pragma_table_info('playlists') WHERE name = 'description'),
                    EXISTS (SELECT 1 FROM pragma_table_info('playlists') WHERE name = 'icon')",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )?;
    if !has_playlist_order {
        transaction.execute("ALTER TABLE playlists ADD COLUMN sort_position INTEGER", [])?;
    }
    if !has_playlist_description {
        transaction.execute("ALTER TABLE playlists ADD COLUMN description TEXT", [])?;
    }
    if !has_playlist_icon {
        transaction.execute("ALTER TABLE playlists ADD COLUMN icon TEXT", [])?;
    }
    let has_playlist_cortina = transaction.query_row(
        "SELECT EXISTS (SELECT 1 FROM pragma_table_info('playlists') WHERE name = 'is_cortina')",
        [],
        |row| row.get::<_, bool>(0),
    )?;
    if !has_playlist_cortina {
        transaction.execute_batch(include_str!("playlist_cortinas.sql"))?;
        transaction.execute_batch(&format!(include_str!("playlist_cortina_checks.sql"), table = "tracks"))?;
    }
    let has_folder_cortina = transaction.query_row(
        "SELECT EXISTS (SELECT 1 FROM pragma_table_info('playlist_folders') WHERE name = 'is_cortina')",
        [],
        |row| row.get::<_, bool>(0),
    )?;
    if !has_folder_cortina {
        crate::playlists::migrate_folder_types(&transaction)?;
    }
    let has_folder_parent: bool = transaction.query_row(
        "SELECT EXISTS (SELECT 1 FROM pragma_table_info('playlist_folders') WHERE name = 'parent_id')",
        [],
        |row| row.get(0),
    )?;
    if !has_folder_parent {
        transaction.execute_batch(
            "ALTER TABLE playlist_folders ADD COLUMN parent_id INTEGER
                 REFERENCES playlist_folders(id) ON DELETE SET NULL;
             CREATE INDEX playlist_folders_by_parent ON playlist_folders(parent_id);",
        )?;
    }
    let has_broadcast_details = transaction.query_row(
        "SELECT EXISTS (SELECT 1 FROM pragma_table_info('playlist_tracks') WHERE name = 'broadcast_path')",
        [],
        |row| row.get::<_, bool>(0),
    )?;
    if !has_broadcast_details {
        transaction.execute_batch(
            "ALTER TABLE playlist_tracks ADD COLUMN broadcast_path TEXT;
             ALTER TABLE playlist_tracks ADD COLUMN is_cortina INTEGER NOT NULL DEFAULT 0
                 CHECK (is_cortina IN (0, 1));
             ALTER TABLE playlist_tracks ADD COLUMN broadcast_played INTEGER NOT NULL DEFAULT 0
                 CHECK (broadcast_played IN (0, 1));
             UPDATE playlist_tracks AS entry SET broadcast_played = 1
             WHERE EXISTS (
                 SELECT 1 FROM playlists p JOIN playlist_tracks last ON last.playlist_id = p.id
                 WHERE p.id = entry.playlist_id AND p.name = 'broadcast' AND p.is_system = 1
                     AND last.is_last_track_played = 1 AND entry.position <= last.position
             );",
        )?;
    }
    let has_broadcast_speed = transaction.query_row(
        "SELECT EXISTS (SELECT 1 FROM pragma_table_info('playlist_tracks') WHERE name = 'broadcast_speed')",
        [],
        |row| row.get::<_, bool>(0),
    )?;
    if !has_broadcast_speed {
        transaction.execute_batch(
            "ALTER TABLE playlist_tracks ADD COLUMN broadcast_speed INTEGER NOT NULL DEFAULT 100
                 CHECK (broadcast_speed BETWEEN 80 AND 120);",
        )?;
    }
    let has_speed_override = transaction.query_row(
        "SELECT EXISTS (SELECT 1 FROM pragma_table_info('playlist_tracks') WHERE name = 'has_broadcast_speed_override')",
        [],
        |row| row.get::<_, bool>(0),
    )?;
    if !has_speed_override {
        transaction.execute_batch(
            "ALTER TABLE playlist_tracks ADD COLUMN has_broadcast_speed_override INTEGER NOT NULL DEFAULT 0
                 CHECK (has_broadcast_speed_override IN (0, 1));
             UPDATE playlist_tracks SET has_broadcast_speed_override = 1 WHERE broadcast_speed != 100;",
        )?;
    }
    let has_tanda_start = transaction.query_row(
        "SELECT EXISTS (SELECT 1 FROM pragma_table_info('playlist_tracks') WHERE name = 'broadcast_tanda_start')",
        [],
        |row| row.get::<_, bool>(0),
    )?;
    if !has_tanda_start {
        transaction.execute_batch(
            "ALTER TABLE playlist_tracks ADD COLUMN broadcast_tanda_start INTEGER NOT NULL DEFAULT 0
                 CHECK (broadcast_tanda_start IN (0, 1));",
        )?;
    }
    if !transaction.query_row(
        "SELECT EXISTS (SELECT 1 FROM pragma_table_info('playlist_tracks') WHERE name='broadcast_slot')",
        [], |row| row.get::<_, bool>(0),
    )? {
        transaction.execute_batch(
            "ALTER TABLE playlist_tracks ADD COLUMN broadcast_slot INTEGER;
             ALTER TABLE playlist_tracks ADD COLUMN broadcast_active INTEGER NOT NULL DEFAULT 1
                 CHECK (broadcast_active IN (0, 1));",
        )?;
    }
    if !transaction.query_row(
        "SELECT EXISTS (SELECT 1 FROM pragma_table_info('playlist_tracks') WHERE name='broadcast_karaoke')",
        [], |row| row.get::<_, bool>(0),
    )? {
        transaction.execute_batch("ALTER TABLE playlist_tracks ADD COLUMN broadcast_karaoke TEXT")?;
    }
    // NULL means use the track's equalizer. An explicit 0/0/0 overrides it.
    for (table, prefix) in [("tandas", ""), ("playlist_tracks", "broadcast_")] {
        if table == "tandas" && !has_tandas {
            continue;
        }
        let bass = format!("{prefix}eq_bass");
        let mid = format!("{prefix}eq_mid");
        let treble = format!("{prefix}eq_treble");
        let has_equalizer: bool = transaction.query_row(
            "SELECT EXISTS (SELECT 1 FROM pragma_table_info(?1) WHERE name = ?2)",
            params![table, treble],
            |row| row.get(0),
        )?;
        if !has_equalizer {
            transaction.execute_batch(&format!(
                "ALTER TABLE {table} ADD COLUMN {bass} INTEGER CHECK ({bass} BETWEEN -12 AND 12);
                 ALTER TABLE {table} ADD COLUMN {mid} INTEGER CHECK ({mid} BETWEEN -12 AND 12);
                 ALTER TABLE {table} ADD COLUMN {treble} INTEGER CHECK (
                     {treble} BETWEEN -12 AND 12
                     AND ({bass} IS NULL) = ({mid} IS NULL)
                     AND ({bass} IS NULL) = ({treble} IS NULL)
                 );"
            ))?;
        }
    }
    let has_track_audio = transaction.query_row(
        "SELECT EXISTS (SELECT 1 FROM pragma_table_info('tracks') WHERE name = 'playback_speed')",
        [],
        |row| row.get::<_, bool>(0),
    )?;
    if !has_track_audio {
        transaction.execute_batch(include_str!("track_audio.sql"))?;
    } else if transaction.query_row(
        "SELECT instr(sql, 'CHECK (playback_speed BETWEEN 80 AND 120)') > 0
         FROM sqlite_schema WHERE type = 'table' AND name = 'tracks'",
        [],
        |row| row.get::<_, bool>(0),
    )? {
        transaction.execute_batch(include_str!("track_speed_limit.sql"))?;
    }
    let has_playback_start = transaction.query_row(
        "SELECT EXISTS (SELECT 1 FROM pragma_table_info('tracks') WHERE name = 'playback_start_ms')",
        [],
        |row| row.get::<_, bool>(0),
    )?;
    if !has_playback_start {
        transaction.execute_batch(
            "ALTER TABLE tracks ADD COLUMN playback_start_ms INTEGER NOT NULL DEFAULT 0
                 CHECK (playback_start_ms BETWEEN 0 AND 4294967295);",
        )?;
    }
    let has_playback_end = transaction.query_row(
        "SELECT EXISTS (SELECT 1 FROM pragma_table_info('tracks') WHERE name = 'playback_end_ms')",
        [],
        |row| row.get::<_, bool>(0),
    )?;
    if !has_playback_end {
        transaction.execute_batch(
            "ALTER TABLE tracks ADD COLUMN playback_end_ms INTEGER
                 CHECK (playback_end_ms BETWEEN 1 AND 4294967295 AND playback_end_ms > playback_start_ms);",
        )?;
    }
    if !has_track_column(&transaction, "playback_gain_db")? {
        transaction.execute_batch(
            "ALTER TABLE tracks ADD COLUMN playback_gain_db INTEGER NOT NULL DEFAULT 0
                 CHECK (playback_gain_db BETWEEN -12 AND 12);",
        )?;
    }
    transaction.execute_batch("CREATE TABLE IF NOT EXISTS settings (key TEXT NOT NULL PRIMARY KEY, value TEXT NOT NULL)")?;
    if !has_track_column(&transaction, "restored_file_path")? {
        transaction.execute_batch("ALTER TABLE tracks ADD COLUMN restored_file_path TEXT;
            ALTER TABLE tracks ADD COLUMN prefer_restored INTEGER NOT NULL DEFAULT 0;
            ALTER TABLE tracks ADD COLUMN original_restored INTEGER NOT NULL DEFAULT 0;
            CREATE INDEX tracks_restored_path ON tracks(restored_file_path) WHERE restored_file_path IS NOT NULL")?;
    }
    prepare_legacy_voice(&transaction)?;
    crate::reference_data::migrate(&transaction)?;
    crate::library_repair::migrate(&transaction)?;
    let transaction = if (has_musical_types || has_legacy_genres)
        && !transaction.table_exists(None, "builtin_tracks")?
    {
        transaction.commit()?;
        split::migrate(db)?;
        db.transaction_with_behavior(TransactionBehavior::Immediate)?
    } else {
        transaction
    };
    builtin_tracks::migrate(&transaction)?;
    migrate_track_voice(&transaction)?;
    remove_legacy_lyrics(&transaction)?;
    transaction.execute_batch(
        "CREATE TABLE IF NOT EXISTS manual_classification (
            track_id INTEGER PRIMARY KEY REFERENCES tracks(id) ON DELETE CASCADE
         );
         CREATE TABLE IF NOT EXISTS cortina_audio (
            path TEXT PRIMARY KEY, size INTEGER NOT NULL, modified TEXT NOT NULL, digest BLOB NOT NULL
         );
         CREATE TABLE IF NOT EXISTS scan_cache (
            path TEXT PRIMARY KEY, size INTEGER NOT NULL, modified TEXT NOT NULL
         );"
    )?;
    transaction.execute_batch(
        "CREATE TABLE IF NOT EXISTS broadcast_plays (
            id INTEGER PRIMARY KEY,
            track_id INTEGER NOT NULL REFERENCES track_ids(id) ON DELETE CASCADE,
            played_at INTEGER NOT NULL DEFAULT (unixepoch()),
            group_position INTEGER NOT NULL,
            group_size INTEGER NOT NULL
         ) STRICT;
         CREATE INDEX IF NOT EXISTS plays_by_track ON broadcast_plays(track_id);
         CREATE TABLE IF NOT EXISTS liked_tracks (
            track_id INTEGER PRIMARY KEY REFERENCES builtin_tracks(id) ON DELETE CASCADE
        )",
    )?;
    if transaction.table_exists(None,"builtin_tracks")? {
        transaction.execute_batch(include_str!("versions.sql"))?;
        crate::versions::fold_shared_paths(&transaction)?;
    }
    transaction.commit()
}

pub(crate) fn read(db: &Connection) -> rusqlite::Result<Catalog> {
    let mut orchestras = db
        .prepare(&format!(
            "SELECT o.id,o.name,o.is_modern FROM orchestras o
             WHERE trim(o.name) != ?1 COLLATE NOCASE
               AND (o.is_modern OR o.ranking IS NOT NULL OR EXISTS (
                   SELECT 1 FROM track_orchestras link JOIN builtin_tracks t ON t.id = link.track_id
                   WHERE link.orchestra_id = o.id AND t.is_cortina = 0
               ))
             ORDER BY {}",
            crate::reference_data::ORCHESTRA_ORDER
        ))?
        .query_map([crate::library::UNKNOWN_ORCHESTRA], |r| {
            Ok(Orchestra {
                id: r.get(0)?,
                name: r.get(1)?,
                count: 0,
                is_modern: r.get(2)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let tracks = read_tracks(db, false)?;
    let mut counts = HashMap::new();
    for id in tracks.iter().flat_map(|track| &track.orchestras) {
        *counts.entry(*id).or_insert(0) += 1;
    }
    for orchestra in &mut orchestras {
        orchestra.count = counts.get(&orchestra.id).copied().unwrap_or(0);
    }
    let years = tracks.iter().filter_map(|t| t.year);
    let range = (years.clone().min().unwrap_or(0), years.max().unwrap_or(0));
    Ok(Catalog {
        liked_tracks: db
            .prepare("SELECT track_id FROM liked_tracks")?
            .query_map([], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?,
        orchestras,
        pending_review: review::pending(&tracks),
        tracks,
        music_tracks: read_tracks(db, true)?,
        years: range,
    })
}

pub(crate) fn read_tracks(db: &Connection, user_tracks: bool) -> rusqlite::Result<Vec<Track>> {
    let mut alternates:HashMap<i64,Vec<PathBuf>>=HashMap::new();
    if user_tracks && db.table_exists(None,"audio_versions")?{
        let mut stmt=db.prepare("SELECT v.track_id,v.file_path FROM audio_versions v JOIN tracks t ON t.id=v.track_id WHERE NOT t.is_cortina")?;
        for r in stmt.query_map([],|r|Ok((r.get(0)?,r.get::<_,String>(1)?)))?{
            let (id,file)=r?;
            alternates.entry(id).or_default().push(file.into());
        }
    }
    let table = if user_tracks { "tracks" } else { "builtin_tracks" };
    let mut singers: HashMap<i64, Vec<String>> = HashMap::new();
    let mut q = db.prepare(&format!(
        "SELECT ts.track_id, s.name FROM track_singers ts
         JOIN singers s ON s.id = ts.singer_id JOIN {table} t ON t.id = ts.track_id
         WHERE (NOT ?1 OR t.is_local = 1)
         ORDER BY s.name",
    ))?;
    for row in q.query_map([user_tracks], |r| Ok((r.get(0)?, r.get(1)?)))? {
        let (track, name): (i64, String) = row?;
        if !instrumental_label(&name) {
            singers.entry(track).or_default().push(name);
        }
    }
    let mut tags: HashMap<i64, Vec<String>> = HashMap::new();
    let mut q = db.prepare(&format!(
        "SELECT link.track_id, tag.name FROM track_tags link
         JOIN tags tag ON tag.id = link.tag_id JOIN {table} t ON t.id = link.track_id
         WHERE (NOT ?1 OR t.is_local = 1)",
    ))?;
    for row in q.query_map([user_tracks], |r| Ok((r.get(0)?, r.get(1)?)))? {
        let (track, name) = row?;
        tags.entry(track).or_default().push(name);
    }
    let mut links: HashMap<i64, Vec<(i64, String)>> = HashMap::new();
    let mut q = db.prepare(&format!(
        "SELECT link.track_id, o.id, o.name FROM track_orchestras link
         JOIN orchestras o ON o.id = link.orchestra_id JOIN {table} t ON t.id = link.track_id
         WHERE (NOT ?1 OR t.is_local = 1)
           AND t.is_cortina = 0 AND trim(o.name) != ?2 COLLATE NOCASE
         ORDER BY o.id",
    ))?;
    for row in q.query_map(
        params![user_tracks, crate::library::UNKNOWN_ORCHESTRA],
        |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?))),
    )? {
        let (track, orchestra) = row?;
        links.entry(track).or_default().push(orchestra);
    }
    let display_color = if has_track_column(db, "display_color")? { "t.display_color" } else { "NULL" };
    let gain_db = if has_track_column(db, "playback_gain_db")? { "t.playback_gain_db" } else { "0" };
    let version = if has_track_column(db,"restored_file_path")? {
        "t.restored_file_path, (t.prefer_restored OR EXISTS(SELECT 1 FROM settings WHERE key='always_restored' AND value='true')), t.original_restored"
    } else {"NULL,0,0"};
    let times = if has_track_column(db, "playback_start_ms")? {
        "t.playback_start_ms, t.playback_end_ms"
    } else {
        "0, NULL"
    };
    let mut q = db.prepare(&format!("SELECT t.id,t.title,t.date,ty.name,o.name,t.is_local,
            CASE WHEN ?1 THEN t.file_path END, t.rating, t.is_cortina, t.artist, t.genre,
             t.bpm, t.comments, datetime(t.added_at), t.eq_bass, t.eq_mid, t.eq_treble, t.playback_speed,
               {gain_db}, o.id, {display_color}, {version}, t.instrumental,
               {times}
         FROM {table} t
        JOIN musical_types ty ON ty.id=t.musical_type_id JOIN orchestras o ON o.id=t.primary_orchestra_id
        WHERE (NOT ?1 OR t.is_local = 1)
         ORDER BY t.date IS NULL,t.date,t.title COLLATE NOCASE,t.id"))?;
    let mut tracks = Vec::new();
    let mut rows = q.query([user_tracks])?;
    while let Some(row) = rows.next()? {
        let id = row.get::<_, i64>(0)?;
        let title = row.get::<_, Option<String>>(1)?.unwrap_or_default();
        let artist: Option<String> = row.get(9)?;
        let date = row.get::<_, Option<String>>(2)?.unwrap_or_default();
        let year = date.get(..4).and_then(|v| v.parse().ok());
        let (ids, names): (Vec<_>, Vec<_>) =
            links.remove(&id).unwrap_or_default().into_iter().unzip();
        let mut singers = singers.remove(&id).unwrap_or_default();
        let instrumental: bool = row.get(24)?;
        if instrumental {
            singers.clear();
        }
        let tags = tags.remove(&id).unwrap_or_default();
        let track_type = row.get::<_, String>(3)?;
        let search = names
            .iter()
            .chain(&singers)
            .chain(&tags)
            .chain([&title, &track_type])
            .chain(&artist)
            .map(|s| key(s))
            .collect::<Vec<_>>()
            .join(" ");
        tracks.push(Track {
            id,
            audio: TrackAudio::read(row, 14)?,
            start_ms: row.get(25)?,
            end_ms: row.get(26)?,
            version: crate::restoration::Version::from_row(row,21)?,
            alternate_files:alternates.remove(&id).unwrap_or_default(),
            is_local: row.get(5)?,
            is_cortina: row.get(8)?,
            file_path: row
                .get::<_, Option<String>>(6)?
                .filter(|path| !path.trim().is_empty())
                .map(PathBuf::from),
            rating: row.get(7)?,
            color: TrackColor::from_id(row.get::<_, Option<String>>(20)?.as_deref()),
            title,
            artist,
            date,
            added_at: row.get(13)?,
            year,
            track_type,
            genre: row.get(10)?,
            bpm: row.get(11)?,
            comments: row.get(12)?,
            primary: row.get(4)?,
            primary_orchestra_id: row.get(19)?,
            orchestras: ids,
            orchestra_names: names,
            singers,
            instrumental,
            tags,
            search,
        });
    }
    Ok(tracks)
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrates_existing_playlists_and_creates_broadcast_once() {
        let mut db = Connection::open_in_memory().unwrap();
        db.execute_batch(
            "CREATE TABLE tracks (
                 id INTEGER PRIMARY KEY,
                 is_cortina INTEGER NOT NULL DEFAULT 0
             ) STRICT;
             INSERT INTO tracks (id, is_cortina) VALUES (1, 0), (2, 1);",
        )
        .unwrap();
        db.execute_batch(include_str!("playlists.sql")).unwrap();
        db.execute_batch(include_str!("playlist_folders.sql"))
            .unwrap();
        db.execute_batch(
            "INSERT INTO playlists (id, name) VALUES (1, 'Soirée'), (2, 'Cortinas'), (3, 'Empty');
             INSERT INTO playlist_tracks (playlist_id, position, track_id)
             VALUES (1, 1, 1), (1, 2, 2), (2, 1, 2);
             INSERT INTO playlist_folders (id, name)
             VALUES (1, 'Mixed'), (2, 'Cortinas only'), (3, 'Empty'), (4, 'Music only');
             INSERT INTO playlist_folder_playlists (folder_id, playlist_id)
             VALUES (1, 1), (1, 2), (2, 2), (4, 1);",
        )
        .unwrap();

        migrate(&mut db).unwrap();
        migrate(&mut db).unwrap();

        let broadcast_count: i64 = db
            .query_row(
                "SELECT count(*) FROM playlists
                 WHERE name = 'broadcast' AND is_system = 1 AND created_at = updated_at",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(broadcast_count, 1);
        let original_track_kept: bool = db
            .query_row(
                "SELECT track_id = 1 AND is_system = 0 AND is_last_track_played = 0
                 FROM playlist_tracks WHERE playlist_id = 1 AND position = 1",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(original_track_kept);
        let types = db
            .prepare("SELECT is_cortina FROM playlists ORDER BY id")
            .unwrap()
            .query_map([], |row| row.get::<_, bool>(0))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();
        assert_eq!(types, [false, true, false, false]);
        let folders = db
            .prepare(
                "SELECT f.id, f.name, f.is_cortina, pf.playlist_id FROM playlist_folders f
                 LEFT JOIN playlist_folder_playlists pf ON pf.folder_id = f.id ORDER BY f.id",
            )
            .unwrap()
            .query_map([], |row| {
                Ok((
                    row.get(0)?,
                    row.get::<_, String>(1)?,
                    row.get(2)?,
                    row.get(3)?,
                ))
            })
            .unwrap()
            .collect::<rusqlite::Result<Vec<(i64, String, bool, Option<i64>)>>>()
            .unwrap();
        assert_eq!(
            folders,
            [
                (1, "Mixed".into(), false, Some(1)),
                (2, "Cortinas only".into(), true, Some(2)),
                (3, "Empty".into(), false, None),
                (4, "Music only".into(), false, Some(1)),
                (5, "Mixed".into(), true, Some(2)),
            ]
        );
        for sql in [
            "INSERT INTO playlist_folder_playlists VALUES (3, 2)",
            "UPDATE playlist_folder_playlists SET folder_id = 3 WHERE folder_id = 2",
            "UPDATE playlist_folders SET is_cortina = 0 WHERE id = 2",
            "UPDATE playlists SET is_cortina = 0 WHERE id = 2",
        ] {
            assert!(db.execute(sql, []).is_err());
        }
        assert!(db
            .execute(
                "INSERT INTO playlist_tracks (playlist_id, position, track_id) VALUES (2, 2, 1)",
                [],
            )
            .is_err());
        assert!(db
            .execute("UPDATE tracks SET is_cortina = 0 WHERE id = 2", [])
            .is_err());
    }

    #[test]
    fn migrates_track_metadata_without_inventing_addition_dates() {
        let mut db = Connection::open_in_memory().unwrap();
        db.execute_batch(
            "CREATE TABLE tracks (id INTEGER PRIMARY KEY) STRICT;
             INSERT INTO tracks (id) VALUES (1);",
        )
        .unwrap();

        migrate(&mut db).unwrap();
        migrate(&mut db).unwrap();

        let existing_track_has_defaults = db
            .query_row(
                "SELECT bpm IS NULL AND play_count = 0 AND added_at IS NULL
                        AND last_played_at IS NULL AND file_path IS NULL AND is_user_track = 0
                          AND is_local = 0 AND is_cortina = 0 AND artist IS NULL
                           AND eq_bass = 0 AND eq_mid = 0 AND eq_treble = 0 AND playback_speed = 100
                           AND playback_gain_db = 0
                 FROM tracks WHERE id = 1",
                [],
                |row| row.get::<_, bool>(0),
            )
            .unwrap();
        assert!(existing_track_has_defaults);

        db.execute(
            "INSERT INTO tracks (id, bpm, is_user_track) VALUES (2, 62.5, 1)",
            [],
        )
        .unwrap();
        let added_at = db
            .query_row("SELECT added_at FROM tracks WHERE id = 2", [], |row| {
                row.get::<_, String>(0)
            })
            .unwrap();
        assert_eq!(added_at.len(), 19);
    }

    #[test]
    fn raises_the_saved_speed_limit_without_resetting_existing_values() {
        let mut db = Connection::open_in_memory().unwrap();
        db.execute("CREATE TABLE tracks (id INTEGER PRIMARY KEY) STRICT", [])
            .unwrap();
        db.execute_batch(include_str!("track_audio.sql")).unwrap();
        db.execute_batch(
            "ALTER TABLE tracks DROP COLUMN playback_speed;
             ALTER TABLE tracks ADD COLUMN playback_speed INTEGER NOT NULL DEFAULT 100
                 CHECK (playback_speed BETWEEN 80 AND 120);
             INSERT INTO tracks (id, playback_speed) VALUES (1, 117);",
        ).unwrap();

        migrate(&mut db).unwrap();
        let speed = |db: &Connection| {
            db.query_row("SELECT playback_speed FROM tracks WHERE id = 1", [], |row| {
                row.get::<_, u8>(0)
            })
            .unwrap()
        };
        assert_eq!(speed(&db), 117);
        db.execute("UPDATE tracks SET playback_speed = 130", [])
            .unwrap();
        assert!(db.execute("UPDATE tracks SET playback_speed = 131", []).is_err());
        assert!(db.execute("UPDATE tracks SET playback_speed = 79", []).is_err());
        migrate(&mut db).unwrap();
        assert_eq!(speed(&db), 130);
    }

    #[test]
    fn opens_bundled_catalog_without_losing_associations() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("catalogue.sqlite");
        fs::write(&path, SHIPPED_DATABASE).unwrap();
        let (db, settings) = open(&path).unwrap();
        assert!(!db.tracks.is_empty());
        assert!(db
            .orchestras
            .iter()
            .any(|o| o.name == "Bandonegro" && o.count > 0));
        let rankings = settings
            .db
            .prepare("SELECT id, coalesce(ranking, 6) FROM orchestras")
            .unwrap()
            .query_map([], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, u8>(1)?)))
            .unwrap()
            .collect::<Result<HashMap<_, _>, _>>()
            .unwrap();
        assert!(db.orchestras.iter().map(|o| rankings[&o.id]).is_sorted());
        assert!(db.tracks.iter().all(|t| !t.orchestras.is_empty()));
        assert_eq!(
            db.orchestras.iter().map(|o| o.count).sum::<usize>(),
            db.tracks.iter().map(|t| t.orchestras.len()).sum::<usize>()
        );
        assert!(db.tracks.iter().any(|t| t.singers.len() > 1));
        assert!(db.tracks.iter().any(|t| t.singers.is_empty()));
    }

    #[test]
    fn track_search_combines_orchestra_type_tag_and_instrumentals() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("catalogue.sqlite");
        for user_tracks in [false, true] {
            seed_user_tracks(
                &path,
                if user_tracks {
                    &[2202, 2213, 2231]
                } else {
                    &[]
                },
            )
            .unwrap();
            let mut connection = connect(&path).unwrap();
            // Tag one Di Sarli vals and one Di Sarli tango; leave a second vals untagged.
            connection
                .execute_batch(
                    "DELETE FROM track_singers WHERE track_id IN (2213, 2231);
                 INSERT INTO singers (name) VALUES ('Instrumental');
                 INSERT INTO track_singers (track_id, singer_id) VALUES (2231, last_insert_rowid());
                 INSERT INTO tags (name) VALUES ('Soirée test'), ('Instrumental');
                 INSERT INTO track_tags (track_id, tag_id)
                 SELECT track_ids.id, tags.id FROM track_ids CROSS JOIN tags
                 WHERE track_ids.id IN (2202, 2213) AND tags.name = 'Soirée test';
                 INSERT INTO track_tags (track_id, tag_id)
                 SELECT 2202, id FROM tags WHERE name = 'Instrumental';",
                )
                .unwrap();

            connection
                .execute("UPDATE tracks SET is_local = 1", [])
                .unwrap();
            migrate(&mut connection).unwrap();
            let tracks = read_tracks(&connection, user_tracks).unwrap();
            let results = |query| {
                let words = search_words(query);
                tracks
                    .iter()
                    .filter(|track| track.matches_search(&words))
                    .map(|track| track.id)
                    .collect::<Vec<_>>()
            };
            let valses = results("di sarli vals");
            assert!(valses.contains(&2213));
            assert!(valses.contains(&2231));
            assert!(!valses.contains(&2202));
            assert_eq!(results("di sarli vals soiree test"), [2213]);
            assert_eq!(results("di sarli soiree test instrumental"), [2213]);
            assert_eq!(results("di sarli soiree test INSTRU"), [2213]);
            assert!(results("di sarli vals instrumentaux").contains(&2231));
        }
    }

    fn legacy_database(path: &Path) -> Connection {
        seed_user_tracks(path, &[]).unwrap();
        let db = connect(path).unwrap();
        db.execute_batch(
            "PRAGMA foreign_keys = OFF;
             PRAGMA legacy_alter_table = OFF;
             DROP VIEW all_tracks;
             DROP TRIGGER cortina_playlist_track_insert;
             DROP TRIGGER cortina_playlist_track_update;
             DROP TRIGGER cortina_playlist_type_update;
             DROP TABLE tracks;
             ALTER TABLE track_ids RENAME TO tracks;
             DROP TABLE tracks;
             CREATE TABLE tracks (
                id INTEGER PRIMARY KEY, title TEXT, date TEXT, musical_type_id INTEGER,
                rating INTEGER, primary_orchestra_id INTEGER, is_cortina INTEGER,
                artist TEXT, genre TEXT, comments TEXT
             ) STRICT;
             INSERT INTO tracks SELECT id, title, date, musical_type_id, rating,
                 primary_orchestra_id, is_cortina, artist, genre, comments FROM builtin_tracks;
             DROP TABLE builtin_tracks;
             PRAGMA foreign_keys = ON;",
        )
        .unwrap();
        db.execute_batch(include_str!("track_metadata.sql"))
            .unwrap();
        db.execute_batch(include_str!("track_local_storage.sql"))
            .unwrap();
        db
    }

    #[test]
    fn split_preserves_mixed_lists_and_reserves_catalogue_ids() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("mixed.sqlite");
        let mut db = legacy_database(&path);
        db.execute_batch(
            "BEGIN;
             UPDATE tracks SET is_user_track = 1, file_path = 'local.wav', play_count = 7
                 WHERE id = 1;
             UPDATE tracks SET is_local = 1, rating = 4 WHERE id = 2;
             INSERT INTO playlists (id, name) VALUES (10, 'Mixed');
             INSERT INTO playlist_tracks (playlist_id, position, track_id) VALUES (10, 1, 2), (10, 2, 1);
             INSERT INTO tandas (id, musical_type_id) VALUES (10, 1);
             INSERT INTO tanda_tracks (tanda_id, position, track_id) VALUES (10, 1, 1), (10, 2, 2);
             COMMIT;",
        ).unwrap();
        migrate(&mut db).unwrap();
        migrate(&mut db).unwrap();
        assert!(db.query_row(
            "SELECT (SELECT count(*) FROM tracks) = 1
                AND EXISTS (SELECT 1 FROM tracks WHERE id = 1 AND file_path = 'local.wav' AND play_count = 7)
                AND EXISTS (SELECT 1 FROM builtin_tracks WHERE id = 2 AND is_local AND rating = 4)
                AND (SELECT group_concat(track_id ORDER BY position) FROM playlist_tracks WHERE playlist_id = 10) = '2,1'
                AND (SELECT group_concat(track_id ORDER BY position) FROM tanda_tracks WHERE tanda_id = 10) = '1,2'
                AND NOT EXISTS (SELECT 1 FROM pragma_foreign_key_check)",
            [], |r| r.get::<_, bool>(0),
        ).unwrap());
        assert!(db
            .execute(
                "INSERT INTO tracks SELECT * FROM builtin_tracks WHERE id = 2",
                []
            )
            .is_err());
        assert!(db.execute("DELETE FROM tracks WHERE id = 1", []).is_err());
        let tx = db.transaction().unwrap();
        tx.execute(
            "INSERT INTO tracks (title, musical_type_id, primary_orchestra_id)
             SELECT 'New', musical_type_id, primary_orchestra_id FROM builtin_tracks WHERE id = 2",
            [],
        )
        .unwrap();
        let id = tx.last_insert_rowid();
        assert!(tx
            .query_row("SELECT ?1 > max(id) FROM builtin_tracks", [id], |r| r
                .get::<_, bool>(0))
            .unwrap());
        tx.execute("INSERT INTO track_orchestras SELECT id, primary_orchestra_id FROM tracks WHERE id = ?1", [id]).unwrap();
        tx.commit().unwrap();
    }

    #[test]
    fn excludes_user_tracks_from_the_catalog_and_orchestra_counts() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("catalogue.sqlite");
        let connection = legacy_database(&path);
        let original: usize = connection
            .query_row("SELECT count(*) FROM tracks", [], |r| r.get(0))
            .unwrap();
        let id = connection
            .query_row("SELECT max(id) FROM tracks", [], |row| row.get::<_, i64>(0))
            .unwrap();
        connection
            .execute(
                "UPDATE tracks SET is_user_track = 1, title = 'Private test track' WHERE id = ?1",
                [id],
            )
            .unwrap();
        connection
            .execute(
                "ALTER TABLE tracks RENAME COLUMN is_user_track TO isUserTrack",
                [],
            )
            .unwrap();
        drop(connection);

        let (db, _) = open(&path).unwrap();
        assert_eq!(db.tracks.len(), original - 1);
        assert!(db.tracks.iter().all(|t| t.title != "Private test track"));
        assert_eq!(
            db.orchestras.iter().map(|o| o.count).sum::<usize>(),
            db.tracks.iter().map(|t| t.orchestras.len()).sum::<usize>()
        );
    }

    #[test]
    fn migrates_existing_catalog_and_restores_audio_settings() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("catalogue.sqlite");
        let legacy = legacy_database(&path);
        legacy.execute_batch(
            "BEGIN;
             DROP INDEX musical_type_unique_name;
             ALTER TABLE musical_types RENAME TO musical_genres;
             CREATE UNIQUE INDEX musical_genre_unique_name ON musical_genres(trim(name) COLLATE NOCASE);
             ALTER TABLE tracks RENAME COLUMN musical_type_id TO musical_genre_id;
             ALTER TABLE tandas RENAME COLUMN musical_type_id TO musical_genre_id;
             ALTER TABLE tracks DROP COLUMN genre;
             ALTER TABLE tracks DROP COLUMN comments;
             UPDATE tracks SET is_cortina = 1 WHERE id = 1;
             INSERT INTO musical_genres (name) VALUES ('Cortina');
             UPDATE tracks SET musical_genre_id = (
                 SELECT id FROM musical_genres WHERE name = 'Cortina'
             ) WHERE id = 2;
             COMMIT;",
        ).unwrap();
        let former_artist: String = legacy.query_row(
            "SELECT o.name FROM tracks t JOIN orchestras o ON o.id = t.primary_orchestra_id WHERE t.id = 1",
            [],
            |row| row.get(0),
        ).unwrap();
        drop(legacy);

        let (catalog, mut settings) = open(&path).unwrap();
        let cortina = catalog.tracks.iter().find(|track| track.id == 1).unwrap();
        assert!(cortina.is_cortina);
        assert_eq!(cortina.track_type, "Tango");
        assert_eq!(cortina.genre, None);
        assert_eq!(cortina.credit(), former_artist);
        assert!(cortina.orchestras.is_empty());
        let legacy_cortina = catalog.tracks.iter().find(|track| track.id == 2).unwrap();
        assert!(legacy_cortina.is_cortina);
        assert_eq!(legacy_cortina.track_type, "Other");
        assert!(!settings
            .db
            .prepare("PRAGMA foreign_key_check")
            .unwrap()
            .exists([])
            .unwrap());
        assert_eq!(settings.music_directory(), None);
        assert_eq!(settings.audio_output(PlaybackMode::Preview), None);
        assert_eq!(settings.audio_output(PlaybackMode::Broadcast), None);
        settings
            .set_music_directory(directory.path().join("Son"))
            .unwrap();
        let music = directory.path().join("Bibliothèque musicale");
        settings.set_music_directory(music.clone()).unwrap();
        settings
            .set_audio_output(PlaybackMode::Preview, Some("host:casque".into()))
            .unwrap();
        settings
            .set_audio_output(PlaybackMode::Broadcast, Some("host:sono".into()))
            .unwrap();
        settings
            .db
            .execute_batch(
                "INSERT INTO musical_types (name) VALUES ('Cortina');
             UPDATE builtin_tracks SET genre = 'Soul',
                musical_type_id = (SELECT id FROM musical_types WHERE name = 'Cortina')
             WHERE id = 1;",
            )
            .unwrap();
        drop(settings);

        let (reopened, mut settings) = open(&path).unwrap();
        let cortina = reopened.tracks.iter().find(|track| track.id == 1).unwrap();
        assert!(cortina.is_cortina);
        assert_eq!(cortina.track_type, "Cortina");
        assert_eq!(cortina.genre.as_deref(), Some("Soul"));
        assert!(settings
            .db
            .prepare("SELECT 1 FROM musical_types WHERE name = 'Cortina' AND NOT is_builtin")
            .unwrap()
            .exists([])
            .unwrap());
        assert_eq!(settings.music_directory(), Some(music.as_path()));
        assert_eq!(catalog.tracks.len(), reopened.tracks.len());
        assert_eq!(
            settings.audio_output(PlaybackMode::Preview),
            Some("host:casque")
        );
        assert_eq!(
            settings.audio_output(PlaybackMode::Broadcast),
            Some("host:sono")
        );
        settings
            .set_audio_output(PlaybackMode::Preview, None)
            .unwrap();
        drop(settings);

        let (_, settings) = open(&path).unwrap();
        assert_eq!(settings.audio_output(PlaybackMode::Preview), None);
        assert_eq!(
            settings.audio_output(PlaybackMode::Broadcast),
            Some("host:sono")
        );
    }
}
