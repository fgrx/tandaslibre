use super::*;
use crate::{
    broadcast::{self, Transport},
    tandas,
};
use rune::{Chord, KeyPlatform, Keybind};
use serde::{Deserialize, Serialize};

pub(crate) const ICON: Icon = Icon::svg(
    "keyboard",
    r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7"><rect x="2" y="5" width="20" height="14" rx="2"/><path d="M5 9h2m2 0h2m2 0h2m2 0h2M5 12h2m2 0h2m2 0h2m2 0h2M8 15h8"/></svg>"#,
);
pub(crate) fn title(l: Language) -> &'static str {
    l.tr(
        "Keyboard shortcuts",
        "Raccourcis clavier",
        "Atajos de teclado",
    )
}

macro_rules! commands {
    ($($name:ident, $key:literal, $en:literal, $fr:literal, $es:literal;)*) => {
        #[derive(Clone,Copy,Debug,PartialEq,Eq,Hash,Serialize,Deserialize)]
        pub(crate) enum Action { $($name,)* }
        impl Action {
            const ALL:&'static [Action]=&[$(Action::$name,)*];
            fn default_key(self)->&'static str { match self { $(Self::$name=>$key,)* } }
            fn name(self,l:Language)->&'static str { match self { $(Self::$name=>l.tr($en,$fr,$es),)* } }
        }
    }
}
commands! {
    Palette,"mod+p","Command palette","Palette de commandes","Paleta de comandos";
    Settings,"mod+comma","Settings","Paramètres","Ajustes";
    Tab1,"mod+1","First tab","Premier onglet","Primera pestaña";
    Tab2,"mod+2","Second tab","Deuxième onglet","Segunda pestaña";
    Tab3,"mod+3","Third tab","Troisième onglet","Tercera pestaña";
    Tab4,"mod+4","Fourth tab","Quatrième onglet","Cuarta pestaña";
    Tab5,"mod+5","Fifth tab","Cinquième onglet","Quinta pestaña";
    NextTab,"ctrl+tab","Next tab","Onglet suivant","Pestaña siguiente";
    PrevTab,"ctrl+shift+tab","Previous tab","Onglet précédent","Pestaña anterior";
    Find,"mod+f","Find in tab","Rechercher dans l’onglet","Buscar en la pestaña";
    Preview,"space","Play / pause preview","Lecture / pause de la préécoute","Reproducir / pausar preescucha";
    Listen,"alt+space","Preview in palette","Préécouter dans la palette","Preescuchar en la paleta";
    Back,"alt+left","Back 10 seconds","Reculer de 10 secondes","Retroceder 10 segundos";
    Forward,"alt+right","Forward 10 seconds","Avancer de 10 secondes","Avanzar 10 segundos";
    Previous,"alt+up","Previous track","Morceau précédent","Tema anterior";
    Next,"alt+down","Next track","Morceau suivant","Tema siguiente";
    Start,"alt+r","Restart preview","Revenir au début","Volver al inicio";
    Ending,"alt+f","Last 30 seconds","Écouter les 30 dernières secondes","Últimos 30 segundos";
    Louder,"alt+plus","Volume up","Augmenter le volume","Subir volumen";
    Quieter,"alt+minus","Volume down","Baisser le volume","Bajar volumen";
    Info,"mod+i","Information","Informations","Información";
    Create,"mod+shift+t","Create a new tanda","Créer une nouvelle tanda","Crear una nueva tanda";
    Add,"mod+enter","Add to Broadcast","Ajouter à la diffusion","Añadir a la difusión";
    Playlist,"mod+shift+p","Add to playlist","Ajouter à une playlist","Añadir a una playlist";
    Duplicate,"mod+d","Duplicate tanda","Dupliquer la tanda","Duplicar la tanda";
    Reveal,"mod+shift+r","Show file","Afficher le fichier","Mostrar archivo";
    SelectAll,"mod+a","Select all","Tout sélectionner","Seleccionar todo";
    Clear,"mod+shift+a","Deselect all","Tout désélectionner","Deseleccionar todo";
    Pause,"","Pause now","Mettre en pause maintenant","Pausar ahora";
    After,"","Pause at end of track","Pause à la fin du morceau","Pausa al final del tema";
    Cancel,"","Cancel scheduled pause","Annuler la pause programmée","Cancelar pausa programada";
    Resume,"","Resume broadcast","Reprendre la diffusion","Reanudar la difusión";
    TandaEnd,"","Pause at end of tanda","Pause à la fin de la tanda","Pausa al final de la tanda";
    Current,"","Show current track","Afficher le morceau en cours","Mostrar tema actual";
    Screen,"","Toggle secondary display","Ouvrir ou fermer l’écran secondaire","Alternar pantalla secundaria";
    Karaoke,"","Toggle karaoke","Activer ou désactiver le karaoké","Alternar karaoke";
    Insert,"","Add after next tanda","Ajouter après la prochaine tanda","Añadir después de la próxima tanda";
    Edit,"","Edit tanda","Modifier la tanda","Modificar la tanda";
    Append,"","Add to a tanda","Ajouter à une tanda","Añadir a una tanda";
    Open,"","Open in tab","Ouvrir dans l’onglet","Abrir en la pestaña";
}
use Action::*;

const STORE: &str = "keyboard_shortcuts_v1";
#[derive(Default)]
pub(crate) struct State {
    pub(super) blocked: Cell<bool>,
    bindings: HashMap<Action, Chord>,
    capture: Option<Action>,
    pub(crate) message: String,
    filter: TextEdit,
    popup: Option<Popup>,
    details: Option<i64>,
    pub(crate) tanda: Option<i64>,
}

impl State {
    pub(super) fn palette_open(&self) -> bool {
        self.popup.is_some()
    }
    pub(super) fn load(s: Option<&catalog::Settings>) -> Self {
        let saved: HashMap<Action, String> = s
            .and_then(|s| {
                s.db.query_row("SELECT value FROM settings WHERE key=?1", [STORE], |r| {
                    r.get::<_, String>(0)
                })
                .ok()
            })
            .and_then(|json| serde_json::from_str(&json).ok())
            .unwrap_or_default();
        let mut bindings = Action::ALL
            .iter()
            .filter_map(|&a| {
                let key = saved
                    .get(&a)
                    .map(String::as_str)
                    .unwrap_or_else(|| a.default_key());
                Chord::parse(key).ok().map(|c| (a, c))
            })
            .collect::<HashMap<_, _>>();
        // A pre-existing custom Cmd+P takes priority over the new default.
        if !saved.contains_key(&Palette)
            && bindings.iter().any(|(&a, c)| {
                a != Palette && c.same_keys(&bindings[&Palette], KeyPlatform::current())
            })
        {
            bindings.remove(&Palette);
            let old = Chord::parse("mod+t").unwrap();
            if !bindings
                .values()
                .any(|c| c.same_keys(&old, KeyPlatform::current()))
            {
                bindings.insert(Palette, old);
            }
        }
        Self {
            bindings,
            ..Self::default()
        }
    }
    pub(crate) fn label(&self, a: Action) -> String {
        self.bindings
            .get(&a)
            .map(|c| Keybind::from(c.clone()).label())
            .unwrap_or_default()
    }
    fn localized(&self, a: Action, l: Language) -> String {
        self.label(a)
            .replace("Space", l.tr("Space", "Espace", "Espacio"))
    }

