use crate::{
    catalog::{self, Settings},
    i18n::Language,
    library::{named_id, update_orchestra_link, UNKNOWN_ORCHESTRA},
    library_repair::{self, Fingerprint},
    music_ui::INFO_ICON,
    track_audio_ui::{self, PlaybackForm},
    track_color::{self, TrackColor},
    ui::{self, App},
};
use rune::{col, row, text, Cx, El, FileDialogOptions, Icon, ScrollSpec, TextEdit, Tx};
use crate::appearance::{Button, IconButton, Role};
use rune_kit::{
    ButtonVariant, Dialog, Divider, Kit, ScrollBar, ScrollBarStyle,
    SelectAppearance, Switch, TextArea, TextInput,
};
use rusqlite::{params, Connection, TransactionBehavior};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

pub(crate) mod bulk;
mod database;
pub(crate) mod lyrics;
pub(crate) mod eq_diagnostic;
pub(crate) mod restore;

const ORCHESTRA_SELECT: &str = "music-track-orchestra";
const TYPE_SELECT: &str = "music-track-type";
const SINGER_SELECT: &str = "music-track-singers";
const TAG_SELECT: &str = "music-track-tags";
const DIALOG_WIDTH: f32 = 760.0;
const NAV_WIDTH: f32 = 212.0;
const FIELDS_HEIGHT: f32 = 500.0;
const FIELDS_PADDING: f32 = 12.0;
const WIDE_MENU_WIDTH: f32 = DIALOG_WIDTH - 2.0 * FIELDS_PADDING;
const PREVIOUS_TRACK_ICON: Icon = Icon::svg(
    "edit-previous-track",
    r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M19 12H5m7-7-7 7 7 7"/></svg>"#,
);
const NEXT_TRACK_ICON: Icon = Icon::svg(
    "edit-next-track",
    r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M5 12h14m-7-7 7 7-7 7"/></svg>"#,
);
pub(crate) const RESTORATION_ICON: rune::Icon = rune::Icon::svg(
    "track-sound-restoration",
    r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="m3.3 18.2 11-11 3.5 3.5-11 11zM11.5 10l3.5 3.5M19 2v5m-2.5-2.5h5M7 3v4M5 5h4m10 11v4m-2-2h4"/></svg>"#,
);

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum SettingsTab {
    #[default]
    Information,
    Lyrics,
    Database,
    Playback,
    Versions,
    Restoration,
}

impl SettingsTab {
    fn scroll_key(self) -> &'static str {
        match self {
            Self::Information => "music-track-form-scroll",
            Self::Lyrics => "music-track-lyrics-scroll",
            Self::Database => "music-track-database-scroll",
            Self::Playback => "music-track-playback-scroll",
            Self::Versions => "music-track-versions-scroll",
            Self::Restoration => restore::SCROLL_KEY,
        }
    }

    fn label(self, lang: Language) -> &'static str {
        match self {
            Self::Information => lang.tr("Information", "Informations", "Información"),
            Self::Lyrics => lang.tr("Lyrics and karaoke", "Paroles et karaoké", "Letra y karaoke"),
            Self::Database => lang.tr("Database", "Base de données", "Base de datos"),
            Self::Playback => lang.tr("Playback", "Lecture", "Reproducción"),
            Self::Versions => lang.tr("Audio versions", "Versions des morceaux", "Versiones de audio"),
            Self::Restoration => lang.tr("Sound enhancement","Amélioration du son","Mejora del sonido"),
        }
    }
}

pub(crate) fn tour_labels(lang: Language) -> [&'static str; 2] {
    [SettingsTab::Restoration.label(lang), SettingsTab::Lyrics.label(lang)]
}

fn settings_panel(
    app: &App,
    kit: &Kit,
    active: SettingsTab,
    single: bool,
    compact: bool,
    content: El,
    select: impl Fn(&mut App, SettingsTab) + Copy + 'static,
) -> El {
    let lang = app.language();
    let width = if compact {
        ui::COMPACT_SECTION_WIDTH
    } else if single {
        NAV_WIDTH
    } else {
        ui::SECTION_WIDTH
    };
    let list = ui::section_list("track-settings-tabs", settings_label(lang), width)
        .tab_always(true)
        .children([
            (SettingsTab::Information, "track-tab-information"),
            (SettingsTab::Database, "track-tab-database"),
            (SettingsTab::Playback, "track-tab-playback"),
            (SettingsTab::Versions, "track-tab-versions"),
            (SettingsTab::Restoration, "track-tab-restoration"),
            (SettingsTab::Lyrics, "track-tab-lyrics"),
        ]
        .into_iter()
        .filter(|(tab, _)| {
            match tab {
                SettingsTab::Lyrics => single && app.music.track_form.as_ref().is_some_and(TrackForm::has_lyrics_tab),
                SettingsTab::Versions => single && app.music.track_form.as_ref().is_some_and(|f| f.has_versions),
                SettingsTab::Information | SettingsTab::Playback => true,
                _ => single,
            }
        })
        .map(|(tab, key)| {
            let selected = active == tab;
            let icon = match tab {
                SettingsTab::Information => &INFO_ICON,
                SettingsTab::Lyrics => &lyrics::ICON,
                SettingsTab::Database => &database::ICON,
                SettingsTab::Playback => &track_audio_ui::EQUALIZER_ICON,
                SettingsTab::Versions => &VERSIONS_ICON,
                SettingsTab::Restoration => &RESTORATION_ICON,
            };
            let label = tab.label(lang);
            let on_press = move |app: &mut App| {
                app.open_select = None;
                select(app, tab);
            };
            ui::section_button(kit, label, icon, selected, compact, on_press).key(key)
        }));
    ui::section_layout(
        app, kit, FIELDS_HEIGHT, width, "track-navigation-scroll", list,
        content.grow(1.0).min_h(0.0).shrink(),
    )
}

#[derive(Default)]
pub(crate) struct Names {
    available: Vec<String>,
    selected: Vec<String>,
    draft: Option<TextEdit>,
}

impl Names {
    fn retain_singer_names(&mut self) {
        self.available.retain(|name| !catalog::instrumental_label(name));
        self.selected.retain(|name| !catalog::instrumental_label(name));
    }

    fn has_singer_names(&self) -> bool {
        self.selected
            .iter()
            .map(String::as_str)
            .chain(self.draft.as_ref().and_then(optional))
            .any(|name| !catalog::instrumental_label(name))
    }

    pub(crate) fn has_changes(&self, original: &[String]) -> bool {
        self.selected.len() != original.len()
            || self.selected.iter().any(|name| !original.contains(name))
            || self.draft.as_ref().and_then(optional).is_some()
    }

