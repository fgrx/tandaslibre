use crate::{
    audio_ui::waveform,
    broadcast::{graph_groups, Entry, Transport},
    catalog::Settings,
    i18n::Language,
    track_edit::lyrics,
    ui::{action, copy, App},
};
use rune::{
    canvas_with, col, el, row, text, Align, Color, Cx, El, Family, Icon, Image, ImageCache, Key,
    Shape, SharedWindowSpec, SurfaceFit, TextEdit, TextStyle, Tx, WindowHandle,
};
use rune_kit::{ButtonVariant, Kit, Slider, Switch, TextInput};
use serde::{Deserialize, Serialize};
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

const KEY: &str = "secondary_display";
const LYRICS_TEXT_SCALE: f32 = 0.9;
pub(crate) const ICON: Icon = Icon::svg(
    "secondary-display",
    r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round"><rect x="3" y="4" width="18" height="13" rx="2"/><path d="M12 17v4M8 21h8"/></svg>"#,
);
const THEMES: [(&str, [&str; 3]); 5] = [
    ("Buenos Aires", ["#100f0e", "#fff4df", "#e7bd77"]),
    ("Milonga", ["#330e18", "#fff0d9", "#efa57a"]),
    ("Gardel", ["#101010", "#ffffff", "#d2d2d2"]),
    ("Medianoche", ["#081831", "#edf6ff", "#adc9ee"]),
    ("Bandoneón", ["#eddbb6", "#331f16", "#783e1a"]),
];

#[derive(Clone, Copy)]
#[repr(u8)]
enum Item {
    Dj,
    Venue,
    Logo,
    Orchestra,
    Title,
    Singer,
    Year,
    Portrait,
    Genre,
    Position,
    Wave,
    Lyrics,
    History,
    Next,
    Upcoming,
    Cortina,
    Zoom,
    Fade,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(default)]
pub(crate) struct Preferences {
    hidden: u32,
    theme: usize,
    colors: [String; 3],
    dj: String,
    venue: String,
    logo: Option<PathBuf>,
    lyric_size: u16,
    fullscreen: bool,
    monitor: Option<String>,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            hidden: 0,
            theme: 0,
            colors: THEMES[0].1.map(str::to_owned),
            dj: String::new(),
            venue: String::new(),
            logo: None,
            lyric_size: 100,
            fullscreen: false,
            monitor: None,
        }
    }
}

impl Preferences {
    fn shows(&self, item: Item) -> bool {
        self.hidden & (1 << item as u8) == 0
    }
}

#[derive(Default)]
pub(crate) struct Session {
    window: Option<WindowHandle>,
    trial_during_broadcast: bool,
    draft: Option<[TextEdit; 5]>,
    logo: Option<(PathBuf, Image)>,
    attempted_logo: Option<PathBuf>,
    lyrics: Option<(PathBuf, lyrics::DisplayLyrics)>,
    current: Option<i64>,
    changed_at: Option<Instant>,
}

impl Session {
    pub(crate) fn is_open(&self) -> bool {
        self.window.is_some()
    }

    pub(crate) fn invalidate_lyrics(&mut self) {
        self.lyrics = None;
    }

    pub(crate) fn database_restored(&mut self) {
        self.draft = None;
        self.invalidate_lyrics();
    }
}

pub(crate) fn label(lang: Language) -> &'static str {
    lang.tr(
        "Secondary display",
        "Écran secondaire",
        "Pantalla secundaria",
    )
}

fn change(app: &mut App, edit: impl FnOnce(&mut Preferences)) {
    let Ok((_, settings)) = &mut app.catalog else {
        return;
    };
    let mut prefs = settings.secondary_display.clone();
    edit(&mut prefs);
    match settings.write(
        KEY,
        &serde_json::to_string(&prefs).expect("serializable preferences"),
    ) {
        Ok(()) => settings.secondary_display = prefs,
        Err(error) => app.error = Some((label(settings.language()), error.to_string())),
    }
}

fn monitor_key(display: &rune::Display) -> String {
    format!(
        "{} · {}×{} · {},{}",
        display.name.as_deref().unwrap_or(""),
        display.size.0,
        display.size.1,
        display.position.0,
        display.position.1
    )
}

pub(crate) fn toggle(app: &mut App, tx: &mut Tx) {
    if app.secondary_display.is_open() {
        close(app);
    } else {
        open(app, tx);
    }
}

fn close(app: &mut App) {
    if let Some(window) = &app.secondary_display.window {
        window.close();
    }
}

pub(crate) fn karaoke_blocked(transport: &Transport, screen_open: bool) -> bool {
    screen_open && !matches!(transport, Transport::Idle)
}

pub(crate) fn try_karaoke(app: &mut App, id: i64, path: PathBuf, tx: &mut Tx) {
    let Ok((_, settings)) = &app.catalog else { return };
    if karaoke_blocked(&app.audio.broadcast.transport, app.secondary_display.is_open())
        || !app.audio.karaoke_preview(id, path, settings, None)
    {
        return;
    }
    begin_trial(app);
    if app.secondary_display.is_open() {
        refresh(app);
    } else {
        open(app, tx);
    }
}

pub(crate) fn begin_trial(app: &mut App) {
    app.audio.karaoke_trial = true;
    app.secondary_display.trial_during_broadcast =
        !matches!(app.audio.broadcast.transport, Transport::Idle);
}