    fn lookup(&self, e: &KeyEvent, tx: &Tx) -> Option<Action> {
        let direct = self
            .bindings
            .iter()
            .find_map(|(&a, c)| c.matches_tx(e, tx).then_some(a));
        if direct.is_some() || !e.mods.cmd || e.mods.ctrl && cfg!(target_os = "macos") || e.mods.alt
        {
            return direct;
        }
        // On French layouts the number row can report &, é, ", ', ( instead
        // of a digit. Prefer any explicit binding for the actual character.
        use rune::PhysicalKeyCode::*;
        let digit = match tx.physical_key() {
            Some(Digit1) => '1',
            Some(Digit2) => '2',
            Some(Digit3) => '3',
            Some(Digit4) => '4',
            Some(Digit5) => '5',
            _ => match &e.key {
                Key::Command(c) => *c,
                Key::Text(s) if s.chars().count() == 1 => s.chars().next()?,
                _ => return None,
            },
        };
        let digit = match digit {
            '1' | '&' => '1',
            '2' | 'é' => '2',
            '3' | '"' => '3',
            '4' | '\'' | '’' => '4',
            '5' | '(' => '5',
            _ => return None,
        };
        let normalized = KeyEvent {
            key: Key::Command(digit),
            mods: Mods {
                shift: false,
                ..e.mods
            },
        };
        self.bindings.iter().find_map(|(&a, c)| {
            (matches!(a, Tab1 | Tab2 | Tab3 | Tab4 | Tab5) && c.matches(&normalized)).then_some(a)
        })
    }
    pub(crate) fn cancel_capture(&mut self) {
        self.capture = None;
        self.message.clear();
    }
}

fn assign(app: &mut App, change: Option<(Action, Option<Chord>)>) {
    let l = app.language();
    let state = &mut app.commands;
    state.cancel_capture();
    let mut bindings = state.bindings.clone();
    if let Some((a, c)) = change {
        bindings.remove(&a);
        if let Some(c) = c {
            if let Some((&other, _)) = bindings
                .iter()
                .find(|(_, b)| b.same_keys(&c, KeyPlatform::current()))
            {
                state.message = format!(
                    "{} : {}",
                    l.tr("Already assigned", "Déjà attribué", "Ya asignado"),
                    other.name(l)
                );
                return;
            }
            bindings.insert(a, c);
        }
    } else {
        bindings = State::load(None).bindings;
    }
    let mut saved = HashMap::new();
    for &a in Action::ALL {
        let binding = bindings.get(&a);
        if binding != Chord::parse(a.default_key()).ok().as_ref() {
            saved.insert(
                a,
                binding
                    .map(|c| Keybind::from(c.clone()).spec_on(KeyPlatform::current()))
                    .unwrap_or_default(),
            );
        }
    }
    if let Ok((_, settings)) = &app.catalog {
        match settings.write(STORE, &serde_json::to_string(&saved).unwrap()) {
            Ok(()) => state.bindings = bindings,
            Err(e) => state.message = e.to_string(),
        }
    }
}

fn record(app: &mut App, a: Action, e: &KeyEvent, tx: &Tx) {
    let mut spec = String::new();
    if e.mods.cmd {
        spec.push_str("mod+");
    }
    if e.mods.ctrl && cfg!(target_os = "macos") {
        spec.push_str("ctrl+");
    }
    if e.mods.alt {
        spec.push_str("alt+");
    }
    if e.mods.shift {
        spec.push_str("shift+");
    }
    let key = match &e.key {
        Key::Escape => return app.commands.cancel_capture(),
        Key::Backspace | Key::Delete if spec.is_empty() => return assign(app, Some((a, None))),
        Key::Command(c) => c.to_string(),
        Key::Text(s) => tx
            .key_base()
            .map(|c| c.to_string())
            .unwrap_or_else(|| s.to_lowercase()),
        Key::Function(n) => format!("f{n}"),
        Key::Left
        | Key::Right
        | Key::Up
        | Key::Down
        | Key::Home
        | Key::End
        | Key::Enter
        | Key::Tab
        | Key::PageUp
        | Key::PageDown => format!("{:?}", e.key).to_lowercase(),
        _ => return,
    };
    spec.push_str(match key.as_str() {
        " " => "space",
        "," => "comma",
        "+" => "plus",
        _ => &key,
    });
    if let Ok(c) = Chord::parse(&spec) {
        let reserved = [
            "mod+z",
            "mod+shift+z",
            "mod+c",
            "mod+x",
            "mod+v",
            "mod+q",
            "mod+w",
            "enter",
            "tab",
            "shift+tab",
            "up",
            "down",
            "left",
            "right",
        ];
        if !reserved
            .iter()
            .any(|s| c.same_keys(&Chord::parse(s).unwrap(), KeyPlatform::current()))
            && (!matches!(a, Pause | Listen) || e.mods.cmd || e.mods.ctrl || e.mods.alt)
        {
            return assign(app, Some((a, Some(c))));
        }
    }
    app.commands.message = app
        .language()
        .tr(
            "Unavailable shortcut",
            "Raccourci indisponible",
            "Atajo no disponible",
        )
        .into();
}

pub(crate) fn settings(app: &App, k: &Kit) -> El {
    let l = app.language();
    let s = &app.commands;
    let filter = catalog::key(&s.filter.text);
    let mut body = col()
        .padding(14.)
        .gap(7.)
        .child(search_bar(
            app,
            "shortcut-filter",
            &s.filter,
            title(l),
            l.tr(
                "Find a command",
                "Rechercher une commande",
                "Buscar un comando",
            ),
            |a| &mut a.commands.filter,
        ))
        .child(copy(
            l.tr(
                "Press a shortcut to change it. Esc cancels, Delete clears.",
                "Cliquez sur un raccourci pour le modifier. Échap annule, Retour arrière efface.",
                "Pulsa un atajo para cambiarlo. Esc cancela, Retroceso borra.",
            ),
            k,
        ))
        .child(
            action(l.tr(
                "Restore defaults",
                "Rétablir les valeurs par défaut",
                "Restaurar valores iniciales",
            ))
            .variant(ButtonVariant::Outline)
            .on_press(|app| assign(app, None))
            .build(k)
            .key("shortcuts-reset"),
        );
    let mut section = None;
    for &a in Action::ALL {
        match a {
            Palette => section = Some(l.tr("Navigation", "Navigation", "Navegación")),
            Preview => section = Some(l.tr("Preview", "Préécoute", "Preescucha")),
            Info => {
                section = Some(l.tr("Tracks and tandas", "Morceaux et tandas", "Temas y tandas"))
            }
            Pause => section = Some(l.tr("Broadcast", "Diffusion", "Difusión")),
            Insert => {
                section = Some(l.tr(
                    "Context actions",
                    "Actions contextuelles",
                    "Acciones contextuales",
                ))
            }
            _ => {}
        }
        if !catalog::key(a.name(l)).contains(&filter) {
            continue;
        }
        if let Some(name) = section.take() {
            body = body.child(
                text(name)
                    .font(k.ty.body_medium)
                    .color(k.c.text_accent)
                    .pt(10.),
            );
        }
        let key = s.localized(a, l);
        let label = if s.capture == Some(a) {
            l.tr("Press keys", "Appuyez sur les touches", "Pulsa las teclas")
        } else if key.is_empty() {
            l.tr("None", "Aucun", "Ninguno")
        } else {
            &key
        };
        body = body.child(
            row()
                .gap(6.)
                .center_y()
                .child(copy(a.name(l), k).grow(1.).min_w(0.).shrink())
                .child(
                    Button::new(label)
                        .variant(ButtonVariant::Outline)
                        .on_press_tx(move |app: &mut App, tx| {
                            app.commands.cancel_capture();
                            app.commands.capture = Some(a);
                            tx.blur();
                        })
                        .build(k)
                        .key(format!("bind-{a:?}")),
                )
                .child(
                    Button::new("↺")
                        .on_press(move |app| {
                            assign(app, Some((a, Chord::parse(a.default_key()).ok())))
                        })
                        .build(k)
                        .help(l.tr("Reset", "Réinitialiser", "Restablecer"))
                        .key(format!("reset-{a:?}")),
                ),
        );
    }
    body
}