    fn read(
        db: &Connection,
        id: i64,
        table: &str,
        links: &str,
        key: &str,
    ) -> rusqlite::Result<Self> {
        let selected = db
            .prepare(&format!(
                "SELECT n.name FROM {links} l JOIN {table} n ON n.id = l.{key}
                 WHERE l.track_id = ?1 ORDER BY n.name COLLATE NOCASE, n.id"
            ))?
            .query_map([id], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        Self::new(db, table, selected)
    }

    pub(crate) fn new(
        db: &Connection,
        table: &str,
        selected: Vec<String>,
    ) -> rusqlite::Result<Self> {
        Ok(Self {
            available: read_names(db, table)?,
            selected,
            draft: None,
        })
    }

    fn choices(&self) -> Vec<String> {
        self.available
            .iter()
            .filter(|name| {
                !self
                    .selected
                    .iter()
                    .any(|selected| same_name(selected, name))
            })
            .cloned()
            .collect()
    }

    fn add(&mut self, name: String) {
        if !self
            .selected
            .iter()
            .any(|selected| same_name(selected, &name))
        {
            self.selected.push(name);
        }
    }

    fn finish_draft(&mut self) {
        if let Some(name) = self.draft.take().as_ref().and_then(optional) {
            self.add(name.to_owned());
        }
    }

    pub(crate) fn write(
        &self,
        db: &Connection,
        id: i64,
        table: &str,
        links: &str,
        owner: &str,
        key: &str,
    ) -> rusqlite::Result<()> {
        db.prepare_cached(&format!("DELETE FROM {links} WHERE {owner} = ?1"))?
            .execute([id])?;
        self.add_links(db, id, table, links, owner, key)
    }

    fn add_links(
        &self,
        db: &Connection,
        id: i64,
        table: &str,
        links: &str,
        owner: &str,
        key: &str,
    ) -> rusqlite::Result<()> {
        let mut insert = db.prepare_cached(&format!(
            "INSERT INTO {links} ({owner}, {key}) VALUES (?1, ?2) ON CONFLICT DO NOTHING"
        ))?;
        let names = self.selected.iter().map(|name| name.trim());
        for name in names.chain(self.draft.as_ref().and_then(optional)) {
            if table == "singers" && catalog::instrumental_label(name) {
                continue;
            }
            insert.execute([id, named_id(db, table, name)?])?;
        }
        Ok(())
    }
}

fn read_names(db: &Connection, table: &str) -> rusqlite::Result<Vec<String>> {
    Ok(crate::reference_data::choices(db, table, None)?
        .into_iter()
        .map(|(_, name)| name)
        .collect())
}

pub(crate) struct TrackForm {
    id: i64,
    has_versions: bool,
    sequence: Option<TrackSequence>,
    file_path: Option<PathBuf>,
    replacement: Option<PathBuf>,
    title: TextEdit,
    artist: TextEdit,
    is_cortina: bool,
    date: TextEdit,
    track_type: String,
    types: Vec<String>,
    type_draft: Option<TextEdit>,
    genre: TextEdit,
    comments: TextEdit,
    orchestra: Option<usize>,
    orchestras: Vec<(Option<i64>, String)>,
    orchestra_drafts: std::ops::Range<usize>,
    orchestra_draft: Option<TextEdit>,
    singers: Names,
    instrumental: bool,
    tags: Names,
    bpm: TextEdit,
    original_bpm: Option<f64>,
    rating: Option<u8>,
    popularity: Option<u8>,
    pub(crate) sound_quality: Option<u8>,
    color: Option<TrackColor>,
    original_color: Option<TrackColor>,
    original: Option<TrackInformation>,
    tab: SettingsTab,
    lyrics: lyrics::State,
    database_selection: Option<i64>,
    database_dialog: bool,
    restoration: restore::State,
    eq_diagnostic: eq_diagnostic::State,
    pub(crate) playback: PlaybackForm,
    error: Option<String>,
    pending_exit: Option<TrackExit>,
}

#[derive(Clone, Copy)]
enum TrackExit {
    Close,
    SaveSettings(Option<usize>),
    RestorationSettings,
}

#[derive(Clone, Copy)]
pub(crate) enum TrackList {
    Playlist { playlist: i64, entry: i64 },
    Tanda { tanda: i64, row: usize },
    TandaDraft { row: usize },
}

struct TrackSequence {
    tracks: Vec<i64>,
    position: usize,
}

impl TrackSequence {
    fn read(app: &App, id: i64, list: TrackList) -> Option<Self> {
        let (catalog, _) = app.catalog.as_ref().ok()?;
        let (tracks, row) = match list {
            TrackList::Playlist { playlist, entry } => {
                app.music.playlist_track_order(playlist, entry)?
            }
            TrackList::Tanda { tanda, row } => {
                (crate::tandas::track_order(app, Some(tanda))?.to_vec(), row)
            }
            TrackList::TandaDraft { row } => (crate::tandas::track_order(app, None)?.to_vec(), row),
        };
        if tracks.get(row) != Some(&id) {
            return None;
        }
        let editable: HashSet<_> = catalog
            .music_tracks
            .iter()
            .filter(|track| track.is_local)
            .map(|track| track.id)
            .collect();
        let position = tracks[..row].iter().filter(|id| editable.contains(id)).count();
        let tracks: Vec<_> = tracks.into_iter().filter(|id| editable.contains(id)).collect();
        (tracks.get(position) == Some(&id)).then_some(Self { tracks, position })
    }
}

#[derive(PartialEq)]
struct TrackInformation {
    text: [String; 6],
    track_type: String,
    orchestra: Option<String>,
    singers: Vec<String>,
    instrumental: bool,
    tags: Vec<String>,
    is_cortina: bool,
    rating: Option<u8>,
    popularity: Option<u8>,
    sound_quality: Option<u8>,
    color: Option<TrackColor>,
}

impl TrackForm {
    fn read(settings: &Settings, id: i64) -> rusqlite::Result<Self> {
        let db = &settings.db;
        let playback = PlaybackForm::read(settings, id)?;
        let (mut form, orchestra_id) = db.query_row(
            "SELECT t.title, t.date, ty.name, o.id, t.bpm, t.rating, t.artist, t.is_cortina,
                    t.genre, t.comments, t.file_path, t.display_color,t.restored_file_path,t.prefer_restored,t.original_restored,
                    t.instrumental, n.quality,
                    (SELECT CAST(value AS INTEGER) FROM settings WHERE key='ball.pop.' || t.id)
             FROM tracks t JOIN musical_types ty ON ty.id = t.musical_type_id
             LEFT JOIN version_notes n ON n.path = t.file_path
             LEFT JOIN orchestras o ON o.id = t.primary_orchestra_id
                AND trim(o.name) != ?2 COLLATE NOCASE
             WHERE t.id = ?1 AND t.is_local = 1",
            params![id, UNKNOWN_ORCHESTRA],
            |row| {
                let title: Option<String> = row.get(0)?;
                let date: Option<String> = row.get(1)?;
                let bpm: Option<f64> = row.get(4)?;
                let is_cortina = row.get(7)?;
                let color = TrackColor::from_id(
                    row.get::<_, Option<String>>(11)?.as_deref(),
                );
                 let form = Self {
                     id,
                     has_versions: false,
                     sequence: None,
                    file_path: row.get::<_, Option<String>>(10)?
                        .filter(|path| !path.trim().is_empty())
                        .map(PathBuf::from),
                    replacement: None,
                    title: TextEdit::new(&title.unwrap_or_default()),
                    artist: TextEdit::new(&row.get::<_, Option<String>>(6)?.unwrap_or_default()),
                    is_cortina,
                    date: TextEdit::new(&date.unwrap_or_default()),
                    track_type: row.get(2)?,
                    types: Vec::new(),
                    type_draft: None,
                    genre: TextEdit::new(&row.get::<_, Option<String>>(8)?.unwrap_or_default()),
                    comments: TextEdit::new(&row.get::<_, Option<String>>(9)?.unwrap_or_default()),
                    orchestra: None,
                    orchestras: Vec::new(),
                    orchestra_drafts: 0..0,
                    orchestra_draft: None,
                     singers: Names::default(),
                    instrumental: row.get(15)?,
                    tags: Names::default(),
                    bpm: TextEdit::new(&bpm.map(ui::format_bpm).unwrap_or_default()),
                    original_bpm: bpm,
                    rating: row.get(5)?,
                    popularity: row.get(17)?,
                    sound_quality: row.get(16)?,
                    color,
                    original_color: color,
                    original: None,
                    tab: SettingsTab::default(),
                    lyrics: lyrics::State::default(),
                    database_selection: None,
                    database_dialog: false,
                    restoration: restore::State::read(row)?,
                    eq_diagnostic: eq_diagnostic::State::default(),
                     playback,
                     error: None,
                    pending_exit: None,
                };
                Ok((form, row.get::<_, Option<i64>>(3)?))
            },
        )?;
        form.orchestra_drafts = crate::reference_data::orchestra_draft_range(db, None)?;
        form.orchestras = crate::reference_data::choices(db, "orchestras", Some(UNKNOWN_ORCHESTRA))?
            .into_iter()
            .map(|(id, name)| (Some(id), name))
            .collect();
        if !form.is_cortina && orchestra_id.is_some() {
            form.orchestra = form
                .orchestras
                .iter()
                .position(|(id, _)| *id == orchestra_id);
        }
        form.types = read_names(db, "musical_types")?;
        form.singers = Names::read(db, id, "singers", "track_singers", "singer_id")?;
        form.singers.retain_singer_names();
        form.tags = Names::read(db, id, "tags", "track_tags", "tag_id")?;
        form.original = Some(form.information());
        Ok(form)
    }

    fn information(&self) -> TrackInformation {
        TrackInformation {
            text: [&self.title, &self.artist, &self.date, &self.genre, &self.comments, &self.bpm]
                .map(|edit| edit.text.clone()),
            track_type: self.track_type.clone(),
            orchestra: self.orchestra.map(|index| self.orchestras[index].1.clone()),
            singers: self.singers.selected.clone(),
            instrumental: self.instrumental,
            tags: self.tags.selected.clone(),
            is_cortina: self.is_cortina,
            rating: self.rating,
            popularity: self.popularity,
            sound_quality: self.sound_quality,
            color: self.color,
        }
    }

    fn is_instrumental(&self) -> bool {
        self.instrumental
    }

    fn has_lyrics_tab(&self) -> bool {
        !self.is_instrumental()
    }

    fn information_changed(&self) -> bool {
        self.original.as_ref() != Some(&self.information())
            || self.replacement.is_some()
            || [&self.type_draft, &self.orchestra_draft, &self.singers.draft, &self.tags.draft]
                .into_iter().any(|draft| draft.as_ref().and_then(optional).is_some())
    }

    fn finish_type_draft(&mut self) {
        let draft = self.type_draft.take();
        let Some(name) = draft.as_ref().and_then(optional) else {
            return;
        };
        if let Some(existing) = self.types.iter().find(|existing| same_name(existing, name)) {
            self.track_type.clone_from(existing);
        } else {
            self.types.push(name.to_owned());
            self.types.sort_by_cached_key(|name| crate::reference_data::type_order(name));
            self.track_type = name.to_owned();
        }
    }

    fn finish_orchestra_draft(&mut self) {
        let draft = self.orchestra_draft.take();
        let Some(name) = draft.as_ref().and_then(optional) else {
            return;
        };
        self.orchestra = if same_name(UNKNOWN_ORCHESTRA, name) {
            None
        } else if let Some(index) = self
            .orchestras
            .iter()
            .position(|(_, existing)| same_name(existing, name))
        {
            Some(index)
        } else {
            let key = name.to_ascii_lowercase();
            let index = self.orchestra_drafts.start
                + self.orchestras[self.orchestra_drafts.clone()]
                    .partition_point(|(_, existing)| existing.to_ascii_lowercase() < key);
            self.orchestras.insert(index, (None, name.to_owned()));
            self.orchestra_drafts.end += 1;
            Some(index)
        };
    }