fn open(app: &mut App, tx: &mut Tx) {
    let Ok((_, settings)) = &app.catalog else {
        return;
    };
    let prefs = &settings.secondary_display;
    let displays = rune::displays();
    let display = displays
        .iter()
        .find(|display| {
            prefs
                .monitor
                .as_ref()
                .is_some_and(|key| key == &monitor_key(display))
        })
        .or_else(|| displays.iter().find(|display| !display.primary))
        .or_else(|| displays.first());
    let mut spec = SharedWindowSpec::new(KEY, label(app.language()), (960.0, 540.0), window_view)
        .min_size((480.0, 270.0))
        .on_close(|app, _| {
            app.audio.broadcast_video = None;
            app.audio.karaoke_trial = false;
            app.secondary_display.window = None;
        })
        .on_open_failed(|app, error, _| {
            app.audio.karaoke_trial = false;
            app.secondary_display.window = None;
            app.error = Some((label(app.language()), error.into()));
        })
        .poll(poll)
        .on_key(|_, key, tx| {
            match key.key {
                Key::Escape => tx.set_full_screen(false),
                Key::Text(ref value) if value.eq_ignore_ascii_case("f") => tx.set_full_screen(true),
                _ => return false,
            }
            true
        });
    if let Some(display) = display {
        let (origin, work) = display.work_area();
        let size = (
            (960.0 * display.scale) as u32,
            (540.0 * display.scale) as u32,
        );
        let size = (size.0.min(work.0), size.1.min(work.1));
        let position = (
            origin.0 + ((work.0 - size.0) / 2) as i32,
            origin.1 + ((work.1 - size.1) / 2) as i32,
        );
        spec = spec.window_placement(rune::windows::WindowPlacement {
            position,
            content_position: position,
            content_size: size,
            scale: display.scale,
            maximized: false,
            minimized: false,
            full_screen: prefs.fullscreen,
            restore: None,
            display: Some((display.position, display.size)),
            work_area: Some((origin, work)),
        });
    }
    app.secondary_display.window = Some(tx.open_shared_window(spec));
    refresh(app);
}

fn drafts(prefs: &Preferences) -> [TextEdit; 5] {
    [
        prefs.dj.as_str(),
        prefs.venue.as_str(),
        &prefs.colors[0],
        &prefs.colors[1],
        &prefs.colors[2],
    ]
    .map(TextEdit::new)
}

fn save_identity(app: &mut App, _: &mut Tx) {
    let Some(fields) = &app.secondary_display.draft else {
        return;
    };
    let [dj, venue, bg, ink, accent] = fields.each_ref().map(|field| field.text.trim().to_owned());
    let colors = [bg, ink, accent];
    if colors.iter().any(|color| parse_color(color).is_none()) {
        let lang = app.language();
        app.error = Some((
            label(lang),
            lang.tr(
                "Enter colors as #RRGGBB.",
                "Saisis les couleurs au format #RRGGBB.",
                "Introduce colores en formato #RRGGBB.",
            )
            .into(),
        ));
        return;
    }
    change(app, |prefs| {
        prefs.dj = dj.chars().take(80).collect();
        prefs.venue = venue.chars().take(80).collect();
        prefs.colors = colors;
    });
}

fn choose_logo(app: &mut App, tx: &mut Tx) {
    tx.open_file(
        rune::FileDialogOptions {
            title: label(app.language()).into(),
            ..Default::default()
        }
        .filter("Images", &["png", "jpg", "jpeg", "webp"]),
        |app: &mut App, result, _| {
            if let Ok(Some(path)) = result {
                if !std::fs::metadata(&path).is_ok_and(|metadata| metadata.len() <= 5_000_000) {
                    let lang = app.language();
                    app.error = Some((
                        label(lang),
                        lang.tr(
                            "Choose an image under 5 MB.",
                            "Choisis une image de moins de 5 Mo.",
                            "Elige una imagen de menos de 5 MB.",
                        )
                        .into(),
                    ));
                    return;
                }
                change(app, |prefs| prefs.logo = Some(path));
                app.secondary_display.attempted_logo = None;
                refresh(app);
            }
        },
    );
}