pub(crate) fn capture(app: &mut App, e: &KeyEvent, tx: &mut Tx) -> bool {
    if app.tour.is_some() {
        return false;
    }
    if let Some(a) = app.commands.capture {
        if !tx.key_repeat() {
            record(app, a, e, tx);
        }
        return true;
    }
    if !app.commands.blocked.get() && app.commands.popup.is_some() {
        return popup_key(app, e, tx);
    }
    // Handle navigation before a focused field or native focus traversal
    // consumes the chord. Leave normal text editing to the focused control.
    if (e.mods.cmd || e.mods.ctrl) && !crate::audio_ui::folders::required(app) {
        return global(app, e, tx);
    }
    false
}

pub(super) fn global(app: &mut App, e: &KeyEvent, tx: &mut Tx) -> bool {
    if app.commands.blocked.get() || app.commands.popup.is_some() {
        return false;
    }
    if app.track_import.is_some() || app.audio.organization_open() || app.catalog.is_err() {
        return false;
    }
    if let Some(
        a @ (Palette | Settings | Find | Create | Tab1 | Tab2 | Tab3 | Tab4 | Tab5 | NextTab
        | PrevTab),
    ) = app.commands.lookup(e, tx)
    {
        if tx.text_focused() && !e.mods.cmd && !e.mods.ctrl {
            return false;
        }
        if !tx.key_repeat() {
            run(app, a, None, tx);
        }
        return true;
    }
    false
}