    fn write(&self, db: &Connection, bpm: Option<f64>) -> rusqlite::Result<()> {
        // The catalog requires a primary link; reuse its placeholder for uncredited tracks.
        let primary = match self
            .orchestra
            .filter(|_| !self.is_cortina)
            .map(|i| &self.orchestras[i])
        {
            Some((Some(id), _)) => *id,
            Some((None, name)) => named_id(db, "orchestras", name)?,
            None => named_id(db, "orchestras", UNKNOWN_ORCHESTRA)?,
        };
        let track_type = named_id(db, "musical_types", self.track_type.trim())?;
        let id = self.id;
        let previous_primary: i64 = db.query_row(
            "SELECT primary_orchestra_id FROM tracks WHERE id = ?1",
            [id],
            |row| row.get(0),
        )?;
        db.execute("INSERT OR IGNORE INTO manual_classification
            SELECT id FROM tracks WHERE id=?1 AND is_cortina != ?2", params![id,self.is_cortina])?;
        if db.execute(
            "UPDATE tracks SET title = ?2, date = ?3, musical_type_id = ?4,
                primary_orchestra_id = ?5, bpm = ?6, rating = ?7, artist = ?8, is_cortina = ?9,
                 genre = ?10, comments = ?11,
                   display_color = CASE WHEN ?12 THEN ?13 ELSE display_color END,
                   instrumental = ?14
             WHERE id = ?1 AND is_local = 1",
            params![
                id,
                optional(&self.title),
                optional(&self.date),
                track_type,
                primary,
                bpm,
                self.rating,
                optional(&self.artist),
                self.is_cortina,
                optional(&self.genre),
                optional(&self.comments),
                self.color != self.original_color,
                 self.color.map(|color| color.id),
                self.instrumental,
            ],
        )? == 0
        {
            return Err(rusqlite::Error::QueryReturnedNoRows);
        }
        update_orchestra_link(db, id, previous_primary, primary)?;
        if self.is_instrumental() {
            db.execute("DELETE FROM track_singers WHERE track_id = ?1", [id])?;
        } else {
            self.singers
                .write(db, id, "singers", "track_singers", "track_id", "singer_id")?;
        }
        self.tags
            .write(db, id, "tags", "track_tags", "track_id", "tag_id")?;
        Ok(())
    }
}

pub(crate) fn voice_field(
    app: &App,
    key: &'static str,
    instrumental: Option<bool>,
    disabled: bool,
    choose: impl Fn(&mut App, bool) + Clone + 'static,
    layers: &mut Vec<El>,
) -> El {
    let lang = app.language();
    let kit = &app.dialog_kit();
    let label = lang.tr("Voice", "Voix", "Voz");
    let placeholder = if disabled {
        lang.tr("Select tracks", "Sélectionner des morceaux", "Seleccionar temas")
    } else {
        lang.tr("Mixed values", "Valeurs différentes", "Valores distintos")
    };
    col()
        .grow(1.0)
        .min_w(0.0)
        .gap(4.0)
        .child(ui::copy(label, kit))
        .child(
            ui::select(
                app,
                key,
                label,
                [true, false]
                    .map(|value| catalog::voice_label(lang, value).to_owned())
                    .into(),
                instrumental.map(|value| usize::from(!value)),
                placeholder,
                move |app, index| choose(app, index == 0),
            )
            .appearance(SelectAppearance::Field)
            .fill()
            .disabled(disabled)
            .build(kit, layers),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Env, Runtime};

    #[test]
    fn saves_and_moves_through_playlist_occurrences_and_tanda_tracks() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("music.sqlite");
        crate::catalog::seed_user_tracks(&path, &[1, 2]).unwrap();
        let (_, mut settings) = catalog::open(&path).unwrap();
        settings.set_language(Language::French).unwrap();
        settings.db.execute_batch(
            "BEGIN;
             UPDATE tracks SET is_local = 1, is_cortina = 0, date = '1945'
             WHERE id IN (1, 2);
             INSERT INTO playlists (id, name) VALUES (21, 'Navigation');
             INSERT INTO playlist_tracks (playlist_id, position, track_id)
             VALUES (21, 1, 1), (21, 2, 2), (21, 3, 1);
             INSERT INTO tandas (id, title, primary_orchestra_id, musical_type_id)
             VALUES (10, 'Navigation tanda', 1, 1);
             INSERT INTO tanda_tracks (tanda_id, position, track_id)
             VALUES (10, 1, 2), (10, 2, 3), (10, 3, 1);
             COMMIT;",
        ).unwrap();
        let library = catalog::read(&settings.db).unwrap();
        let mut rt = rune::App::new(ui::spec())
            .init(move || App::new(Ok((library, settings))))
            .headless_runtime((640.0, 620.0), Env::default());
        let click = |rt: &mut Runtime<App>, key| {
            let (x, y) = rt.find(key).unwrap_or_else(|| panic!("Missing control: {key}"));
            rt.pointer_move(x, y);
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.3);
        };
        let track_id = |rt: &Runtime<App>| rt.state.music.track_form.as_ref().unwrap().id;
        let previous = "music-track-previous";
        let next = "music-track-next";

        rt.frame(0.3);
        click(&mut rt, "t-music");
        click(&mut rt, "music-playlist-root-21/select-playlist");
        crate::music_ui::right_click_track(&mut rt, "music-track-actions-0-trigger");
        click(&mut rt, "music-menu-edit-track");
        assert_eq!(track_id(&rt), 1);
        let elements = rt.elements();
        let rect = |key| {
            elements.iter().find(|el| el.key.as_deref() == Some(key)).unwrap().rect
        };
        let [left, _, left_width, _] = rect(previous);
        let [right, _, right_width, _] = rect(next);
        let [cancel, _, _, _] = rect("music-track-cancel");
        let [save, _, save_width, _] = rect("music-track-save");
        assert!(left + left_width < cancel && save + save_width < right);
        assert!((cancel + save + save_width - left - right - right_width).abs() < 1.0);
        click(&mut rt, previous);
        assert_eq!(track_id(&rt), 1);

        rt.update(|app, _| {
            let form = app.music.track_form.as_mut().unwrap();
            form.title = TextEdit::new("Titre enregistré");
            form.date = TextEdit::new("1945-02-30");
        });
        click(&mut rt, next);
        assert_eq!(track_id(&rt), 1);
        assert!(rt.state.music.track_form.as_ref().unwrap().error.is_some());
        rt.update(|app, _| {
            app.music.track_form.as_mut().unwrap().date = TextEdit::new("1945-02");
        });
        click(&mut rt, next);
        assert_eq!(track_id(&rt), 2);
        click(&mut rt, next);
        assert_eq!(track_id(&rt), 1);
        assert_eq!(rt.state.music.track_form.as_ref().unwrap().title.text, "Titre enregistré");
        click(&mut rt, next);
        assert_eq!(track_id(&rt), 1);
        click(&mut rt, previous);
        assert_eq!(track_id(&rt), 2);
        click(&mut rt, "music-track-cancel");
        assert!(rt.state.music.track_form.is_none());

        click(&mut rt, "t-tandas");
        crate::music_ui::right_click_track(&mut rt, "tanda-track-actions-10-0-trigger");
        click(&mut rt, "music-menu-edit-track");
        assert_eq!(track_id(&rt), 2);
        click(&mut rt, next);
        assert_eq!(track_id(&rt), 1);
        rt.key(rune::KeyEvent { key: rune::Key::Enter, mods: Default::default() });
        rt.frame(0.3);
        assert!(rt.state.music.track_form.is_none());
    }

    #[test]
    fn saves_instrumental_and_uncredited_vocal_tracks_from_the_form() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("music.sqlite");
        crate::catalog::seed_user_tracks(&path, &[1]).unwrap();
        let (_, settings) = catalog::open(&path).unwrap();
        settings.db.execute_batch(
            "UPDATE tracks SET is_local = 1 WHERE id = 1;
             INSERT INTO singers (name) VALUES ('Voice form test singer');
             INSERT INTO track_singers (track_id, singer_id) VALUES (1, last_insert_rowid());",
        ).unwrap();
        let library = catalog::read(&settings.db).unwrap();
        let mut rt = rune::App::new(ui::spec())
            .init(move || App::new(Ok((library, settings))))
            .headless_runtime((1100.0, 900.0), Env::default());
        let click = |rt: &mut Runtime<App>, key| {
            let (x, y) = rt.find(key).unwrap_or_else(|| panic!("Missing control: {key}"));
            rt.pointer_move(x, y);
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.3);
        };

        rt.frame(0.3);
        crate::music_ui::right_click_track(&mut rt, "music-track-actions-0-trigger");
        click(&mut rt, "music-menu-edit-track");
        assert!(rt.find("music-track-singers-trigger").is_some());
        let rect = |key| rt.elements().into_iter()
            .find(|el| el.key.as_deref() == Some(key)).unwrap().rect;
        let orchestra = rect("music-track-orchestra-trigger");
        let voice = rect("music-track-voice-trigger");
        assert!(voice[1] >= orchestra[1] + orchestra[3]);
        assert!((voice[0] - orchestra[0]).abs() < 1.0);
        let add = rect("music-track-orchestra-create");
        assert!((voice[0] + voice[2] - add[0] - add[2]).abs() < 1.0);
        let singers = rect("music-track-singers-trigger");
        assert!(singers[1] >= voice[1] + voice[3]);
        assert!(rect("music-track-bpm")[1] >= singers[1] + singers[3]);
        click(&mut rt, "music-track-voice-trigger");
        click(&mut rt, "option0");
        assert!(rt.find("music-track-singers-trigger").is_none());
        click(&mut rt, "music-track-title");
        rt.key(rune::KeyEvent { key: rune::Key::Enter, mods: Default::default() });
        rt.frame(0.3);
        assert!(rt.state.music.track_form.is_none());
        let (library, _) = rt.state.catalog.as_ref().unwrap();
        assert!(library.find_track(1).unwrap().is_instrumental());

        crate::music_ui::right_click_track(&mut rt, "music-track-actions-0-trigger");
        click(&mut rt, "music-menu-edit-track");
        click(&mut rt, "music-track-voice-trigger");
        click(&mut rt, "option1");
        assert!(rt.find("music-track-singers-trigger").is_some());
        click(&mut rt, "music-track-save");
        let (library, _) = catalog::open(&path).unwrap();
        let track = library.find_track(1).unwrap();
        assert!(track.singers.is_empty());
        assert!(!track.is_instrumental());
        assert!(!track.matches_search(&catalog::search_words("instrumental")));
    }
}