pub(crate) fn settings_view(app: &App, settings: &Settings, kit: &Kit, window_width: f32) -> El {
    use Item::*;
    let lang = app.language();
    let tr = |en, fr, es| lang.tr(en, fr, es);
    let prefs = &settings.secondary_display;
    let toggle = |item: Item, name| {
        Switch::new(prefs.shows(item))
            .label(name)
            .standard()
            .on_toggle(move |app| change(app, |p| p.hidden ^= 1 << item as u8))
            .build(kit)
    };
    let initial = drafts(prefs);
    let fields = app.secondary_display.draft.as_ref().unwrap_or(&initial);
    let field = |index: usize, name: &str| {
        col().gap(4.0).child(copy(name, kit)).child(
            TextInput::new(&fields[index])
                .label(name)
                .on_edit(move |app: &mut App| {
                    let prefs = &app.catalog.as_ref().unwrap().1.secondary_display;
                    &mut app
                        .secondary_display
                        .draft
                        .get_or_insert_with(|| drafts(prefs))[index]
                })
                .on_submit(save_identity)
                .build(kit)
                .key(format!("display-field-{index}")),
        )
    };
    let button = |name: &str, selected| {
        action(name).variant(if selected {
            ButtonVariant::Contrast
        } else {
            ButtonVariant::Outline
        })
    };
    let mut monitors = row().gap(6.0).flex_wrap().child(
        button(
            tr("Automatic", "Automatique", "Automática"),
            prefs.monitor.is_none(),
        )
        .on_press(|app| change(app, |p| p.monitor = None))
        .build(kit),
    );
    for (index, display) in rune::displays().iter().enumerate() {
        let key = monitor_key(display);
        let title = format!(
            "{} · {}×{}",
            display
                .name
                .clone()
                .unwrap_or_else(|| format!("{} {}", label(lang), index + 1)),
            display.size.0,
            display.size.1
        );
        monitors = monitors.child(
            button(&title, prefs.monitor.as_ref() == Some(&key))
                .on_press(move |app| change(app, |p| p.monitor = Some(key.clone())))
                .build(kit),
        );
    }
    let mut themes = row().gap(6.0).flex_wrap();
    for (index, name) in THEMES
        .iter()
        .map(|theme| theme.0)
        .chain([tr("Custom", "Personnalisé", "Personalizado")])
        .enumerate()
    {
        themes = themes.child(
            button(name, prefs.theme == index)
                .on_press(move |app| change(app, |p| p.theme = index))
                .build(kit),
        );
    }
    let size = tr("Lyrics size", "Taille des paroles", "Tamaño de la letra");
    let displayed_size = prefs.lyric_size.clamp(50, 200);
    let preview_width = (window_width - crate::ui::SECTION_WIDTH - 100.0).clamp(240.0, 420.0);
    let preview_height = preview_width * 9.0 / 16.0;
    let mut body = col()
        .padding(16.0)
        .gap(12.0)
        .child(
            text(label(lang))
                .font(kit.ty.body_medium)
                .color(kit.c.text_base),
        )
        .child(
            row()
                .gap(8.0)
                .flex_wrap()
                .child(
                    action(tr(
                        "Open audience display",
                        "Ouvrir l’écran des danseurs",
                        "Abrir pantalla del público",
                    ))
                    .disabled(app.secondary_display.window.is_some())
                    .on_press_tx(open)
                    .build(kit)
                    .key("open-audience-display"),
                )
                .child(
                    action(tr("Close display", "Fermer l’écran", "Cerrar pantalla"))
                        .variant(ButtonVariant::Outline)
                        .disabled(app.secondary_display.window.is_none())
                        .on_press(close)
                        .build(kit)
                        .key("close-audience-display"),
                ),
        )
        .child(copy(
            tr(
                "Live preview",
                "Aperçu en direct",
                "Vista previa en directo",
            ),
            kit,
        ))
        .child(
            el().w(preview_width)
                .h(preview_height)
                .clip_rounded(4.0)
                .child(stage(app, preview_width, preview_height)),
        )
        .child(
            copy(
                tr(
                    "Choose a monitor and a window mode before opening the display.",
                    "Choisis le moniteur et le mode de fenêtre avant d’ouvrir l’écran.",
                    "Elige el monitor y el modo de ventana antes de abrir la pantalla.",
                ),
                kit,
            )
            .wrap(),
        )
        .child(monitors)
        .child(
            Switch::new(prefs.fullscreen)
                .standard()
                .label(tr(
                    "Open full screen",
                    "Ouvrir en plein écran",
                    "Abrir a pantalla completa",
                ))
                .on_toggle(|app| change(app, |p| p.fullscreen = !p.fullscreen))
                .build(kit),
        )
        .child(themes)
        .child(field(0, tr("DJ name", "Nom du DJ", "Nombre del DJ")))
        .child(field(
            1,
            tr("Milonga name", "Nom de la milonga", "Nombre de la milonga"),
        ))
        .children((prefs.theme == THEMES.len()).then(|| {
            col()
                .gap(8.0)
                .child(field(2, tr("Background", "Fond", "Fondo")))
                .child(field(3, tr("Text", "Texte", "Texto")))
                .child(field(4, tr("Accent", "Accent", "Acento")))
        }))
        .child(
            action(tr(
                "Apply text and colors",
                "Appliquer les noms et couleurs",
                "Aplicar nombres y colores",
            ))
            .variant(ButtonVariant::Outline)
            .on_press_tx(save_identity)
            .build(kit),
        )
        .child(
            row()
                .gap(8.0)
                .flex_wrap()
                .child(
                    action(tr(
                        "Import event logo",
                        "Importer le logo de la soirée",
                        "Importar el logo del evento",
                    ))
                    .variant(ButtonVariant::Outline)
                    .on_press_tx(choose_logo)
                    .build(kit),
                )
                .child(
                    action(tr("Remove logo", "Retirer le logo", "Quitar el logo"))
                        .variant(ButtonVariant::Outline)
                        .disabled(prefs.logo.is_none())
                        .on_press(|app| change(app, |p| p.logo = None))
                        .build(kit)
                        .no_press_on_return(),
                ),
        )
        .child(
            Slider::new("secondary-lyric-size", displayed_size.into())
                .range(50.0..=200.0)
                .step(5.0)
                .label(size)
                .value_text(&format!("{displayed_size} %"))
                .on_change(|app: &mut App, value, done| {
                    if done {
                        change(app, |p| p.lyric_size = value as u16);
                    } else if let Ok((_, settings)) = &mut app.catalog {
                        settings.secondary_display.lyric_size = value as u16;
                    }
                })
                .build(kit),
        )
        .child(
            action(tr(
                "Reset lyrics size",
                "Rétablir la taille des paroles",
                "Restablecer tamaño de letra",
            ))
            .variant(ButtonVariant::Outline)
            .on_press(|app| change(app, |p| p.lyric_size = 100))
            .build(kit),
        );
    for (item, name) in [
        (Dj, tr("Show DJ", "Afficher le DJ", "Mostrar DJ")),
        (
            Venue,
            tr("Show milonga", "Afficher la milonga", "Mostrar milonga"),
        ),
        (
            Logo,
            tr(
                "Show event logo",
                "Afficher le logo de la soirée",
                "Mostrar logo del evento",
            ),
        ),
        (Orchestra, tr("Orchestra", "Orchestre", "Orquesta")),
        (
            Title,
            tr("Track title", "Titre du morceau", "Título del tema"),
        ),
        (Singer, tr("Singer", "Chanteur", "Cantante")),
        (Year, tr("Year", "Année", "Año")),
        (
            Portrait,
            tr(
                "Orchestra portrait",
                "Portrait de l’orchestre",
                "Retrato de la orquesta",
            ),
        ),
        (
            Genre,
            tr("Musical style", "Style musical", "Estilo musical"),
        ),
        (
            Position,
            tr(
                "Position in the tanda",
                "Position dans la tanda",
                "Posición en la tanda",
            ),
        ),
        (
            Wave,
            tr(
                "Waveform and progress",
                "Onde et progression",
                "Onda y progreso",
            ),
        ),
        (Lyrics, tr("Lyrics", "Paroles", "Letra")),
        (
            History,
            tr(
                "Tanda history",
                "Historique de la tanda",
                "Historial de la tanda",
            ),
        ),
        (Next, tr("Next track", "Morceau suivant", "Tema siguiente")),
        (
            Upcoming,
            tr("Next tanda", "Prochaine tanda", "Próxima tanda"),
        ),
        (
            Cortina,
            tr(
                "Cortina title and artist",
                "Titre et artiste de la cortina",
                "Título y artista de la cortina",
            ),
        ),
        (
            Zoom,
            tr(
                "Slow portrait zoom",
                "Zoom lent du portrait",
                "Zoom lento del retrato",
            ),
        ),
        (
            Fade,
            tr(
                "Soft transitions",
                "Transitions douces",
                "Transiciones suaves",
            ),
        ),
    ] {
        body = body.child(toggle(item, name));
    }
    body
}