pub(super) fn page(app: &mut App, e: &KeyEvent, tx: &mut Tx) -> bool {
    if app.commands.blocked.get() || app.commands.popup.is_some() {
        return false;
    }
    if tx.text_focused()
        || app.tour.is_some()
        || app.track_import.is_some()
        || crate::audio_ui::folders::required(app)
    {
        return false;
    }
    let Some(a) = app.commands.lookup(e, tx) else {
        return false;
    };
    if !tx.key_repeat() || matches!(a, Back | Forward | Louder | Quieter) {
        run(app, a, None, tx);
    }
    true
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Item {
    Track(i64, Tab),
    Tanda(i64),
}
fn selection(app: &App) -> Option<Item> {
    if app.active_tab == Tab::Tandas {
        return app
            .commands
            .tanda
            .filter(|&id| app.music.tandas.iter().any(|t| t.id() == id))
            .map(Item::Tanda);
    }
    if app.active_tab.is_music_library() {
        if let [id] = app.music.selected_ids().as_slice() {
            return Some(Item::Track(*id, app.active_tab));
        }
    }
    None
}

fn run(app: &mut App, a: Action, item: Option<Item>, tx: &mut Tx) {
    let Ok((db, s)) = &app.catalog else { return };
    let tab = app.active_tab;
    let q = &mut app.audio.broadcast;
    let playing = matches!(
        q.transport,
        Transport::Playing {
            paused_at: None,
            ..
        }
    );
    match a {
        Palette => open(app, tx),
        Settings => app.open_settings(),
        Tab1 | Tab2 | Tab3 | Tab4 | Tab5 | NextTab | PrevTab => {
            let tabs = s.tab_order();
            let pos = tabs.iter().position(|&t| t == tab).unwrap_or(0);
            let i = match a {
                NextTab => (pos + 1) % 5,
                PrevTab => (pos + 4) % 5,
                _ => a as usize - Tab1 as usize,
            };
            tx.blur();
            app.select_tab(tabs[i]);
        }
        Find => match tab {
            Tab::Broadcast => open(app, tx),
            Tab::Tandas => tx.focus("tandas-search", true),
            Tab::Database => tx.focus("search", true),
            _ => tx.focus("music-search", true),
        },
        Back | Forward | Start | Ending | Previous | Next | Louder | Quieter => {
            crate::audio_ui::AudioUi::command(app, a)
        }
        SelectAll if tab.is_music_library() => app.music.select_all_tracks(),
        Clear => {
            app.commands.tanda = None;
            app.music.clear_selection();
        }
        Create => {
            let ids = app.music.selected_ids();
            tx.blur();
            if tab == Tab::Music && matches!(ids.len(), 3 | 4) {
                tandas::open(app, ids);
            } else {
                tandas::new_empty(app);
            }
        }
        Insert if tab == Tab::Cortinas => {
            if let Some(target) = q.after_next_tanda() {
                music_ui::insert_cortina(app, target);
            }
        }
        Pause if playing => q.toggle_pause(Instant::now(), tx),
        Resume if q.is_paused() => q.toggle_pause(Instant::now(), tx),
        After if playing => q.pause_after = q.current(),
        TandaEnd if playing => {
            if let Some(end) = q.tanda_end() {
                q.pause_after = Some(end);
            }
        }
        Cancel => q.pause_after = None,
        Current => {
            let current = q.current();
            let head = broadcast::graph_groups(&q.entries)
                .find(|group| group.iter().any(|e| Some(e.id) == current))
                .map(|group| {
                    let first = &group[0];
                    first
                        .slot
                        .and_then(|slot| q.entries.iter().find(|e| e.slot == Some(slot)))
                        .unwrap_or(first)
                        .id
                });
            app.select_tab(Tab::Broadcast);
            if let Some(head) = head {
                tx.scroll_center(format!("broadcast-row-{head}"));
            }
        }
        Screen => crate::secondary_display::toggle(app, tx),
        Karaoke => crate::karaoke::toggle_current(app),
        Add if item.is_none() && tab.is_music_library() && !app.music.selected_ids().is_empty() => {
            music_ui::add_selection_to_broadcast(app)
        }
        Playlist
            if item.is_none() && tab.is_music_library() && !app.music.selected_ids().is_empty() =>
        {
            app.music.choose_playlist(None)
        }
        _ => match item.or_else(|| selection(app)) {
            Some(Item::Tanda(id)) => match a {
                Preview | Listen => tandas::preview_tanda(app, id),
                Edit | Info => tandas::open_edit(app, id),
                Duplicate => tandas::duplicate(app, id),
                Add => tandas::enqueue_tanda(app, id, broadcast::QueueTarget::End),
                Open => tandas::show_result(app, id, tx),
                _ => {}
            },
            Some(Item::Track(id, source)) => {
                if source == Tab::Database && matches!(a, Preview | Listen | Add | Append) {
                    let Some(files) = app
                        .discovery_files
                        .as_ref()
                        .and_then(|files| files.get(&id))
                    else {
                        return;
                    };
                    if a == Append {
                        music_ui::append_discovery_track(app, files.tracks.clone());
                        return;
                    }
                }
                let tracks = if source == Tab::Database {
                    &db.tracks
                } else {
                    &db.music_tracks
                };
                let Some(t) = tracks.iter().find(|t| t.id == id) else {
                    return;
                };
                match a {
                    Preview | Listen => {
                        if let Some((playlist, entry)) =
                            app.music.selected_entry().filter(|_| item.is_none())
                        {
                            let preview = PreviewTrack {
                                id,
                                playlist_entry: Some((playlist, entry)),
                                as_cortina: false,
                            };
                            app.audio.preview_list_track(
                                s,
                                db,
                                t,
                                preview,
                                PreviewSource::Track(preview),
                                app.music.playlist_preview_tracks(playlist),
                            );
                        } else {
                            app.audio.search(s, db, t, PlaybackMode::Preview, None);
                        }
                    }
                    Add => app.audio.search(s, db, t, PlaybackMode::Broadcast, None),
                    Reveal => app.audio.reveal_track(s, db, t),
                    Info if db.music_tracks.iter().any(|t| t.id == id && t.is_local) => {
                        crate::track_edit::open(app, id)
                    }
                    Info => app.commands.details = Some(id),
                    Playlist => {
                        music_ui::load_playlists(app);
                        app.music.choose_playlist(Some(id));
                    }
                    Append => tandas::open_add_track(app, id),
                    Open => {
                        let name = t.title.clone();
                        app.select_tab(source);
                        if source == Tab::Database {
                            app.browsed_orchestra = None;
                            app.liked_only = false;
                            app.reset_filters();
                            app.query = TextEdit::new(&name);
                        } else {
                            app.music.show_result(source, &name);
                        }
                    }
                    _ => {}
                }
            }
            None if a == Preview => {
                app.audio.toggle_preview(s);
            }
            _ => {}
        },
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Choice {
    Command(Action),
    Search(Tab),
    AddFrom(Tab),
    More(Tab),
    Result(Item),
}
struct Row {
    label: String,
    detail: String,
    choice: Choice,
}
#[derive(Default)]
struct Popup {
    available: bool,
    query: TextEdit,
    last: Option<String>,
    rows: Vec<Row>,
    index: Option<usize>,
    item: Option<Item>,
    adding: Option<Tab>,
    expanded: usize,
    previous: Option<Choice>,
    transport: Option<(Option<i64>, bool, bool, Option<i64>)>,
    tandas: Vec<(i64, String, String)>,
}

fn open(app: &mut App, tx: &mut Tx) {
    // Recheck paths on the existing worker, including when another tab is open.
    app.discovery_files = None;
    if app.active_tab != Tab::Tandas {
        tandas::load(app);
    }
    let l = app.language();
    let mut popup = Popup::default();
    popup.tandas = app.music.tandas.iter().map(|t| t.command_item(l)).collect();
    popup.query.focused = true;
    app.commands.popup = Some(popup);
    refresh(app);
    tx.focus_when_shown("command-search", true);
}

fn prefix(tab: Tab) -> &'static str {
    match tab {
        Tab::Music => "t:",
        Tab::Tandas => "ta:",
        Tab::Cortinas => "c:",
        Tab::Database => "d:",
        Tab::Broadcast => ">",
    }
}
const SOURCES: [Tab; 4] = [Tab::Music, Tab::Cortinas, Tab::Tandas, Tab::Database];

fn actions(app: &App, item: Option<Item>) -> Vec<Action> {
    if let Some(item) = item {
        return match item {
            Item::Tanda(_) => vec![Listen, Add, Edit, Duplicate, Open],
            Item::Track(_, Tab::Music) => vec![Listen, Add, Info, Append, Playlist, Reveal, Open],
            Item::Track(_, Tab::Cortinas) => vec![Listen, Add, Info, Playlist, Reveal, Open],
            Item::Track(id, Tab::Database) if app.discovery_has_file(id) => {
                vec![Listen, Add, Append, Info, Open]
            }
            Item::Track(_, _) => vec![Info, Open],
        };
    }
    let mut list = Vec::new();
    match selection(app) {
        Some(Item::Tanda(_)) => list.extend([Add, Duplicate, Edit]),
        Some(Item::Track(_, Tab::Cortinas)) => {
            if app.audio.broadcast.after_next_tanda().is_some() {
                list.push(Insert);
            }
            list.push(Add);
        }
        Some(Item::Track(..)) => list.push(Add),
        None if app.active_tab == Tab::Music && matches!(app.music.selected_ids().len(), 3 | 4) => {
            list.push(Create)
        }
        _ => {}
    }
    let q = &app.audio.broadcast;
    if matches!(
        q.transport,
        Transport::Playing {
            paused_at: None,
            ..
        }
    ) {
        list.extend([After, Pause]);
        if q.pause_after.is_some() {
            list.push(Cancel);
        }
    } else if q.is_paused() {
        list.push(Resume);
    }
    list
}

#[cfg(test)]
mod tests {
    use super::*;
    fn key(rt: &mut rune::Runtime<App>, key: Key, cmd: bool) {
        rt.key(KeyEvent {
            key,
            mods: Mods {
                cmd,
                ..Mods::default()
            },
        });
        rt.frame(0.3);
    }

    #[test]
    fn immediate_pause_needs_explicit_selection() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("pause.sqlite");
        catalog::seed_user_tracks(&path, &[]).unwrap();
        let mut rt = rune::App::new(spec())
            .on_key_capture(capture)
            .init(move || App::new(catalog::open(&path)))
            .headless_runtime((640., 480.), rune::Env::default());
        rt.frame(0.);
        rt.update(|app, tx| {
            app.audio.broadcast.transport = Transport::Playing {
                id: 42,
                fade: None,
                paused_at: None,
            };
            assert!(!app.commands.bindings.contains_key(&Pause));
            open(app, tx);
            let p = app.commands.popup.as_mut().unwrap();
            p.query = TextEdit::new(&format!(
                ">{}",
                Pause.name(app.catalog.as_ref().unwrap().1.language())
            ));
            let press = |app: &mut App, key, tx: &mut Tx| {
                popup_key(
                    app,
                    &KeyEvent {
                        key,
                        mods: Mods::default(),
                    },
                    tx,
                )
            };
            assert!(press(app, Key::Enter, tx));
            let p = app.commands.popup.as_ref().unwrap();
            assert_eq!(p.index, None);
            assert_eq!(p.rows[0].choice, Choice::Command(Pause));
            assert!(press(app, Key::Down, tx));
            assert!(press(app, Key::Enter, tx));
            assert!(app.commands.popup.is_none());
            run(app, After, None, tx);
            assert_eq!(app.audio.broadcast.pause_after, Some(42));
            run(app, Cancel, None, tx);
            assert_eq!(app.audio.broadcast.pause_after, None);
            app.audio.broadcast.stop();
        });
    }

    #[test]
    fn french_number_row_and_new_tanda_work_from_a_search_field() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("azerty.sqlite");
        catalog::seed_user_tracks(&path, &[]).unwrap();
        let mut rt = rune::App::new(spec())
            .on_key_capture(capture)
            .init(move || App::new(catalog::open(&path)))
            .headless_runtime((900., 680.), rune::Env::default());
        rt.frame(0.);
        key(&mut rt, Key::Command('f'), true);
        for (c, tab) in [
            ('é', Tab::Cortinas),
            ('"', Tab::Tandas),
            ('&', Tab::Music),
            ('\'', Tab::Broadcast),
            ('(', Tab::Database),
        ] {
            key(&mut rt, Key::Command(c), true);
            assert_eq!(rt.state.active_tab, tab);
        }
        let shifted = |rt: &mut rune::Runtime<App>, c| {
            rt.key(KeyEvent {
                key: Key::Command(c),
                mods: Mods {
                    cmd: true,
                    shift: true,
                    ..Mods::default()
                },
            });
            rt.frame(0.3);
        };
        shifted(&mut rt, '3');
        assert_eq!(rt.state.active_tab, Tab::Tandas);
        key(&mut rt, Key::Command('f'), true);
        shifted(&mut rt, 't');
        assert!(rt.state.music.tanda_form.is_some());
        assert!(rt.state.commands.popup.is_none());
    }

    #[test]
    fn discovery_actions_follow_the_local_file_from_another_tab() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("discovery.sqlite");
        std::fs::write(&path, catalog::SHIPPED_DATABASE).unwrap();
        let file = dir.path().join("Julio De Caro - Quejas de bandoneón.mp3");
        std::fs::write(&file, b"mp3").unwrap();
        let (_, settings) = catalog::open(&path).unwrap();
        settings
            .db
            .execute(
                "UPDATE builtin_tracks SET file_path=?1 WHERE id=-2016700",
                [file.file_name().unwrap().to_str().unwrap()],
            )
            .unwrap();
        crate::library::scan(&path, dir.path(), Language::English).unwrap();
        let mut rt = rune::App::new(spec())
            .on_key_capture(capture)
            .init(move || App::new(catalog::open(&path)))
            .headless_runtime((900., 680.), rune::Env::default());
        rt.frame(0.);
        let item = Item::Track(-2016700, Tab::Database);
        for present in [true, false] {
            if !present {
                std::fs::remove_file(&file).unwrap();
            }
            key(&mut rt, Key::Command('p'), true);
            rt.paste("d:quejas de bandoneon");
            rt.frame(0.3);
            let start = Instant::now();
            while rt.state.discovery_pending.is_some() {
                assert!(start.elapsed() < Duration::from_secs(10));
                rt.frame(0.03);
            }
            assert_eq!(rt.state.active_tab, Tab::Music);
            let p = rt.state.commands.popup.as_mut().unwrap();
            p.index = Some(
                p.rows
                    .iter()
                    .position(|r| r.choice == Choice::Result(item))
                    .unwrap(),
            );
            key(&mut rt, Key::Enter, false);
            for a in [Listen, Append, Add] {
                assert_eq!(
                    rt.state
                        .commands
                        .popup
                        .as_ref()
                        .unwrap()
                        .rows
                        .iter()
                        .any(|r| r.choice == Choice::Command(a)),
                    present
                );
            }
            if !present {
                key(&mut rt, Key::Enter, true);
                assert!(rt.state.commands.popup.is_some());
                assert!(rt.state.audio.broadcast.entries.is_empty());
            }
            key(&mut rt, Key::Escape, false);
            key(&mut rt, Key::Escape, false);
        }
    }

    #[test]
    fn selection_actions_and_text_input() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("selection.sqlite");
        catalog::seed_user_tracks(&path, &[1, 2, 3, 4, 5]).unwrap();
        let (_, s) = catalog::open(&path).unwrap();
        s.db.execute_batch("BEGIN; UPDATE tracks SET is_local=1, is_cortina=0 WHERE id BETWEEN 1 AND 5;
            INSERT INTO tandas(id,title,primary_orchestra_id,musical_type_id) VALUES(88,'My tanda',1,1);
            INSERT INTO tanda_tracks(tanda_id,position,track_id) VALUES(88,1,1); COMMIT;").unwrap();
        let mut rt = rune::App::new(spec())
            .on_key_capture(capture)
            .init(move || App::new(catalog::open(&path)))
            .headless_runtime((1080., 800.), rune::Env::default());
        rt.frame(0.);
        let click = |rt: &mut rune::Runtime<App>, id: &str| {
            let (x, y) = rt.find(id).unwrap_or_else(|| panic!("{id}"));
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.3);
        };
        for i in 0..5 {
            click(&mut rt, &format!("music-select-track-{i}"));
            assert_eq!(
                actions(&rt.state, None).contains(&Create),
                matches!(i, 2 | 3)
            );
        }
        click(&mut rt, "music-select-track-4");
        key(&mut rt, Key::Command('p'), true);
        assert_eq!(
            rt.state.commands.popup.as_ref().unwrap().rows[0].choice,
            Choice::Command(Create)
        );
        key(&mut rt, Key::Enter, false);
        assert!(rt.state.music.tanda_form.is_some());
        key(&mut rt, Key::Escape, false);
        key(&mut rt, Key::Command('3'), true);
        click(&mut rt, "tanda-88");
        assert_eq!(selection(&rt.state), Some(Item::Tanda(88)));
        assert_eq!(actions(&rt.state, None), [Add, Duplicate, Edit]);
        key(&mut rt, Key::Command('1'), true);
        key(&mut rt, Key::Command('f'), true);
        key(&mut rt, Key::Text(" ".into()), false);
        assert_eq!(rt.state.music.search(Tab::Music).query.text, " ");
    }

    #[test]
    fn palette_search_navigation_and_settings() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("commands.sqlite");
        catalog::seed_user_tracks(&path, &[1, 2, 3]).unwrap();
        let mut rt = rune::App::new(spec())
            .on_key_capture(capture)
            .init(move || App::new(catalog::open(&path)))
            .headless_runtime((900., 680.), rune::Env::default());
        rt.frame(0.);
        key(&mut rt, Key::Command('2'), true);
        assert_eq!(rt.state.active_tab, Tab::Cortinas);
        for (shift, expected) in [(false, Tab::Tandas), (true, Tab::Cortinas)] {
            rt.key(KeyEvent {
                key: Key::Tab,
                mods: Mods {
                    ctrl: true,
                    shift,
                    ..Mods::default()
                },
            });
            rt.frame(0.3);
            assert_eq!(rt.state.active_tab, expected);
        }
        key(&mut rt, Key::Command('p'), true);
        assert!(rt.find("command-search").is_some());
        rt.paste("d:fixture 1");
        rt.frame(0.3);
        let p = rt.state.commands.popup.as_ref().unwrap();
        assert_eq!(p.query.text, "d:fixture 1");
        assert!(matches!(
            p.rows[0].choice,
            Choice::Result(Item::Track(_, Tab::Database))
        ));
        key(&mut rt, Key::Enter, false);
        assert!(rt.state.commands.popup.as_ref().unwrap().item.is_some());
        assert_eq!(
            rt.state.commands.popup.as_ref().unwrap().rows[0].choice,
            Choice::Command(Info)
        );
        key(&mut rt, Key::Escape, false);
        key(&mut rt, Key::Escape, false);
        assert!(rt.state.commands.popup.is_none());
        assert_eq!(rt.state.active_tab, Tab::Cortinas);
        key(&mut rt, Key::Command(','), true);
        for id in ["t-shortcuts", "bind-Palette"] {
            let (x, y) = rt.find(id).unwrap_or_else(|| panic!("{id}"));
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.3);
        }
        assert_eq!(rt.state.commands.capture, Some(Palette));
        key(&mut rt, Key::Command('k'), true);
        let mut app = rt.state;
        let saved = State::load(Some(&app.catalog.as_ref().unwrap().1));
        assert_eq!(saved.bindings[&Palette], Chord::parse("mod+k").unwrap());
        assign(&mut app, Some((Info, Chord::parse("mod+k").ok())));
        assert!(!app.commands.message.is_empty());
        assert_eq!(app.commands.bindings[&Info], Chord::parse("mod+i").unwrap());
        assign(&mut app, Some((Info, None)));
        assert!(!State::load(Some(&app.catalog.as_ref().unwrap().1))
            .bindings
            .contains_key(&Info));
        assign(&mut app, None);
        assert_eq!(app.commands.bindings[&Info], Chord::parse("mod+i").unwrap());
    }
}