pub(crate) fn tags_field(
    app: &App,
    kit: &Kit,
    key: &'static str,
    remove_key: &'static str,
    names: &Names,
    edit: fn(&mut App) -> Option<&mut Names>,
    layers: &mut Vec<El>,
) -> El {
    let lang = app.language();
    names_field(
        app,
        kit,
        key,
        lang.tr("Tags", "Tags", "Etiquetas"),
        lang.tr(
            "Create new tag",
            "Créer un nouveau tag",
            "Crear una nueva etiqueta",
        ),
        names,
        Some(remove_key),
        edit,
        layers,
    )
}

fn names_field(
    app: &App,
    kit: &Kit,
    key: &'static str,
    label: &str,
    new_choice: &str,
    names: &Names,
    remove_tag_key: Option<&'static str>,
    edit: fn(&mut App) -> Option<&mut Names>,
    layers: &mut Vec<El>,
) -> El {
    let lang = app.language();
    let choices = names.choices();
    let choose = lang.tr(
        "Choose existing",
        "Choisir dans la liste",
        "Elegir de la lista",
    );
    let options = std::iter::once(new_choice.into())
        .chain(choices.iter().cloned())
        .collect();
    let compact = key != SINGER_SELECT && key != TAG_SELECT;
    col()
        .gap(4.0)
        .child(text(label).font(kit.ty.ui_medium).color(kit.c.text_base))
        .children((!names.selected.is_empty()).then(|| {
            if let Some(remove_key) = remove_tag_key {
                let remove = lang.tr("Remove a tag", "Retirer un tag", "Quitar una etiqueta");
                let select = ui::select(
                    app,
                    remove_key,
                    remove,
                    names.selected.clone(),
                    None,
                    remove,
                    move |s, index| {
                        if let Some(names) = edit(s) {
                            names.selected.remove(index);
                        }
                    },
                );
                return row()
                    .key(format!("{key}-selected"))
                    .gap(8.0)
                    .items_center()
                    .child(
                        ui::copy(names.selected.join(", "), kit)
                            .wrap_anywhere()
                            .w(0.0)
                            .grow(1.0)
                            .min_w(0.0),
                    )
                    .child(select.build(kit, layers))
                    .into();
            }

            let remove = lang.tr("Remove", "Retirer", "Quitar");
            let selected = col()
                .gap(4.0)
                .children(names.selected.iter().enumerate().map(|(index, name)| {
                    row()
                        .gap(8.0)
                        .items_center()
                        .child(ui::copy(name, kit).grow(1.0).min_w(0.0))
                        .child(
                            Button::new(remove)
                                .variant(ButtonVariant::Outline)
                                .on_press(move |s: &mut App| {
                                    if let Some(names) = edit(s) {
                                        names.selected.remove(index);
                                    }
                                })
                                .build(kit)
                                .no_press_on_return()
                                .key(format!("{key}-remove-{index}")),
                        )
                }));
            if compact {
                kit.scroll_bar(
                    selected
                        .key(format!("{key}-selected"))
                        .max_h(56.0)
                        .scroll(ScrollSpec::default()),
                )
            } else {
                selected
            }
        }))
        .children(names.draft.as_ref().map(|draft| {
            let finish = move |s: &mut App| {
                if let Some(names) = edit(s) {
                    names.finish_draft();
                }
            };
            name_draft(
                app,
                kit,
                key,
                new_choice,
                draft,
                move |s| edit(s).and_then(|names| names.draft.as_mut()),
                finish,
            )
        }))
        .child({
            let add = move |s: &mut App, index: usize| {
                if let Some(names) = edit(s) {
                    if let Some(index) = index.checked_sub(1) {
                        names.add(choices[index].clone());
                    } else {
                        names.draft.get_or_insert_with(TextEdit::default);
                    }
                }
            };
            let select = if remove_tag_key.is_none() {
                ui::search_select(
                    app,
                    key,
                    label,
                    options,
                    None,
                    lang.tr(
                        "Search singers",
                        "Rechercher un chanteur",
                        "Buscar un cantante",
                    ),
                    add,
                )
                .fill()
                .menu_width(WIDE_MENU_WIDTH)
                .build(kit, layers)
            } else {
                ui::select(app, key, label, options, None, choose, add)
                    .appearance(SelectAppearance::Field)
                    .fill()
                    .build(kit, layers)
            };
            if compact {
                select
            } else {
                name_choice(
                    app,
                    kit,
                    key,
                    new_choice,
                    select,
                    names.draft.is_some(),
                    move |s| {
                        if let Some(names) = edit(s) {
                            names.draft.get_or_insert_with(TextEdit::default);
                        }
                    },
                )
            }
        })
        .into()
}

fn name_choice(
    app: &App,
    kit: &Kit,
    key: &str,
    label: &str,
    select: El,
    creating: bool,
    start: impl Fn(&mut App) + Clone + 'static,
) -> El {
    row()
        .center_y()
        .gap(8.0)
        .child(col().w(0.0).grow(1.0).min_w(0.0).child(select))
        .child(
            ui::action(app.language().tr("Add", "Ajouter", "Añadir"))
                .help(label)
                .disabled(creating)
                .on_press(move |s: &mut App| {
                    s.open_select = None;
                    start(s);
                })
                .build(kit)
                .key(format!("{key}-create")),
        )
}

fn name_draft(
    app: &App,
    kit: &Kit,
    key: &str,
    label: &str,
    draft: &TextEdit,
    edit: impl Fn(&mut App) -> Option<&mut TextEdit> + 'static,
    finish: impl Fn(&mut App) + Clone + 'static,
) -> El {
    let input = name_input(app, kit, key, label, draft, edit, finish.clone());
    row()
        .center_y()
        .gap(8.0)
        .child(col().w(0.0).grow(1.0).min_w(0.0).child(input))
        .child(
            ui::action(app.language().tr("Add", "Ajouter", "Añadir"))
                .disabled(optional(draft).is_none())
                .on_press(finish)
                .build(kit)
                .key(format!("{key}-add")),
        )
}

fn name_input(
    app: &App,
    kit: &Kit,
    key: &str,
    label: &str,
    draft: &TextEdit,
    edit: impl Fn(&mut App) -> Option<&mut TextEdit> + 'static,
    finish: impl Fn(&mut App) + Clone + 'static,
) -> El {
    let hint = app
        .language()
        .tr("Enter a name", "Saisissez un nom", "Introduce un nombre");
    TextInput::new(draft)
        .label(label)
        .placeholder(hint)
        .width(None)
        .on_edit(move |s: &mut App| edit(s).unwrap())
        .on_submit(move |s: &mut App, _| finish(s))
        .build(&app.field_kit(kit, Role::Form))
        .key(format!("{key}-new"))
}

fn same_name(left: &str, right: &str) -> bool {
    left.trim().eq_ignore_ascii_case(right.trim())
}

fn optional(edit: &TextEdit) -> Option<&str> {
    let text = edit.text.trim();
    (!text.is_empty()).then_some(text)
}

pub(crate) fn label(lang: Language) -> &'static str {
    lang.tr(
        "Edit track information",
        "Modifier les informations de la piste",
        "Editar información del tema",
    )
}

pub(crate) fn settings_label(lang: Language) -> &'static str {
    lang.tr("Track settings", "Réglages de la piste", "Ajustes de la pista")
}

pub(crate) fn close(app: &mut App) {
    crate::versions::panel::close(app);
    app.open_select = None;
    if let (Some(form), Ok((_, settings))) = (app.music.track_form.take(), &app.catalog) {
        app.audio.set_preview_track_draft(settings, form.id, None, None);
    }
}

pub(crate) fn update_preview_audio(app: &mut App) {
    if let (Some(form), Ok((_, settings))) = (&app.music.track_form, &app.catalog) {
        app.audio.set_preview_track_draft(
            settings,
            form.id,
            form.playback.changed_eq_gains(),
            form.playback.changed_speed(),
        );
    }
}

impl TrackExit {
    fn request(self, app: &mut App) -> Option<SettingsTab> {
        if let Some(form) = &mut app.music.track_form {
            if form.restoration.has_unsaved_versions() {
                app.open_select = None;
                form.pending_exit = Some(self);
                return None;
            }
        }
        self.finish(app)
    }