fn parse_color(hex: &str) -> Option<Color> {
    let raw = hex.strip_prefix('#')?;
    if raw.len() != 6 || !raw.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let rgb = u32::from_str_radix(raw, 16).ok()?;
    Some(Color::srgb(rgb))
}

pub(crate) fn refresh(app: &mut App) {
    let Ok((catalog, settings)) = &app.catalog else {
        return;
    };
    let session = &mut app.secondary_display;
    let queue = &app.audio.broadcast;
    // A new broadcast takes priority over a trial started while idle.
    if matches!(queue.transport, Transport::Idle) {
        session.trial_during_broadcast = false;
    } else if !session.trial_during_broadcast {
        app.audio.karaoke_trial = false;
    }
    if session.current != queue.current() {
        session.current = queue.current();
        session.changed_at = Some(Instant::now());
    }
    let path = app.audio.trial_player().map(|(_, player)| player)
        .or(queue.playback.playing.as_ref())
        .filter(|playing| crate::karaoke::is_backing(&playing.path) || settings.secondary_display.shows(Item::Lyrics))
        .map(|playing| &playing.path);
    if session.lyrics.as_ref().map(|(path, _)| path) != path {
        session.lyrics = path.map(|path| {
            if crate::karaoke::is_backing(path) {
                return (path.clone(), lyrics::DisplayLyrics {
                    cues: crate::karaoke::cues(settings,path).unwrap_or_default(),
                    lines: Vec::new(),
                });
            }
            let mut display = lyrics::for_display(settings, path);
            if display.lines.is_empty() {
                let original = queue
                    .current()
                    .and_then(|id| queue.entries.iter().find(|entry| entry.id == id))
                    .and_then(|entry| catalog.find_track(entry.track))
                    .filter(|track| track.version.copy.as_ref() == Some(path))
                    .and_then(|track| track.file_path.as_deref());
                if let Some(original) = original {
                    // A stored alignment only applies to the exact audio sent to Whisper.
                    display.lines = lyrics::for_display(settings, original).lines;
                }
            }
            (path.clone(), display)
        });
    }
    let logo = settings.secondary_display.logo.as_ref();
    if session.attempted_logo.as_ref() != logo {
        session.attempted_logo = logo.cloned();
        session.logo = logo.and_then(|path| {
            // Bound input size before decoding and keep the resulting surface across frames.
            if std::fs::metadata(path).ok()?.len() > 5_000_000 {
                return None;
            }
            let image = ImageCache::new(app.audio.waker.clone()?).file(path, 512.0, 1.0);
            Some((path.clone(), image))
        });
    }
}

fn poll(app: &mut App, _: f64, tx: &mut Tx) -> bool {
    let was_current = app.secondary_display.current;
    refresh(app);
    let video_changed = app.audio.poll_broadcast_video(true, tx);
    if was_current != app.secondary_display.current
        && app.catalog.as_ref().is_ok_and(|(_, settings)| {
            settings.secondary_display.shows(Item::Fade)
                && settings.animations != crate::motion::Mode::Off
        })
    {
        tx.animated();
    }
    let animating = app.catalog.as_ref().is_ok_and(|(_, settings)| {
        let p = &settings.secondary_display;
        (app.secondary_display.lyrics.as_ref().is_some_and(|(path,_)|crate::karaoke::is_backing(path))
            || p.shows(Item::Wave) || p.shows(Item::Lyrics) || p.shows(Item::Zoom) || p.shows(Item::Fade))
            && app.audio.broadcast.current().is_some()
            && !app.audio.broadcast.is_paused()
    });
    let trial = app.audio.trial_player().is_some_and(|(_, p)| !p.player.is_paused());
    if animating || trial {
        let karaoke = app.secondary_display.lyrics.as_ref().is_some_and(|(path, _)| crate::karaoke::is_backing(path));
        tx.wake_after(Duration::from_millis(if karaoke { 16 } else { 50 }));
    }
    video_changed || animating || trial || was_current != app.secondary_display.current
}

pub(crate) fn window_view(app: &App, cx: &mut Cx<App>) -> El {
    crate::motion::mode(app).apply(cx);
    let (width, height) = cx.window_size();
    stage_with_motion(
        app,
        width.max(1.0),
        height.max(1.0),
        !cx.is_reduced_motion(),
    )
}

fn stage(app: &App, width: f32, height: f32) -> El {
    stage_with_motion(app, width, height, false)
}