fn matches(words: &[String], search: &str) -> bool {
    words.iter().all(|w| {
        search.contains(w)
            || (w.len() >= 6
                && search
                    .split_whitespace()
                    .any(|token| catalog::one_edit_apart(w, token)))
    })
}

fn rows(app: &App, p: &Popup) -> Vec<Row> {
    let Ok((db, _)) = &app.catalog else {
        return vec![];
    };
    let l = app.language();
    let query = p.query.text.trim().to_lowercase();
    let source = SOURCES.into_iter().find(|&t| query.starts_with(prefix(t)));
    let commands = query.starts_with('>');
    let words = catalog::search_words(source.map_or_else(
        || query.trim_start_matches('>'),
        |t| &query[prefix(t).len()..],
    ));
    let mut rows = Vec::new();
    if source.is_none() || p.item.is_some() {
        let mut list = actions(app, p.item);
        if p.item.is_none() && (!query.is_empty() || commands) {
            list.extend([
                Settings, Find, Tab1, Tab2, Tab3, Tab4, Tab5, NextTab, PrevTab, Preview, Back,
                Forward, Previous, Next, Start, Ending, Louder, Quieter,
            ]);
            if selection(app).is_some() {
                list.push(Info);
            }
        }
        for a in list {
            let mut label = a.name(l).to_string();
            if a == Create {
                label = format!(
                    "{} · {} {}",
                    label,
                    app.music.selected_ids().len(),
                    l.tr("tracks", "morceaux", "temas")
                );
            }
            if p.item.is_some() || matches(&words, &catalog::key(&label)) {
                rows.push(Row {
                    label,
                    detail: app.commands.localized(a, l),
                    choice: Choice::Command(a),
                });
            }
        }
        if p.item.is_some() {
            if p.adding.is_some() {
                rows.sort_by_key(|r| r.choice != Choice::Command(Add));
            }
            return rows;
        }
        for (tab, label) in [
            (
                Tab::Music,
                l.tr(
                    "Add a track to Broadcast",
                    "Ajouter un morceau à la diffusion",
                    "Añadir un tema a la difusión",
                ),
            ),
            (
                Tab::Tandas,
                l.tr(
                    "Add a tanda to Broadcast",
                    "Ajouter une tanda à la diffusion",
                    "Añadir una tanda a la difusión",
                ),
            ),
        ] {
            if matches(&words, &catalog::key(label)) {
                rows.push(Row {
                    label: label.into(),
                    detail: tab_label(tab, l).into(),
                    choice: Choice::AddFrom(tab),
                });
            }
        }
        if commands {
            return rows;
        }
        for tab in SOURCES {
            let label = format!(
                "{} · {}",
                l.tr("Search", "Rechercher", "Buscar"),
                tab_label(tab, l)
            );
            if matches(&words, &catalog::key(&label)) {
                rows.push(Row {
                    label,
                    detail: prefix(tab).into(),
                    choice: Choice::Search(tab),
                });
            }
        }
        if words.is_empty() {
            return rows;
        }
    }
    // Keep broad searches cheap while allowing the entire catalogue to be reached.
    let expanded = if p.last.as_ref().is_some_and(|last| last != &p.query.text) {
        0
    } else {
        p.expanded
    };
    let limit = if source.is_some() { 100 + expanded } else { 8 };
    for tab in SOURCES {
        if source.is_some_and(|s| s != tab) {
            continue;
        }
        let detail = tab_label(tab, l);
        let start = rows.len();
        if tab == Tab::Tandas {
            for (id, name, _) in p
                .tandas
                .iter()
                .filter(|(_, _, key)| matches(&words, key))
                .take(limit + 1)
            {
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
            for t in tracks
                .iter()
                .filter(|t| tab == Tab::Database || t.is_cortina == (tab == Tab::Cortinas))
                .filter(|t| t.matches_search(&words) || matches(&words, &t.search))
                .take(limit + 1)
            {
                let artist = t
                    .artist
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .unwrap_or(&t.primary);
                rows.push(Row {
                    label: format!("{} · {} {}", t.title, artist, t.date),
                    detail: detail.into(),
                    choice: Choice::Result(Item::Track(t.id, tab)),
                });
            }
        }
        if rows.len() > start + limit {
            rows.pop();
            rows.push(Row {
                label: l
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
    }
    rows
}

pub(super) fn refresh(app: &mut App) -> bool {
    let Some(p) = app.commands.popup.as_ref() else {
        return false;
    };
    let q = &app.audio.broadcast;
    let transport = Some((
        q.current(),
        matches!(q.transport, Transport::Playing { .. }),
        q.is_paused(),
        q.pause_after,
    ));
    let available =
        matches!(p.item,Some(Item::Track(id,Tab::Database)) if app.discovery_has_file(id));
    if p.last.as_deref() == Some(&p.query.text)
        && p.transport == transport
        && p.available == available
    {
        return false;
    }
    // Never redirect Enter to a new command when playback changes under the cursor.
    let transport_changed = p.last.as_deref() == Some(&p.query.text);
    let previous = p.index.and_then(|i| p.rows.get(i)).map(|r| r.choice);
    let result = rows(app, p);
    let p = app.commands.popup.as_mut().unwrap();
    if p.last.is_some() && !transport_changed {
        p.expanded = 0;
    }
    p.rows = result;
    let availability_changed = p.available != available;
    p.available = available;
    p.transport = transport;
    p.last = Some(p.query.text.clone());
    p.index =
        (!transport_changed && !p.rows.is_empty() && p.rows[0].choice != Choice::Command(Pause))
            .then_some(0);
    if availability_changed && transport_changed {
        p.index = p.rows.iter().position(|r| Some(r.choice) == previous);
    }
    if p.item.is_none() {
        if let Some(choice) = p.previous.take() {
            p.index = p.rows.iter().position(|row| row.choice == choice);
        }
    }
    true
}

fn activate(app: &mut App, choice: Choice, tx: &mut Tx) {
    let Some(p) = app.commands.popup.as_mut() else {
        return;
    };
    match choice {
        Choice::More(tab) => {
            let filter = prefix(tab);
            let at = p.rows.iter().position(|r| r.choice == choice).unwrap_or(0);
            if p.query.text.trim_start().to_lowercase().starts_with(filter) {
                p.expanded += 100;
            } else {
                p.query = TextEdit::new(format!("{filter}{}", p.query.text));
                p.query.focused = true;
            }
            p.last = None;
            refresh(app);
            let p = app.commands.popup.as_mut().unwrap();
            p.index = Some(if p.expanded == 0 { 8 } else { at }).filter(|&i| i < p.rows.len());
            tx.focus("command-search", true);
            return;
        }
        Choice::Search(tab) | Choice::AddFrom(tab) => {
            p.adding = matches!(choice, Choice::AddFrom(_)).then_some(tab);
            p.query = TextEdit::new(prefix(tab));
            p.query.focused = true;
        }
        Choice::Result(item) => {
            p.previous = Some(choice);
            p.item = Some(item);
            p.last = None;
        }
        Choice::Command(a) => {
            let item = p.item.or_else(|| {
                p.index.and_then(|i| match p.rows[i].choice {
                    Choice::Result(item) => Some(item),
                    _ => None,
                })
            });
            if item.is_some() && a != Info && !actions(app, item).contains(&a) {
                return;
            }
            if a != Listen {
                app.commands.popup = None;
                tx.blur();
            }
            run(app, a, item, tx);
            return;
        }
    }
    refresh(app);
    if app
        .commands
        .popup
        .as_ref()
        .is_some_and(|p| p.item.is_none())
    {
        tx.focus("command-search", true);
    }
}

fn popup_key(app: &mut App, e: &KeyEvent, tx: &mut Tx) -> bool {
    refresh(app);
    let shortcut = app.commands.lookup(e, tx);
    let Some(p) = app.commands.popup.as_mut() else {
        return false;
    };
    if let Some(a @ (Listen | Add | Info | Edit | Append | Playlist | Duplicate | Open | Reveal)) =
        shortcut.filter(|_| e.mods.cmd || e.mods.ctrl || e.mods.alt)
    {
        let item = p.item.or_else(|| {
            p.index.and_then(|i| match p.rows[i].choice {
                Choice::Result(item) => Some(item),
                _ => None,
            })
        });
        if !tx.key_repeat() && item.is_some() && (a == Info || actions(app, item).contains(&a)) {
            activate(app, Choice::Command(a), tx);
        }
        return true;
    }
    if shortcut == Some(Palette) && (e.mods.cmd || e.mods.ctrl || e.mods.alt) {
        if !tx.key_repeat() {
            app.commands.popup = None;
        }
        return true;
    }
    if e.mods != Mods::default() {
        return false;
    }
    let n = p.rows.len();
    match e.key {
        Key::Escape => {
            if p.item.take().is_some() {
                p.last = None;
                refresh(app);
                tx.focus_when_shown("command-search", true);
            } else {
                app.commands.popup = None;
            }
        }
        Key::Up | Key::Down if n > 0 => {
            p.index = Some(if e.key == Key::Up {
                (p.index.unwrap_or(0) + n - 1) % n
            } else {
                p.index.map_or(0, |i| (i + 1) % n)
            });
        }
        Key::Enter => {
            if !tx.key_repeat() {
                if let Some(i) = p.index {
                    let choice = p.rows[i].choice;
                    activate(app, choice, tx);
                }
            }
        }
        _ => return false,
    }
    true
}

fn availability(app: &App, id: i64) -> &'static str {
    let l = app.language();
    if app.discovery_files.is_none() {
        l.tr("Checking", "Vérification", "Verificando")
    } else if app.discovery_has_file(id) {
        l.tr("In library", "En bibliothèque", "En biblioteca")
    } else {
        l.tr(
            "Not in library",
            "Absent de la bibliothèque",
            "Fuera de la biblioteca",
        )
    }
}

pub(super) fn palette(app: &App, size: Option<[f32; 2]>, layers: &mut Vec<El>) {
    if let Some(id) = app.commands.details {
        if let Some(t) = app
            .catalog
            .as_ref()
            .ok()
            .and_then(|(db, _)| db.find_track(id))
        {
            let l = app.language();
            let k = &app.dialog_kit();
            let mut body = col().padding(16.).gap(10.);
            for value in [
                t.primary.clone(),
                t.singer_credit(l),
                t.track_type.clone(),
                t.date.clone(),
                t.tags.join(" · "),
            ] {
                if !value.is_empty() {
                    body = body.child(copy(value, k));
                }
            }
            Dialog::new("command-info", &t.title)
                .open(true)
                .fit()
                .width(480.)
                .close_label(l.close())
                .child(body)
                .on_close(|app: &mut App| app.commands.details = None)
                .build(k, layers);
            app.commands.blocked.set(true);
            return;
        }
    }
    let Some(p) = &app.commands.popup else { return };
    let l = app.language();
    let mut surface = app.dialog_kit();
    let base = surface.c.layer_01;
    surface.c.layer_01 = base.alpha(0.94);
    let k = &surface;
    let [width, height] = size.unwrap_or([640., 480.]);
    let count = (((height - 242.) / 40.) as usize).clamp(4, 10);
    let start = p.index.unwrap_or(0).saturating_sub(count - 1);
    let header = row()
        .key("command-header")
        .center_y()
        .gap(12.)
        .pb(6.)
        .child(
            text(Palette.name(l))
                .font(TextStyle::new(21., 670.))
                .color(k.c.text_base)
                .grow(1.)
                .min_w(0.)
                .shrink()
                .truncate(),
        )
        .child(
            text(app.commands.localized(Palette, l))
                .font(k.ty.body_medium)
                .color(k.c.text_muted),
        )
        .child(
            IconButton::new(k.glyph.close)
                .label(l.close())
                .help(l.close())
                .variant(IconButtonVariant::Ghost)
                .on_press(|app: &mut App| app.commands.popup = None)
                .build(k)
                .key("command-close"),
        );
    let mut body = col()
        .backdrop_blur(5.0)
        .radius(8.)
        .padding(16.)
        .gap(4.)
        .child(header);
    let lead = row()
        .key("command-lead")
        .center_y()
        .gap(10.)
        .pb(6.)
        .children(app.logo.iter().map(|logo| {
            el().key("command-logo")
                .size(44., 44.)
                .pixels_fit(logo.pixels(), SurfaceFit::Fill)
                .a11y_hidden()
        }));
    if let Some(item) = p.item {
        let label = match item {
            Item::Track(id, _) => app
                .catalog
                .as_ref()
                .ok()
                .and_then(|(db, _)| db.find_track(id))
                .map(|t| t.title.as_str()),
            Item::Tanda(id) => p.tandas.iter().find(|t| t.0 == id).map(|t| t.1.as_str()),
        };
        body = body.child(
            lead.child(
                text(label.unwrap_or(""))
                    .font(TextStyle::new(17., 620.))
                    .color(k.c.text_base)
                    .grow(1.)
                    .shrink()
                    .min_w(0.)
                    .truncate_fade(),
            )
            .children(match item {
                Item::Track(id, Tab::Database) => Some(
                    text(availability(app, id))
                        .font(k.ty.ui)
                        .color(k.c.text_muted),
                ),
                _ => None,
            }),
        );
    } else {
        body = body.child(
            lead.child(
                search_bar(
                    app,
                    "command-search",
                    &p.query,
                    Palette.name(l),
                    l.tr(
                        "Track, tanda or command",
                        "Morceau, tanda ou commande",
                        "Tema, tanda o comando",
                    ),
                    |app| &mut app.commands.popup.as_mut().unwrap().query,
                )
                .grow(1.)
                .min_w(0.)
                .shrink(),
            ),
        );
    }
    if p.rows.is_empty() {
        body = body
            .child(copy(l.tr("No results", "Aucun résultat", "Sin resultados"), k).padding(10.));
    }
    for (i, r) in p.rows.iter().enumerate().skip(start).take(count) {
        let active = p.index == Some(i);
        let choice = r.choice;
        let color = if choice == Choice::Command(Pause) {
            k.c.danger.fg
        } else {
            k.c.text_base
        };
        let detail = match choice {
            Choice::Result(Item::Track(id, Tab::Database))
                if p.query
                    .text
                    .trim_start()
                    .get(..2)
                    .is_some_and(|s| s.eq_ignore_ascii_case("d:")) =>
            {
                availability(app, id).into()
            }
            Choice::Result(Item::Track(id, Tab::Database)) => {
                format!("{} · {}", r.detail, availability(app, id))
            }
            _ => r.detail.clone(),
        };
        let line = row()
            .key(format!("command-{i}"))
            .role("button")
            .label(&r.label)
            .h(36.)
            .center_y()
            .gap(10.)
            .px(10.)
            .radius(6.)
            .cursor(Cursor::Pointer)
            .child(
                text(&r.label)
                    .font(k.ty.body_medium)
                    .color(color)
                    .min_w(0.)
                    .grow(1.)
                    .shrink()
                    .truncate_fade(),
            )
            .child(text(detail).font(k.ty.ui).color(k.c.text_muted))
            .on_press(move |app: &mut App, tx: &mut Tx| {
                if choice == Choice::Command(Pause) {
                    if let Some(p) = &mut app.commands.popup {
                        p.index = Some(i);
                    }
                } else {
                    activate(app, choice, tx);
                }
            });
        body = body.child(if active {
            line.fill(base.mix(k.c.border_focus, 0.09))
                .border(1., k.c.border_focus)
        } else {
            line
        });
    }
    let hint = if p
        .index
        .is_some_and(|i| p.rows[i].choice == Choice::Command(Pause))
    {
        l.tr(
            "Enter to pause Broadcast now",
            "Entrée pour mettre la diffusion en pause maintenant",
            "Intro para pausar la difusión ahora",
        )
    } else {
        l.tr(
            "↑ ↓ Navigate    ↵ Select    Esc Back",
            "↑ ↓ Naviguer    ↵ Valider    Échap Retour",
            "↑ ↓ Navegar    ↵ Elegir    Esc Volver",
        )
    };
    if let Some(Choice::Result(item)) = p.index.map(|i| p.rows[i].choice) {
        let allowed = actions(app, Some(item));
        let hints = [Listen, Info, Add]
            .into_iter()
            .filter_map(|a| {
                let key = app.commands.localized(a, l);
                if key.is_empty() || (a != Info && !allowed.contains(&a)) {
                    return None;
                }
                let name = if a == Listen {
                    l.tr("Preview", "Préécouter", "Escuchar")
                } else {
                    a.name(l)
                };
                Some(format!("{key} {name}"))
            })
            .collect::<Vec<_>>()
            .join("     ");
        body = body.child(copy(hints, k).key("command-hints"));
    }
    body = body.child(app.divider(k, Divider::horizontal())).child(
        row()
            .key("command-navigation")
            .w_full()
            .center_y()
            .gap(8.)
            .child(
                text(hint)
                    .font(k.ty.ui)
                    .color(k.c.text_muted)
                    .grow(1.)
                    .min_w(0.)
                    .shrink()
                    .truncate(),
            )
            .children((p.rows.len() > count).then(|| page_button(k, l, false, count)))
            .child(
                text(format!(
                    "{} / {}",
                    p.index.map_or(0, |i| i + 1),
                    p.rows.len()
                ))
                .key("command-count")
                .font(k.ty.ui)
                .color(k.c.text_muted),
            )
            .children((p.rows.len() > count).then(|| page_button(k, l, true, count))),
    );
    Dialog::new("commands", Palette.name(l))
        .open(true)
        .header(false)
        .fit()
        .width((width - 44.).min(690.))
        .close_label(l.close())
        .child(body)
        .on_close(|app: &mut App| app.commands.popup = None)
        .build(k, layers);
}

fn page_button(k: &Kit, l: Language, forward: bool, count: usize) -> El {
    let label = if forward {
        l.tr("Next page", "Page suivante", "Página siguiente")
    } else {
        l.tr("Previous page", "Page précédente", "Página anterior")
    };
    Button::new(if forward { "↓" } else { "↑" })
        .on_press_tx(move |app: &mut App, tx| {
            if let Some(p) = &mut app.commands.popup {
                let index = p.index.unwrap_or(0);
                p.index = Some(if forward {
                    (index + count).min(p.rows.len().saturating_sub(1))
                } else {
                    index.saturating_sub(count)
                });
                if p.item.is_none() {
                    tx.focus("command-search", true);
                }
            }
        })
        .build(k)
        .help(label)
        .label(label)
        .key(if forward {
            "command-next"
        } else {
            "command-previous"
        })
}