    fn finish(self, app: &mut App) -> Option<SettingsTab> {
        dismiss_exit_confirmation(app);
        match self {
            Self::Close => {
                close(app);
                None
            }
            Self::SaveSettings(next) => save(app, next),
            Self::RestorationSettings => {
                restore::back_to_settings(app.music.track_form.as_mut()?);
                Some(SettingsTab::Restoration)
            }
        }
    }
}

fn dismiss_exit_confirmation(app: &mut App) {
    if let Some(form) = &mut app.music.track_form {
        form.pending_exit = None;
    }
}

#[cfg(test)]
fn open_restoration(app: &mut App,id:i64) {
    open(app,id);
    if let Some(form)=&mut app.music.track_form { form.tab=SettingsTab::Restoration; }
}

pub(crate) fn open(app: &mut App, id: i64) {
    open_form(app, id, None, SettingsTab::Information);
}

pub(crate) fn open_from_list(app: &mut App, id: i64, list: TrackList) {
    let sequence = TrackSequence::read(app, id, list);
    open_form(app, id, sequence, SettingsTab::Information);
}

pub(crate) const VERSIONS_ICON: Icon = Icon::svg("track-audio-versions",
    r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"><circle cx="10" cy="12" r="8"/><circle cx="10" cy="12" r="2"/><path d="M17 4a9 9 0 0 1 0 16"/></svg>"#);

pub(crate) fn open_versions(app: &mut App, id: i64) {
    open_form(app, id, None, SettingsTab::Versions);
}

pub(crate) fn save_versions(app: &mut App) -> bool {
    let lang = app.language();
    let Some(form) = &mut app.music.track_form else { return false };
    if form.restoration.has_unsaved_versions() || form.replacement.is_some() {
        form.error = Some(lang.tr("Save the file changes first.", "Enregistrez d’abord les changements de fichier.", "Guarda primero los cambios de archivo.").into());
        return false;
    }
    save(app, None);
    app.music.track_form.is_none()
}

fn open_form(app: &mut App, id: i64, sequence: Option<TrackSequence>, tab: SettingsTab) {
    let Ok((catalog, settings)) = &app.catalog else {
        return;
    };
    match TrackForm::read(settings, id) {
        Ok(mut form) => {
            form.has_versions = catalog.find_track(id).is_some_and(|track| {
                crate::versions::eligible(track) && (!track.alternate_files.is_empty()
                    || settings.db.query_row(
                        "SELECT EXISTS(SELECT 1 FROM version_candidates WHERE track_id=?1)",
                        [id], |r| r.get::<_, bool>(0),
                    ).unwrap_or(false))
            });
            close(app);
            form.sequence = sequence;
            form.tab = if (tab == SettingsTab::Lyrics && !form.has_lyrics_tab())
                || (tab == SettingsTab::Versions && !form.has_versions) {
                SettingsTab::Information
            } else {
                tab
            };
            if form.tab == SettingsTab::Versions {
                crate::versions::panel::begin(app, id);
            }
            app.music.track_form = Some(form);
        }
        Err(error) => app.error = Some((settings_label(app.language()), error.to_string())),
    }
}

fn check_can_unmark_cortina(
    db: &Connection,
    id: i64,
    lang: Language,
) -> Result<(), Box<dyn std::error::Error>> {
    if db.query_row(
        "SELECT EXISTS (
            SELECT 1 FROM playlist_tracks pt JOIN playlists p ON p.id = pt.playlist_id
            WHERE pt.track_id = ?1 AND p.is_cortina = 1
        )",
        [id],
        |row| row.get::<_, bool>(0),
    )? {
        return Err(lang
            .tr(
                "Remove the track from its cortina playlists before unmarking it.",
                "Retirez le morceau de ses playlists de cortinas avant de modifier son statut.",
                "Retira el tema de sus listas de cortinas antes de desmarcarlo.",
            )
            .into());
    }
    Ok(())
}

pub(crate) fn set_cortina_status(
    db: &mut Connection,
    ids: &[i64],
    is_cortina: bool,
    lang: Language,
) -> Result<Vec<catalog::Track>, Box<dyn std::error::Error>> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    {
        let mut update = tx.prepare(
            "UPDATE tracks SET is_cortina = ?2 WHERE id = ?1 AND is_local = 1",
        )?;
        for &id in ids {
            if !is_cortina {
                check_can_unmark_cortina(&tx, id, lang)?;
            }
            tx.execute("INSERT OR IGNORE INTO manual_classification VALUES (?1)", [id])?;
            if update.execute(params![id, is_cortina])? == 0 {
                return Err(rusqlite::Error::QueryReturnedNoRows.into());
            }
        }
    }
    let tracks = catalog::read_tracks(&tx, true)?;
    tx.commit()?;
    Ok(tracks)
}

pub(crate) fn parse_bpm(edit: &TextEdit, lang: Language) -> Result<Option<f64>, &'static str> {
    optional(edit)
        .map(|s| {
            s.replace(',', ".")
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite() && *v > 0.0)
                .ok_or(lang.tr(
                    "BPM must be a positive number.",
                    "Le BPM doit être un nombre positif.",
                    "Los BPM deben ser un número positivo.",
                ))
        })
        .transpose()
}

pub(crate) fn validate_date(
    db: &Connection,
    date: Option<&str>,
    lang: Language,
) -> Result<(), Box<dyn std::error::Error>> {
    if let Some(date) = date {
        let valid = db.query_row(
            "SELECT ?1 GLOB '[0-9][0-9][0-9][0-9]'
                OR (length(?1) = 7 AND date(?1 || '-01', '+0 days') IS (?1 || '-01'))
                OR (length(?1) = 10 AND date(?1, '+0 days') IS ?1)",
            [date],
            |row| row.get::<_, bool>(0),
        )?;
        if !valid {
            return Err(lang
                .tr(
                    "Enter a valid date (YYYY, YYYY-MM, or YYYY-MM-DD).",
                    "Saisissez une date valide (AAAA, AAAA-MM ou AAAA-MM-JJ).",
                    "Introduce una fecha válida (AAAA, AAAA-MM o AAAA-MM-DD).",
                )
                .into());
        }
    }
    Ok(())
}

pub(crate) fn audio_file_dialog(settings: &Settings, current: Option<&Path>) -> FileDialogOptions {
    FileDialogOptions {
        title: settings.language().tr(
            "Choose the audio file",
            "Choisir le fichier audio",
            "Elegir el archivo de audio",
        ).into(),
        directory: current
            .and_then(Path::parent)
            .filter(|parent| parent.is_absolute() && parent.is_dir())
            .or_else(|| settings.music_directory())
            .map(Path::to_owned),
        ..Default::default()
    }
}

pub(crate) fn audio_file_path(path: &Path, lang: Language) -> Result<&str, &'static str> {
    path.to_str()
        .filter(|_| {
            crate::audio::is_audio(path)
                && crate::audio::local_file_available(path)
                && std::fs::File::open(path).is_ok()
        })
        .ok_or_else(|| lang.tr(
            "Choose an accessible audio file.",
            "Choisissez un fichier audio accessible.",
            "Elige un archivo de audio accesible.",
        ))
}

pub(crate) fn write_sound_quality(db: &Connection, id: i64, quality: Option<u8>) -> rusqlite::Result<()> {
    db.execute(
        "INSERT INTO version_notes(path, quality)
         SELECT file_path, ?2 FROM tracks WHERE id = ?1 AND trim(file_path) <> ''
         ON CONFLICT(path) DO UPDATE SET quality = excluded.quality",
        params![id, quality],
    )?;
    Ok(())
}

pub(crate) fn write_audio_file(
    db: &Connection,
    id: i64,
    old_path: Option<&Path>,
    new_path: &str,
    fingerprint: Option<Fingerprint>,
    lang: Language,
) -> Result<(), Box<dyn std::error::Error>> {
    let old_path = old_path.and_then(Path::to_str);
    let updated = db.execute(
        "UPDATE tracks SET file_path = ?1, restored_file_path=NULL, prefer_restored=0, original_restored=0
         WHERE id = ?2 AND is_local = 1
           AND (file_path IS ?3 OR (?3 IS NULL AND trim(file_path) = ''))",
        params![new_path, id, old_path],
    )?;
    if updated == 0 {
        return Err(lang.tr(
            "The track changed. Open its details again.",
            "La piste a changé. Rouvrez ses détails.",
            "El tema cambió. Vuelve a abrir sus detalles.",
        ).into());
    }
    db.execute(
        "UPDATE playlist_tracks SET broadcast_path = ?1 WHERE track_id = ?2 AND broadcast_path = ?3
         AND playlist_id IN (SELECT id FROM playlists WHERE is_system = 1 AND name = 'broadcast')",
        params![new_path, id, old_path],
    )?;
    library_repair::save_fingerprint(db, new_path, fingerprint)?;
    Ok(())
}

fn pick_audio_file(app: &mut App, tx: &mut Tx) {
    let (Some(form), Ok((_, settings))) = (&app.music.track_form, &app.catalog) else {
        return;
    };
    let id = form.id;
    let lang = settings.language();
    app.open_select = None;
    tx.open_file(
        audio_file_dialog(settings, form.replacement.as_deref().or(form.file_path.as_deref())),
        move |app: &mut App, result, _| {
            let Some(form) = app.music.track_form.as_mut().filter(|form| form.id == id) else {
                return;
            };
            match result {
                Ok(Some(path)) => match audio_file_path(&path, lang) {
                    Ok(_) => {
                        form.replacement = Some(path).filter(|path| Some(path) != form.file_path.as_ref());
                        form.error = None;
                    }
                    Err(error) => form.error = Some(error.into()),
                },
                Ok(None) => {}
                Err(error) => form.error = Some(error.to_string()),
            }
        },
    );
}