fn stage_with_motion(app: &App, width: f32, height: f32, motion: bool) -> El {
    use Item::*;
    let Ok((catalog, settings)) = &app.catalog else {
        return el();
    };
    let p = &settings.secondary_display;
    let lang = settings.language();
    let unit = (width / 100.0).min(height / 56.0);
    let colors = THEMES
        .get(p.theme)
        .map(|theme| theme.1)
        .unwrap_or(p.colors.each_ref().map(String::as_str));
    let [bg, ink, accent] = std::array::from_fn(|i| {
        parse_color(colors[i]).unwrap_or_else(|| parse_color(THEMES[0].1[i]).unwrap())
    });
    let ink = crate::appearance::contrasting_tint(ink, bg, 4.5);
    let accent = crate::appearance::contrasting_tint(accent, bg, 4.5);
    let queue = &app.audio.broadcast;
    let current_id = queue.current();
    let current = current_id.and_then(|id| queue.entries.iter().find(|entry| entry.id == id));
    let idle = matches!(queue.transport, Transport::Idle);
    let cortina = current.is_some_and(|entry| entry.cortina);
    let mut groups = graph_groups(&queue.entries);
    let group = current_id
        .or_else(|| queue.previous())
        .and_then(|id| groups.find(|group| group.iter().any(|entry| entry.id == id)));
    let current_tanda: Vec<_> = group
        .into_iter()
        .flatten()
        .filter(|entry| entry.active && !entry.cortina)
        .collect();
    let next_group = (!idle).then(|| next_music_group(groups)).flatten();
    let upcoming: Vec<_> = next_group
        .into_iter()
        .flatten()
        .filter(|entry| entry.active)
        .collect();
    let next_tanda = upcoming.first().copied().filter(|_| p.shows(Upcoming));
    let position = current_tanda
        .iter()
        .position(|entry| Some(entry.id) == current_id);
    let last = position.is_some_and(|i| i + 1 == current_tanda.len());
    let festival = p
        .shows(Venue)
        .then_some(p.venue.as_str())
        .unwrap_or_default();
    let dj = p.shows(Dj).then_some(p.dj.as_str()).unwrap_or_default();
    let logo = app
        .secondary_display
        .logo
        .as_ref()
        .filter(|(path, image)| {
            p.shows(Logo) && p.logo.as_ref() == Some(path) && image.error().is_none()
        })
        .map(|(_, image)| {
            el().pixels_fit(image.pixels(), SurfaceFit::Fit)
                .size(unit * 9.0, unit * 4.0)
        });
    let style_for = |size, serif, italic| {
        let mut style = TextStyle::new(unit * size, if serif { 450.0 } else { 550.0 });
        if serif {
            style.family = Family::Named("Georgia, Times New Roman, Liberation Serif");
        }
        style.italic = italic;
        style
    };
    let typography = |value: String, size, color, serif, italic| {
        text(value)
            .font(style_for(size, serif, italic))
            .color(color)
            .w_full()
            .align(Align::Center)
            .wrap()
    };
    let typeface = |value, size, color| typography(value, size, color, false, false);
    let heading = |value: &str, size, color| typeface(value.to_owned(), size, color);
    let elapsed = app
        .secondary_display
        .changed_at
        .map_or(60.0, |time| time.elapsed().as_secs_f32());
    let current_track = current.and_then(|entry| catalog.find_track(entry.track));
    let name = current
        .filter(|_| !cortina && p.shows(Orchestra))
        .map(|entry| entry.orchestra_name.as_str());
    let title = current
        .filter(|_| !cortina && p.shows(Title))
        .map(|entry| entry.title(lang));
    let singer = current
        .filter(|_| !cortina && p.shows(Singer))
        .and_then(|entry| entry.artist.as_deref())
        .unwrap_or_default();
    let year = current_track
        .filter(|_| p.shows(Year))
        .and_then(|track| track.year);
    let meta = [
        (!singer.is_empty()).then(|| singer.to_owned()),
        year.map(|year| year.to_string()),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" · ");
    let next_label = lang.tr("NEXT TANDA", "PROCHAINE TANDA", "PRÓXIMA TANDA");
    let next_summary = |entry: &Entry| {
        [
            p.shows(Genre).then(|| entry.musical_type.clone()),
            p.shows(Orchestra).then(|| entry.orchestra_name.clone()),
            Some(format!(
                "{} {}",
                upcoming.len(),
                lang.tr("tracks", "morceaux", "temas")
            )),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ")
    };
    let playing = queue
        .playback
        .playing
        .as_ref()
        .filter(|_| current.is_some());
    let trial = app.audio.trial_player();
    if let Some(player) = trial.map(|(_, player)| player)
        .or_else(|| playing.filter(|player| crate::karaoke::is_backing(&player.path))) {
        let time = (player.position() + player.range.as_ref().map_or(Duration::ZERO,|r|r.start)).as_secs_f64();
        let cues = app.secondary_display.lyrics.as_ref()
            .filter(|(path,_)|*path==player.path).map_or(&[][..],|(_,lines)|lines.cues.as_slice());
        let frame = crate::karaoke::frame(cues,time,player.speed,lang);
        let credit = |orchestra: &str, title: &str| {
            [orchestra, title].into_iter().filter(|s| !s.trim().is_empty()).collect::<Vec<_>>().join(" — ")
        };
        let title = trial.and_then(|(id, _)| catalog.find_track(id))
            .map(|track| credit(&track.primary, &track.display_title(lang)))
            .or_else(|| current.map(|entry| credit(&entry.orchestra_name, entry.title(lang))))
            .unwrap_or_default();
        let screen = col().fill(bg).w_full().h_full().items_center().pt(unit * 2.2)
            .child(heading(&title, 2.2, ink).w(unit * 92.))
            .child(el().w(14. * unit).h(1.).mt(unit).fill(accent.mix(bg, 0.35)));
        let dim = ink.mix(bg, 0.38);
        let scale = (p.lyric_size as f32 / 100.).clamp(0.7, 1.35);
        let t = if motion { frame.advance } else { 0. };
        // Lay out each phrase at its full size so wrapping stays fixed as it moves.
        let mut lines = Vec::with_capacity(4);
        let mut line = |value: String, slot: f32, emphasis: f32, color, opacity: f32| {
            if value.is_empty() || opacity <= 0. {
                return;
            }
            let size = (6. * scale).min(36. / (value.chars().count() as f32).sqrt());
            let top = height * 0.54 + (slot * 13. - 7.) * unit;
            let row = col().pin(Some((width - unit * 90.) / 2.), Some(top), None, None)
                .w(unit * 90.).h(unit * 14.).center()
                .opacity(opacity)
                .child(typography(value, size, color, true, false).scale(0.62 + 0.38 * emphasis));
            lines.push(row);
        };
        line(frame.before, -1. - 0.45 * t, 0., dim, (1. - 1.8 * t).max(0.));
        if frame.countdown {
            line(frame.focus, 0., 1., accent, (1. - 2. * t).max(0.));
        } else {
            line(frame.focus, -t, 1. - t, accent.mix(dim, t), 1.);
        }
        line(frame.after, 1. - t, t, ink.mix(accent, t), 1.);
        line(frame.following, 1.5 - 0.5 * t, 0., ink, (2. * t - 1.).max(0.));
        return screen.children(lines);
    }
    if let Some((entry, pixels)) = current.zip(playing.and_then(|player| {
        app.audio.broadcast_video.as_ref()?.pixels(&player.path)
    })) {
        let credit = if entry.cortina || entry.orchestra_name.is_empty() {
            entry.credit()
        } else {
            &entry.orchestra_name
        };
        let title = p.shows(Title).then(|| entry.title(lang));
        let orchestra = (p.shows(Orchestra) && !credit.is_empty()).then_some(credit);
        return col().size(width, height).fill(Color::BLACK)
            .child(el().absolute(0., 0.).size(width, height).pixels_fit(pixels, SurfaceFit::Fit))
            .child(el().grow(1.))
            .children((title.is_some() || orchestra.is_some()).then(|| {
                col().w_full().padding(unit).fill(Color::BLACK.alpha(0.72))
                    .children(title.map(|value| text(value.to_owned()).font(style_for(2.6, true, false))
                        .color(Color::WHITE).w_full().align(Align::Center).truncate()))
                    .children(orchestra.map(|value| text(value.to_owned()).font(style_for(1.7, false, false))
                        .color(Color::WHITE).w_full().align(Align::Center).truncate()))
            }));
    }
    let shown_lyrics = playing
        .filter(|_| !cortina && p.shows(Lyrics))
        .and_then(|playing| {
            let (path, lyrics) = app.secondary_display.lyrics.as_ref()?;
            (path == &playing.path).then(|| lyrics)
        });
    let full_lyrics =
        shown_lyrics.filter(|lyrics| lyrics.cues.is_empty() && !lyrics.lines.is_empty());
    let track_scale = if full_lyrics.is_some() { 0.62 } else { 1.0 };
    let mut hero = col()
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .center()
        .gap(0.7 * unit * track_scale);
    if idle {
        hero = hero
            .children(logo.clone())
            .child(typography(dj.into(), 6.0, ink, true, false))
            .child(heading(festival, 3.2, accent));
    } else if cortina {
        let credit = current.filter(|_| p.shows(Cortina)).map(|entry| {
            [entry.title(lang), entry.credit()]
                .into_iter()
                .filter(|value| !value.is_empty())
                .collect::<Vec<_>>()
                .join(" · ")
        });
        hero = hero
            .child(heading("CORTINA", 2.4, accent))
            .children(credit.map(|credit| typeface(credit, 1.8, ink)));
        if let Some(next) = next_tanda {
            hero = hero
                .child(el().w(14.0 * unit).h(1.0).my(unit).fill(accent))
                .child(heading(next_label, 1.65, accent))
                .children(
                    p.shows(Orchestra)
                        .then(|| typography(next.orchestra_name.clone(), 5.2, ink, true, false)),
                )
                .child(typeface(
                    if p.shows(Orchestra) {
                        [
                            p.shows(Genre).then(|| next.musical_type.clone()),
                            Some(format!(
                                "{} {}",
                                upcoming.len(),
                                lang.tr("tracks", "morceaux", "temas")
                            )),
                        ]
                        .into_iter()
                        .flatten()
                        .collect::<Vec<_>>()
                        .join(" · ")
                    } else {
                        next_summary(next)
                    },
                    2.2,
                    accent,
                ));
        }
    } else if let Some(entry) = current {
        hero = hero
            .children(
                p.shows(Genre).then(|| {
                    typeface(entry.musical_type.to_uppercase(), 1.5 * track_scale, accent)
                }),
            )
            .children(
                name.filter(|v| !v.is_empty())
                    .map(|v| typography(v.into(), 5.5 * track_scale, ink, true, false)),
            )
            .children(title.map(|v| {
                typography(
                    v.into(),
                    (if name.is_some() { 3.5 } else { 5.5 }) * track_scale,
                    accent,
                    true,
                    true,
                )
            }))
            .children((!meta.is_empty()).then(|| typeface(meta, 1.9 * track_scale, ink)));
    } else if let Some(next) = queue.next().filter(|_| p.shows(Next)) {
        hero = hero
            .child(heading(
                lang.tr("NEXT TRACK", "MORCEAU SUIVANT", "TEMA SIGUIENTE"),
                1.65,
                accent,
            ))
            .child(typography(next.title(lang).into(), 5.0, ink, true, true))
            .children(next_tanda.map(|entry| {
                typeface(
                    format!("{next_label}   ·   {}", next_summary(entry)),
                    1.75,
                    accent,
                )
            }));
    } else if let Some(next) = next_tanda {
        hero = hero
            .child(heading(next_label, 1.65, accent))
            .child(typeface(next_summary(next), 4.0, ink));
    }
    // Keep the portrait steady during pauses between sung lines.
    let has_lyrics = shown_lyrics.is_some_and(|lyrics| !lyrics.lines.is_empty());
    if let (Some(lyrics), Some(playing)) = (shown_lyrics, playing) {
        let time = (playing.position()
            + playing
                .range
                .as_ref()
                .map_or(Duration::ZERO, |range| range.start))
        .as_secs_f64();
        let active = lyrics
            .cues
            .iter()
            .find(|cue| (cue.start..cue.end).contains(&time));
        if let Some(cue) = active {
            hero = hero
                .child(el().w(16.0 * unit).h(1.0).my(unit).fill(accent))
                .child(typography(
                    cue.text.clone(),
                    4.5 * LYRICS_TEXT_SCALE * (p.lyric_size.clamp(50, 200) as f32 / 100.0),
                    ink,
                    true,
                    true,
                ));
        }
    }
    let mut timeline = None;
    if let (Some(playing), Some(entry)) = (playing, current) {
        if p.shows(Wave) {
            let start = playing.initial_position;
            let end = queue.public_end(entry, Instant::now());
            let position = playing.position();
            let progress = end.filter(|end| *end > start).map_or(0.0, |end| {
                (position.saturating_sub(start).as_secs_f64() / (end - start).as_secs_f64())
                    .clamp(0.0, 1.0) as f32
            });
            let mut palette = app.kit.clone();
            palette.c.layer_01 = bg;
            palette.c.text_accent = accent;
            palette.c.text_muted = ink.mix(bg, 0.6);
            let wave = queue
                .waveform()
                .filter(|samples| !samples.is_empty())
                .map(|samples| {
                    let samples = if let (Some(end), Some(source)) =
                        (end, playing.duration.filter(|source| !source.is_zero()))
                    {
                        let index = |time: Duration| {
                            (samples.len() as f64 * time.as_secs_f64() / source.as_secs_f64())
                                .min(samples.len() as f64)
                        };
                        let from = (index(start).floor() as usize).min(samples.len() - 1);
                        let to = (index(end).ceil() as usize).max(from + 1);
                        if from > 0 || to < samples.len() {
                            samples[from..to].into()
                        } else {
                            samples.clone()
                        }
                    } else {
                        samples.clone()
                    };
                    let peak = waveform::peak_scale(&samples);
                    let index = ((samples.len() - 1) as f32 * progress).round() as usize;
                    let energy = (samples[index].rms() / peak).clamp(0.0, 1.0);
                    el().w_full()
                        .h(4.2 * unit)
                        .child(waveform::view(
                            &palette,
                            lang,
                            samples,
                            progress,
                            4.2 * unit,
                            0.0,
                            peak,
                        ))
                        .child(
                            canvas_with(move |[w, h], _| {
                                let x = (w - 2.0).max(0.0) * progress;
                                let h_cursor = h * if motion { 0.35 + 0.65 * energy } else { 0.65 };
                                Shape::new().rect([x, (h - h_cursor) * 0.5, 2.0, h_cursor], accent)
                            })
                            .absolute(0.0, 0.0)
                            .w_full()
                            .h_full()
                            .a11y_hidden(),
                        )
                });
            timeline = Some(
                col().gap(unit * 0.45).children(wave).child(
                    row()
                        .w_full()
                        .h(2.0)
                        .fill(ink.mix(bg, 0.8))
                        .child(el().w((width - 8.0 * unit) * progress).h(2.0).fill(accent)),
                ),
            );
        }
    }
    let mut program = row().gap(unit).w_full();
    let slot = |label: &str, name: String, color| {
        col()
            .grow(1.0)
            .w(0.0)
            .min_w(0.0)
            .gap(unit * 0.35)
            .child(heading(label, 0.95, color))
            .child(typeface(name, 1.6, color))
    };
    if p.shows(History) {
        for entry in current_tanda
            .iter()
            .filter(|entry| entry.played && Some(entry.id) != current_id)
        {
            program = program.child(slot(
                lang.tr("PLAYED", "JOUÉ", "REPRODUCIDO"),
                entry.title(lang).to_owned(),
                ink.mix(bg, 0.35),
            ));
        }
        if let Some(title) = title {
            program = program.child(slot(
                lang.tr("NOW PLAYING", "EN COURS", "EN CURSO"),
                title.to_owned(),
                accent,
            ));
        }
    }
    let next = queue
        .next()
        .filter(|_| current.is_some() && !cortina && p.shows(Next));
    if let Some(next) = next {
        program = program.child(slot(
            lang.tr("NEXT TRACK", "MORCEAU SUIVANT", "TEMA SIGUIENTE"),
            next.title(lang).to_owned(),
            ink,
        ));
    }
    if last {
        program =
            program.children(next_tanda.map(|entry| slot(next_label, next_summary(entry), accent)));
    }
    let branding = row()
        .center()
        .gap(unit * 0.65)
        .child(
            app.player_artwork(0, true)
                .unwrap_or_else(el)
                .size(unit * 2.8, unit * 2.8),
        )
        .child(heading("Tanda Libre", 1.4, ink).w(unit * 10.0));
    let mut footer = row()
        .center_y()
        .w_full()
        .gap(unit)
        .child(col().grow(1.0).w(0.0).min_w(0.0).children(
            position.filter(|_| p.shows(Position)).map(|index| {
                typeface(
                    format!("TANDA  {} / {}", index + 1, current_tanda.len()),
                    1.18,
                    accent,
                )
                .align(Align::Start)
            }),
        ))
        .child(branding);
    footer = footer.child(
        col().grow(1.0).w(0.0).min_w(0.0).children(
            next_tanda
                .filter(|_| current.is_some() && !cortina && !last)
                .map(|entry| {
                    col()
                        .child(heading(next_label, 0.95, accent).align(Align::End))
                        .child(typeface(next_summary(entry), 1.2, ink).align(Align::End))
                }),
        ),
    );
    let portrait = (if cortina { next_tanda } else { current })
        .filter(|_| p.shows(Portrait))
        .and_then(|entry| app.player_artwork_image(entry.orchestra_id, false))
        .map(|portrait| {
            let zoom = if motion && p.shows(Zoom) {
                1.0 + 0.065 * (elapsed / 30.0).min(1.0)
            } else {
                1.0
            };
            let (w, h, fit, anchor, scale) = if has_lyrics {
                let h = if full_lyrics.is_some() { 11.5 } else { 24.0 };
                (
                    h,
                    h,
                    SurfaceFit::Fit,
                    Align::Center,
                    if motion && p.shows(Zoom) {
                        zoom / 1.065
                    } else {
                        1.0
                    },
                )
            } else {
                (34.0, 31.0, SurfaceFit::Fill, Align::Start, zoom)
            };
            el().w(unit * w).h(unit * h).clip_rounded(2.0).child(
                el().pixels_fit(portrait.pixels(), fit)
                    .surface_anchor(Align::Center, anchor)
                    .w_full()
                    .h_full()
                    .scale(scale)
                    .a11y_hidden(),
            )
        });
    let lyrics = full_lyrics.map(|lyrics| {
        let lines: Vec<_> = lyrics
            .lines
            .iter()
            .flat_map(|line| line.split('\n'))
            .collect();
        let columns = if lines.len() >= 18 { 3 } else { 2 };
        let column_width = (width - unit * (8.0 + 2.0 * (columns - 1) as f32)) / columns as f32;
        const LEADING: f32 = 1.08;
        let nominal = unit * 4.0;
        let measures: Vec<Vec<_>> = lines
            .iter()
            .map(|line| {
                line.split_whitespace()
                    .map(|word| (word, word.chars().count()))
                    .collect()
            })
            .collect();
        let mut low = 0.0;
        let mut high = nominal * 2.0;
        for _ in 0..10 {
            let points = (low + high) / 2.0;
            let rows = visit_lyric_rows(&measures, column_width, points, |_| {});
            if rows.div_ceil(columns) as f32 * points * LEADING <= unit * 24.0 {
                low = points;
            } else {
                high = points;
            }
        }
        let points = fitted_lyric_size(p.lyric_size, nominal, low) * LYRICS_TEXT_SCALE;
        let mut lines = Vec::new();
        visit_lyric_rows(&measures, column_width, points, |words| {
            lines.push(
                words
                    .iter()
                    .map(|(word, _)| *word)
                    .collect::<Vec<_>>()
                    .join(" "),
            );
        });
        let count = lines.len().div_ceil(columns).max(1);
        let mut style = style_for(points / unit, true, true);
        style.line_height = points * LEADING;
        row()
            .gap(unit * 2.0)
            .w_full()
            .children(lines.chunks(count).map(|chunk| {
                text(chunk.join("\n"))
                    .font(style)
                    .color(ink)
                    .wrap()
                    .w(column_width)
                    .align(Align::Start)
            }))
    });
    let featured = row()
        .grow(1.0)
        .min_h(0.0)
        .center_y()
        .gap(unit * 4.0)
        .children(portrait)
        .child(hero);
    // Keep timed lyrics and the playhead out of the outgoing track's fade.
    let featured = if motion && !idle && p.shows(Fade) && !has_lyrics {
        crate::motion::fade(featured.key(format!("audience-track-{current_id:?}")), 0.6)
            .enter_in_instant()
    } else {
        featured.transition(rune::Transition::none())
    };
    col()
        .fill(bg)
        .w_full()
        .h_full()
        .px(unit * 4.0)
        .py(unit * 2.1)
        .gap(unit * 1.25)
        .children((!idle).then(|| {
            row()
                .center_y()
                .gap(unit)
                .children(logo)
                .child(
                    heading(festival, 1.65, accent)
                        .grow(1.0)
                        .w(0.0)
                        .align(Align::Start),
                )
                .child(heading(dj, 1.65, accent).grow(1.0).w(0.0).align(Align::End))
        }))
        .child(featured)
        .children(lyrics)
        .children(timeline)
        .children(
            (p.shows(History) && !current_tanda.is_empty()
                || next.is_some()
                || last && next_tanda.is_some())
            .then(|| {
                col()
                    .gap(unit)
                    .child(el().w_full().h(1.0).fill(accent.mix(bg, 0.55)))
                    .child(program)
            }),
        )
        .child(footer)
}

fn visit_lyric_rows(
    lines: &[Vec<(&str, usize)>],
    width: f32,
    points: f32,
    mut visit: impl FnMut(&[(&str, usize)]),
) -> usize {
    let capacity = (width / (0.64 * points)).floor().max(1.0) as usize;
    let mut rows = 0;
    for words in lines {
        let mut start = 0;
        let mut used = 0;
        for (index, &(_, length)) in words.iter().enumerate() {
            if used > 0 && used + 1 + length > capacity {
                visit(&words[start..index]);
                rows += 1;
                start = index;
                used = 0;
            }
            used += length + usize::from(used > 0);
        }
        visit(&words[start..]);
        rows += 1;
    }
    rows
}

fn fitted_lyric_size(percent: u16, nominal: f32, fit_limit: f32) -> f32 {
    let scale = f32::from(percent.clamp(50, 200)) / 100.0;
    let largest = (nominal * 2.0).min(fit_limit);
    // Leave room above 100% even when the complete text already fills its columns.
    let normal = nominal.min(largest * 0.9);
    if scale <= 1.0 {
        normal * scale
    } else {
        normal + (largest - normal) * (scale - 1.0)
    }
}

fn next_music_group<'a>(mut groups: impl Iterator<Item = &'a [Entry]>) -> Option<&'a [Entry]> {
    groups.find(|group| {
        group
            .iter()
            .any(|entry| entry.active && !entry.played && !entry.cortina)
    })
}