fn save(app: &mut App, next: Option<usize>) -> Option<SettingsTab> {
    let lang = app.language();
    let (Some(form), Ok((catalog, settings))) = (&mut app.music.track_form, &mut app.catalog)
    else {
        return None;
    };
    let mut error_tab = SettingsTab::Information;
    let result = (|| {
        let replacement = form.replacement.as_deref().map(|path| {
            audio_file_path(path, lang).map(|name| (name, library_repair::fingerprint(path)))
        }).transpose()?;
        let tx = settings
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let file_changed = replacement.is_some();
        app.music.versions.write(&tx, form.id)?;
        if form.original.as_ref().is_some_and(|o| o.popularity != form.popularity) {
            let key = format!("ball.pop.{}", form.id);
            if let Some(value) = form.popularity {
                tx.execute("INSERT OR REPLACE INTO settings(key,value) VALUES(?1,?2)", params![key, value.to_string()])?;
            } else {
                tx.execute("DELETE FROM settings WHERE key=?1", [key])?;
            }
        }
        if form.original.as_ref().is_some_and(|o| o.sound_quality != form.sound_quality) {
            write_sound_quality(&tx, form.id, form.sound_quality)?;
        }
        if !file_changed && form.restoration.prefer != form.restoration.saved_prefer {
            tx.execute("UPDATE tracks SET prefer_restored=?1 WHERE id=?2", params![form.restoration.prefer,form.id])?;
        }
        error_tab = SettingsTab::Playback;
        let times = form.playback.edited_times(lang)?;
        if times.is_some() || file_changed {
            let (start, end) = match times {
                Some(times) => times,
                None => {
                    let current = Settings::read_track_playback(&tx, form.id)?;
                    (current.start_ms, current.end_ms)
                }
            };
            let duration = if start != 0 || end.is_some() {
                replacement.as_ref().map(|(path, _)| Path::new(path))
                    .or(form.file_path.as_deref())
                    .and_then(crate::audio::track_duration)
            } else {
                None
            };
            crate::audio::validate_playback_times(start, end, duration, lang)?;
        }
        error_tab = SettingsTab::Information;
        let information_changed = form.information_changed();
        if let Some((path, fingerprint)) = replacement {
            write_audio_file(&tx, form.id, form.file_path.as_deref(), path, fingerprint, lang)?;
        }
        if information_changed {
            // An unchanged BPM preserves any background BPM update.
            let bpm = if optional(&form.bpm) != form.original_bpm.map(ui::format_bpm).as_deref() {
                parse_bpm(&form.bpm, lang)?
            } else {
                tx.query_row("SELECT bpm FROM tracks WHERE id = ?1", [form.id], |row| row.get(0))?
            };
            if !form.is_cortina {
                check_can_unmark_cortina(&tx, form.id, lang)?;
            }
            validate_date(&tx, optional(&form.date), lang)?;
            form.finish_type_draft();
            if !form.is_cortina {
                form.finish_orchestra_draft();
            }
            form.write(&tx, bpm)?;
        }
        let audio_saved = form.playback.has_changes()
            || (!information_changed
                && form.tab == SettingsTab::Playback
                && form.playback.has_speed_override());
        let audio = form.playback.audio();
        if audio_saved {
            error_tab = SettingsTab::Playback;
            Settings::write_track_audio(
                &tx,
                form.id,
                Some(audio.gains),
                Some(audio.speed),
                form.playback.changed_gain(),
                times,
                true,
            )?;
        }
        let tracks = catalog::read_tracks(&tx, true)?;
        tx.commit()?;
        Ok::<_, Box<dyn std::error::Error>>((tracks, file_changed, audio_saved))
    })();
    match result {
        Ok((tracks, file_changed, audio_saved)) => {
            let form_version_changed = form.restoration.prefer != form.restoration.saved_prefer;
            catalog.music_tracks = tracks;
            if audio_saved {
                let id = form.id;
                let gain_db = form.playback.changed_gain();
                let gains = Some(form.playback.audio().gains);
                if let Some(saved) = catalog.music_tracks.iter().find(|track| track.id == id) {
                    for track in catalog.tracks.iter_mut().filter(|track| track.id == id) {
                        track.audio = saved.audio;
                    }
                }
                app.audio.apply_preview_track_audio(
                    settings,
                    id,
                    gains,
                    gain_db,
                    form.playback.changed_speed(),
                );
                app.audio.broadcast.sync_track_audio(settings, &[id], gains, gain_db, true);
            } else {
                app.audio.broadcast.refresh(settings);
            }
            let tab = form.tab;
            let destination = next.and_then(|position| {
                let mut sequence = form.sequence.take()?;
                let id = *sequence.tracks.get(position)?;
                sequence.position = position;
                Some((id, sequence))
            });
            close(app);
            if file_changed || form_version_changed {
                app.tracks_updated();
            } else {
                app.music.invalidate_track_scope();
            }
            app.notify_tracks_saved(1);
            if let Some((id, sequence)) = destination {
                open_form(app, id, Some(sequence), tab);
                return app.music.track_form.as_ref().map(|form| form.tab);
            }
        }
        Err(error) => {
            form.tab = error_tab;
            form.error = Some(error.to_string());
            app.open_select = None;
        }
    }
    None
}

pub(crate) fn dialog(
    app: &App,
    form: &TrackForm,
    cx: &Cx<App>,
    layers: &mut Vec<El>,
) {
    let kit = &app.dialog_kit();
    let lang = app.language();
    let compact = ui::compact_sections(cx);
    let mut select_layers = Vec::new();
    let fields = match form.tab {
        SettingsTab::Versions => crate::versions::panel::fields(app),
        SettingsTab::Restoration => restore::fields(app, form, cx),
        SettingsTab::Information => information_fields(app, form, &mut select_layers),
        SettingsTab::Lyrics => lyrics::fields(app, form),
        SettingsTab::Database => database::fields(app, form),
        SettingsTab::Playback => {
            let bpm = if optional(&form.bpm) == form.original_bpm.map(ui::format_bpm).as_deref() {
                form.original_bpm
            } else {
                parse_bpm(&form.bpm, lang).ok().flatten()
            };
            track_audio_ui::track_fields(
                app, &form.playback, optional(&form.title), bpm, restore::version_field(app,form),
                eq_diagnostic::controls(app, form),
                cx.layout_size("app-page").is_some_and(|[width, _]| width < 560.0 + NAV_WIDTH),
            )
        }
    };
    let viewport = col()
        .key(form.tab.scroll_key())
        .role("tabpanel")
        .label(form.tab.label(lang))
        .w_full()
        .h(FIELDS_HEIGHT)
        .shrink()
        .min_h(0.0)
        .scroll(ScrollSpec::default())
        .child(fields);
    let restored = app.catalog.as_ref().ok().and_then(|(db,_)|db.find_track(form.id)).is_some_and(|t|t.version.restored());
    let heading = if restored {format!("{} · {}",settings_label(lang),crate::restoration::badge(lang))} else {settings_label(lang).into()};
    let panel = form.tab.scroll_key();
    let previewing = app.audio.preview_track().is_some_and(|(track, _)| track.id == form.id);
    let actions = lyrics::edit_actions(app, &form.lyrics, kit)
        .unwrap_or_else(|| footer(form.sequence.as_ref(), kit, lang));
    let actions = match (!previewing).then(|| preview_button(app, form.id, kit)).flatten() {
        Some(button) => row()
            .w_full()
            .center_y()
            .gap(8.0)
            .child(button)
            .child(col().w(0.0).grow(1.0).min_w(0.0).child(actions)),
        None => actions,
    };
    Dialog::new("music-track-edit", heading)
        .open(true)
        .on_key(move |app, event, tx| {
            ui::commands::editor_sidebar(app, event, tx, "track-settings-tabs", panel)
        })
        .width(DIALOG_WIDTH + NAV_WIDTH)
        .fit()
        .close_label(lang.close())
        .on_close(|app| {
            TrackExit::Close.request(app);
        })
        .child(settings_panel(
            app, kit, form.tab, true, compact,
            viewport.scroll_bar_styled(ScrollBarStyle::from_kit(kit).always_visible()),
            |app, tab| {
                if let Some(form) = &app.music.track_form {
                    if tab == SettingsTab::Versions {
                        crate::versions::panel::begin(app, form.id);
                    } else if form.tab == SettingsTab::Versions {
                        app.audio.stop_candidate_preview();
                    }
                }
                if let Some(form) = &mut app.music.track_form {
                    if form.tab != tab {
                        form.database_selection = None;
                        form.lyrics = lyrics::State::default();
                    }
                    form.tab = tab;
                }
            },
        ))
        .child(
            col()
                .padding(FIELDS_PADDING)
                .gap(8.0)
                .children(previewing.then(|| app.audio.track_preview(app)).flatten())
                .children(form.error.as_ref().map(|error| {
                    crate::motion::feedback(ui::copy(error, kit).wrap().color(kit.c.danger.fg), true)
                }))
                .child(actions),
        )
        .build(kit, layers);
    layers.extend(select_layers);
    if form.database_dialog {
        database::dialog(app, form, layers);
    }
    if let Some(exit) = form.pending_exit {
        exit_confirmation(kit, lang, exit, layers);
    }
}

fn preview_button(app: &App, id: i64, kit: &Kit) -> Option<El> {
    let (db, settings) = app.catalog.as_ref().ok()?;
    let track = db.find_track(id)?;
    if !track.can_find_file() || (track.file_path.is_none() && settings.music_directory().is_none()) {
        return None;
    }
    let label = app.language().tr("Preview track", "Préécouter la piste", "Escuchar el tema");
    Some(
        ui::action(label)
            .icon(&crate::audio_ui::PLAY_ICON)
            .on_press(move |app: &mut App| {
                let Ok((db, settings)) = &app.catalog else { return };
                let Some(track) = db.find_track(id) else { return };
                if let Some(form) = &mut app.music.track_form {
                    form.restoration.stop_comparison();
                }
                app.audio.search(settings, db, track, catalog::PlaybackMode::Preview, None);
            })
            .build(kit)
            .key("track-preview-start"),
    )
}

fn footer(sequence: Option<&TrackSequence>, kit: &Kit, lang: Language) -> El {
    let actions = row()
        .justify_center()
        .flex_wrap()
        .gap(8.0)
        .child(
            ui::action(lang.cancel())
                .on_press(|app| {
                    TrackExit::Close.request(app);
                })
                .build(kit)
                .key("music-track-cancel"),
        )
        .child(
            ui::action(lang.tr("Save", "Enregistrer", "Guardar"))
                .variant(ButtonVariant::Submit)
                .on_press(|app| {
                    TrackExit::SaveSettings(None).request(app);
                })
                .build(kit)
                .default_button()
                .key("music-track-save"),
        );
    let Some(sequence) = sequence else {
        return row().w_full().justify_end().child(actions);
    };
    let previous = sequence.position.checked_sub(1);
    let next = sequence.position + 1;
    row()
        .w_full()
        .justify_between()
        .center_y()
        .gap(8.0)
        .child(navigation_button(
            kit,
            &PREVIOUS_TRACK_ICON,
            "music-track-previous",
            lang.tr(
                "Save and go to previous track",
                "Enregistrer et passer à la piste précédente",
                "Guardar e ir al tema anterior",
            ),
            previous,
        ))
        .child(actions.shrink().min_w(0.0))
        .child(navigation_button(
            kit,
            &NEXT_TRACK_ICON,
            "music-track-next",
            lang.tr(
                "Save and go to next track",
                "Enregistrer et passer à la piste suivante",
                "Guardar e ir al tema siguiente",
            ),
            (next < sequence.tracks.len()).then_some(next),
        ))
}

fn navigation_button(
    kit: &Kit,
    icon: &'static Icon,
    key: &'static str,
    label: &str,
    position: Option<usize>,
) -> El {
    IconButton::new(icon)
        .label(label)
        .help(label)
        .disabled(position.is_none())
        .on_press_tx(move |app, tx| {
            if let Some(tab) = TrackExit::SaveSettings(position).request(app) {
                tx.scroll_to_instant(tab.scroll_key(), 0.0, 0.0);
            }
        })
        .build(kit)
        .key(key)
}

fn exit_confirmation(kit: &Kit, lang: Language, exit: TrackExit, layers: &mut Vec<El>) {
    let confirm = match exit {
        TrackExit::Close => lang.tr(
            "Close without saving",
            "Fermer sans enregistrer",
            "Cerrar sin guardar",
        ),
        TrackExit::SaveSettings(_) => lang.tr(
            "Save settings only",
            "Enregistrer uniquement les réglages",
            "Guardar solo los ajustes",
        ),
        TrackExit::RestorationSettings => lang.tr(
            "Go back without saving",
            "Revenir sans enregistrer",
            "Volver sin guardar",
        ),
    };
    Dialog::new(
        "restoration-confirm-exit",
        lang.tr(
            "Unsaved restoration",
            "Restauration non enregistrée",
            "Restauración sin guardar",
        ),
    )
    .open(true)
    .width(440.)
    .fit()
    .close_label(lang.cancel())
    .on_close(dismiss_exit_confirmation)
    .child(
        col()
            .padding(FIELDS_PADDING)
            .gap(12.)
            .child(
                ui::copy(
                    lang.tr(
                        "The unsaved restored versions will be lost if you continue.",
                        "Les versions restaurées non enregistrées seront perdues si vous continuez.",
                        "Si continúas, se perderán las versiones restauradas que no hayas guardado.",
                    ),
                    kit,
                )
                .wrap(),
            )
            .child(
                row()
                    .justify_end()
                    .gap(8.)
                    .flex_wrap()
                    .child(
                        ui::action(lang.cancel())
                            .variant(ButtonVariant::Outline)
                            .on_press(dismiss_exit_confirmation)
                            .build(kit)
                            .key("restoration-keep-editing"),
                    )
                    .child(
                        ui::action(confirm)
                            .variant(ButtonVariant::Danger)
                             .on_press_tx(move |app, tx| {
                                 if let Some(tab) = exit.finish(app) {
                                     tx.scroll_to_instant(tab.scroll_key(), 0.0, 0.0);
                                 }
                             })
                            .build(kit)
                            .no_press_on_return()
                            .key("restoration-confirm-close"),
                    ),
            ),
    )
    .build(kit, layers);
}

fn track_ratings(app: &App, form: &TrackForm) -> El {
    let kit = &app.dialog_kit();
    let lang = app.language();
    let overall = lang.tr("Overall rating", "Appréciation globale", "Valoración global");
    let sound = crate::versions::panel::quality(lang);
    let field = |label: &'static str, stars: El| {
        col()
            .w(0.0)
            .grow(1.0)
            .min_w(0.0)
            .gap(4.0)
            .child(text(label).font(kit.ty.ui_medium).color(kit.c.text_base))
            .child(stars)
    };
    let stars = crate::music_ui::labeled_stars(app, kit, overall, form.rating, |s, value| {
        s.music.track_form.as_mut().unwrap().rating = value;
    });
    row()
        .key("track-ratings")
        .gap(10.0)
        .child(field(overall, stars).key("overall"))
        .children((!form.is_cortina).then(|| {
            let label = lang.tr("Popularity", "Popularité", "Popularidad");
            field(label, crate::music_ui::labeled_stars(app, kit, label, form.popularity, |s, value| {
                s.music.track_form.as_mut().unwrap().popularity = value;
            })).key("popularity").help(lang.tr("1: rare · 5: essential", "1 : rare · 5 : incontournable", "1: raro · 5: imprescindible"))
        }))
        .children(form.file_path.is_some().then(|| {
            let stars = crate::music_ui::labeled_stars(app, kit, sound, form.sound_quality, |s, value| {
                s.music.track_form.as_mut().unwrap().sound_quality = value;
            });
            field(sound, stars.key("sound-quality"))
        }))
}