#[cfg(test)]
mod tests {
    use super::{fitted_lyric_size, visit_lyric_rows};

    #[test]
    fn karaoke_only_blocked_when_broadcasting_with_screen_open() {
        use super::{karaoke_blocked, Transport};
        let playing = Transport::Playing { id: 1, fade: None, paused_at: None };
        for open in [false, true] {
            assert!(!karaoke_blocked(&Transport::Idle, open));
            assert_eq!(karaoke_blocked(&playing, open), open);
        }
    }

    #[test]
    fn lyrics_size_slider_keeps_working_when_columns_limit_the_font() {
        for fit_limit in [6.0, 24.0, 80.0] {
            let sizes: Vec<_> = (50..=200)
                .step_by(5)
                .map(|percent| fitted_lyric_size(percent, 24.0, fit_limit))
                .collect();
            assert!(sizes.windows(2).all(|pair| pair[0] < pair[1]));
            assert!(sizes.last().unwrap() <= &fit_limit);
        }
    }

    #[test]
    fn long_lyric_lines_wrap_without_losing_words_or_stanza_breaks() {
        let lines = [
            vec![("Vuelve", 6), ("el", 2), ("eco", 3)],
            vec![],
            vec![("Hoy", 3)],
        ];
        let mut rows = Vec::new();
        let count = visit_lyric_rows(&lines, 60.0, 10.0, |row| {
            rows.push(
                row.iter()
                    .map(|(word, _)| *word)
                    .collect::<Vec<_>>()
                    .join(" "),
            );
        });
        assert_eq!(count, 4);
        assert_eq!(rows, ["Vuelve el", "eco", "", "Hoy"]);
    }
}