fn information_fields(app: &App, form: &TrackForm, select_layers: &mut Vec<El>) -> El {
    let kit = &app.dialog_kit();
    let field_kit = app.field_kit(kit, Role::Form);
    let lang = app.language();
    let orchestra_label = lang.tr(
        "Traditional tango orchestra",
        "Orchestre de tango traditionnel",
        "Orquesta de tango tradicional",
    );
    let no_orchestra = lang.tr("No orchestra", "Aucun orchestre", "Sin orquesta");
    let create_orchestra = lang.tr(
        "Create new orchestra",
        "Créer un nouvel orchestre",
        "Crear una nueva orquesta",
    );
    let orchestra = (!form.is_cortina).then(|| {
        let options = [create_orchestra.into(), no_orchestra.into()]
            .into_iter()
            .chain(form.orchestras.iter().map(|(_, name)| name.clone()))
            .collect();
        ui::search_select(
            app,
            ORCHESTRA_SELECT,
            orchestra_label,
            options,
            Some(form.orchestra.map_or(1, |index| index + 2)),
            no_orchestra,
            |s, index| {
                if let Some(form) = &mut s.music.track_form {
                    if index == 0 {
                        form.orchestra_draft.get_or_insert_with(TextEdit::default);
                    } else {
                        form.orchestra = index.checked_sub(2);
                        form.orchestra_draft = None;
                    }
                }
            },
        )
        .fill()
        .menu_width(WIDE_MENU_WIDTH)
        .build(kit, select_layers)
    });
    let type_label = lang.tr("Type", "Type", "Tipo");
    let create_type = lang.tr(
        "Create new type",
        "Créer un nouveau type",
        "Crear un nuevo tipo",
    );
    let types = std::iter::once(create_type.into())
        .chain(form.types.iter().cloned())
        .collect();
    let track_type = ui::select(
        app,
        TYPE_SELECT,
        type_label,
        types,
        form.types
            .iter()
            .position(|name| name == &form.track_type)
            .map(|index| index + 1),
        &form.track_type,
        |s, index| {
            if let Some(form) = &mut s.music.track_form {
                if let Some(index) = index.checked_sub(1) {
                    form.track_type.clone_from(&form.types[index]);
                    form.type_draft = None;
                } else {
                    form.type_draft.get_or_insert_with(TextEdit::default);
                }
            }
        },
    )
    .appearance(SelectAppearance::Field)
    .width(152.0)
    .build(kit, select_layers);
    let cortina_label = lang.tr(
        "Mark as a cortina",
        "Marquer comme cortina",
        "Marcar como cortina",
    );
    let field = |key, label, hint, value: &TextEdit, edit: fn(&mut App) -> &mut TextEdit| {
        col()
            .grow(1.0)
            .min_w(0.0)
            .gap(4.0)
            .child(text(label).font(kit.ty.ui_medium).color(kit.c.text_base))
            .child(
                TextInput::new(value)
                    .label(label)
                    .placeholder(hint)
                    .width(None)
                    .on_edit(edit)
                    .build(&field_kit)
                    .key(key),
            )
    };
    let comments = lang.tr("Comments", "Commentaires", "Comentarios");
    let file_label = lang.tr("Audio file", "Fichier audio", "Archivo de audio");
    let path = form.replacement.as_deref().or(form.file_path.as_deref());
    let file_name =
        path.map(|path| path.file_name().unwrap_or(path.as_os_str()).to_string_lossy());
    let folder = path
        .and_then(Path::parent)
        .filter(|parent| !parent.as_os_str().is_empty());
    let mut file_details = col()
        .w(0.0)
        .grow(1.0)
        .min_w(0.0)
        .gap(2.0)
        .child(
            text(file_name.as_deref().unwrap_or_else(|| {
                lang.tr("No file attached", "Aucun fichier associé", "Ningún archivo asociado")
            }))
            .font(kit.ty.ui)
            .color(if path.is_some() {
                kit.c.text_base
            } else {
                kit.c.text_muted
            })
            .truncate(),
        )
        .children(folder.map(|folder| {
            text(folder.display().to_string())
                .font(kit.ty.ui)
                .color(kit.c.text_muted)
                .truncate()
        }));
    if let Some(path) = path {
        file_details = file_details.help(path.display().to_string());
    }
    col()
        .w_full()
        .padding(FIELDS_PADDING)
        .gap(12.0)
        .children((!form.is_cortina).then(|| {
            col()
                .w_full()
                .gap(8.0)
                .child(
                    text(lang.tr("Autofill", "Auto-saisie", "Autocompletar"))
                        .font(kit.ty.body_medium)
                        .color(kit.c.text_strong),
                )
                .child(
                    text(lang.tr(
                        "Enter the title and orchestra, then search the catalog.\nChoose a recording to fill in the track details.",
                        "Renseignez le titre et l’orchestre, puis lancez la recherche.\nChoisissez un enregistrement pour compléter la fiche du morceau.",
                        "Indica el título y la orquesta e inicia la búsqueda.\nElige una grabación para completar la ficha del tema.",
                    ))
                    .font(kit.ty.ui)
                    .color(kit.c.text_base)
                    .wrap(),
                )
                .child(row().child(database::search_button(lang, kit)))
                .child(app.divider(kit, Divider::horizontal()))
        }))
        .child(field(
            "music-track-title",
            lang.tr("Title", "Titre", "Título"),
            "",
            &form.title,
            |s: &mut App| &mut s.music.track_form.as_mut().unwrap().title,
        ))
        .child(
            row()
                .flex_wrap()
                .gap(16.0)
                .items_center()
                .child(track_color::picker(
                    app,
                    kit,
                    "music-track-color",
                    Some(form.color),
                    |app, color| {
                        if let Some(form) = &mut app.music.track_form {
                            form.color = color;
                        }
                    },
                    select_layers,
                ))
                .child(
                    Switch::new(form.is_cortina)
                        .label(cortina_label)
                        .hide_label()
                        .on_toggle(|s: &mut App| {
                            if let Some(form) = &mut s.music.track_form {
                                form.is_cortina = !form.is_cortina;
                                s.open_select = None;
                            }
                        })
                        .build(kit)
                        .child(
                            text(cortina_label)
                                .font(kit.ty.ui_medium)
                                .color(kit.c.text_base)
                                .a11y_hidden(),
                        )
                        .key("music-track-cortina"),
                ),
        )
        .child(app.divider(kit, Divider::horizontal()))
        .child(
            row()
                .gap(10.0)
                .child(field(
                    "music-track-date",
                    lang.tr("Date", "Date", "Fecha"),
                    lang.tr("YYYY-MM-DD", "AAAA-MM-JJ", "AAAA-MM-DD"),
                    &form.date,
                    |s| &mut s.music.track_form.as_mut().unwrap().date,
                ))
                .child(field(
                    "music-track-genre",
                    lang.tr("Genre", "Genre", "Género"),
                    "",
                    &form.genre,
                    |s| &mut s.music.track_form.as_mut().unwrap().genre,
                ))
                .child(
                    col()
                        .w(152.0)
                        .gap(4.0)
                        .child(
                            text(type_label)
                                .font(kit.ty.ui_medium)
                                .color(kit.c.text_base),
                        )
                        .child(track_type)
                        .children(form.type_draft.as_ref().map(|draft| {
                             name_input(
                                 app,
                                 kit,
                                TYPE_SELECT,
                                create_type,
                                draft,
                                |s| s.music.track_form.as_mut()?.type_draft.as_mut(),
                                |s| {
                                    if let Some(form) = &mut s.music.track_form {
                                        form.finish_type_draft();
                                    }
                                },
                            )
                        })),
                ),
        )
        .children(orchestra.map(|orchestra| {
            col()
                .gap(4.0)
                .child(
                    text(orchestra_label)
                        .font(kit.ty.ui_medium)
                        .color(kit.c.text_base),
                )
                .child(name_choice(
                    app,
                    kit,
                    ORCHESTRA_SELECT,
                    create_orchestra,
                    orchestra,
                    form.orchestra_draft.is_some(),
                    |s| {
                        if let Some(form) = &mut s.music.track_form {
                            form.orchestra_draft.get_or_insert_with(TextEdit::default);
                        }
                    },
                ))
                .children(form.orchestra_draft.as_ref().map(|draft| {
                    name_draft(
                        app,
                        kit,
                        ORCHESTRA_SELECT,
                        create_orchestra,
                        draft,
                        |s| s.music.track_form.as_mut()?.orchestra_draft.as_mut(),
                        |s| {
                            if let Some(form) = &mut s.music.track_form {
                                form.finish_orchestra_draft();
                            }
                        },
                    )
                }))
        }))
        .child(voice_field(
            app,
            "music-track-voice",
            Some(form.is_instrumental()),
            false,
            |app, instrumental| {
                if let Some(form) = &mut app.music.track_form {
                    form.instrumental = instrumental;
                    if instrumental {
                        form.singers.selected.clear();
                        form.singers.draft = None;
                    }
                }
            },
            select_layers,
        ).w_full())
        .children((!form.instrumental).then(|| {
            names_field(
                app,
                kit,
                SINGER_SELECT,
                lang.tr(
                    "Traditional singers",
                    "Chanteurs traditionnels",
                    "Cantantes tradicionales",
                ),
                lang.tr(
                    "Create new singer",
                    "Créer un nouveau chanteur",
                    "Crear un nuevo cantante",
                ),
                &form.singers,
                None,
                |s| Some(&mut s.music.track_form.as_mut()?.singers),
                select_layers,
            )
        }))
        .children((form.is_cortina || form.orchestra.is_none()).then(|| {
            field(
                "music-track-artist",
                lang.tr("Artist", "Artiste", "Artista"),
                lang.tr("Optional", "Facultatif", "Opcional"),
                &form.artist,
                |s| &mut s.music.track_form.as_mut().unwrap().artist,
            )
        }))
        .child(field("music-track-bpm", "BPM", "", &form.bpm, |s| {
            &mut s.music.track_form.as_mut().unwrap().bpm
        }))
        .child(track_ratings(app, form))
        .child(tags_field(
            app,
            kit,
            TAG_SELECT,
            "music-track-remove-tag",
            &form.tags,
            |s| Some(&mut s.music.track_form.as_mut()?.tags),
            select_layers,
        ))
        .child(
            col()
                .gap(4.0)
                .child(text(comments).font(kit.ty.ui_medium).color(kit.c.text_base))
                .child(
                    TextArea::new(&form.comments)
                        .label(comments)
                        .rows(3)
                        .width(None)
                        .on_edit(|s: &mut App| &mut s.music.track_form.as_mut().unwrap().comments)
                        .build(&field_kit)
                        .key("music-track-comments"),
                ),
        )
        .child(app.divider(kit, Divider::horizontal()))
        .child(
            col()
                .gap(4.0)
                .child(text(file_label).font(kit.ty.ui_medium).color(kit.c.text_base))
                .children(path.map(|path| {
                    let path = path.to_owned();
                    row().child(
                        Button::new(lang.tr(
                            "Open file location",
                            "Ouvrir l’emplacement du fichier",
                            "Abrir la ubicación del archivo",
                        ))
                        .icon(&crate::audio_ui::FOLDER_ICON)
                        .variant(ButtonVariant::Outline)
                        .on_press(move |app: &mut App| app.audio.reveal(&path, lang))
                        .build(kit)
                        .key("music-track-edit-reveal-file"),
                    )
                }))
                .child(
                    row()
                        .items_center()
                        .gap(12.0)
                        .child(file_details)
                        .child(
                            Button::new(lang.tr(
                                "Change file",
                                "Changer de fichier",
                                "Cambiar archivo",
                            ))
                            .icon(&crate::audio_ui::FOLDER_ICON)
                            .variant(ButtonVariant::Outline)
                            .on_press_tx(pick_audio_file)
                            .build(kit)
                            .key("music-track-edit-change-file"),
                        ),
                ),
        )
}
