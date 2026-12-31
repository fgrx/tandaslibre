use super::*;
use crate::{
    broadcast::{self, Transport},
    tandas,
};
use rune::{Chord, KeyPlatform, Keybind};
use serde::{Deserialize, Serialize};
mod library;
mod navigation;
mod view;
use library::*;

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
            pub(crate) fn name(self,l:Language)->&'static str { match self { $(Self::$name=>l.tr($en,$fr,$es),)* } }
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
    Sidebar,"mod+b","Toggle sidebar focus","Accéder au menu latéral ou revenir à la liste","Ir al panel lateral o volver a la lista";
    Preview,"space","Play / pause preview","Lecture / pause de la préécoute","Reproducir / pausar preescucha";
    Listen,"alt+space","Preview in palette","Préécouter dans la palette","Preescuchar en la paleta";
    Mark,"alt+enter","Select track in palette","Sélectionner dans la palette","Seleccionar en la paleta";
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
    AutoTanda,"","Automatically add a saved tanda to the end of the ball","Ajouter automatiquement une tanda existante à la fin du bal","Añadir automáticamente una tanda guardada al final del baile";
    AutoCortina,"","Automatically add a cortina to the end of the ball","Ajouter automatiquement une cortina à la fin du bal","Añadir automáticamente una cortina al final del baile";
    GenerateAtEnd,"","Automatically generate a tanda at the end of the ball","Générer automatiquement une tanda à la fin du bal","Generar automáticamente una tanda al final del baile";
    GenerateTanda,"","Automatically generate a tanda","Générer automatiquement une tanda","Generar automáticamente una tanda";
    GenerateFromTrack,"","Generate a tanda from the selected track","Générer une tanda à partir du morceau sélectionné","Generar una tanda a partir del tema seleccionado";
    Add,"mod+enter","Add to Broadcast","Ajouter à la diffusion","Añadir a la difusión";
    Playlist,"mod+shift+p","Add to playlist","Ajouter à une playlist","Añadir a una playlist";
    SelectionPlaylist,"","Create playlist from selection","Créer une playlist avec la sélection","Crear una playlist con la selección";
    NewTangoPlaylist,"","Create a tango playlist","Créer une playlist de tangos","Crear una playlist de tangos";
    NewCortinaPlaylist,"","Create a cortina playlist","Créer une playlist de cortinas","Crear una playlist de cortinas";
    Duplicate,"mod+d","Duplicate tanda","Dupliquer la tanda","Duplicar la tanda";
    Reveal,"mod+shift+r","Show file","Afficher le fichier","Mostrar archivo";
    DeleteTrack,"","Delete track and file","Supprimer le morceau et son fichier","Eliminar el tema y su archivo";
    DeleteSelection,"","Delete tracks and files","Supprimer les morceaux et leurs fichiers","Eliminar los temas y sus archivos";
    SelectAll,"mod+a","Select all","Tout sélectionner","Seleccionar todo";
    Clear,"mod+shift+a","Deselect all","Tout désélectionner","Deseleccionar todo";
    Pause,"","Pause now","Mettre en pause maintenant","Pausar ahora";
    BroadcastPrevious,"","Broadcast: previous track","Diffusion : piste précédente","Difusión: tema anterior";
    BroadcastStop,"","Stop broadcast","Arrêter la diffusion","Detener la difusión";
    BroadcastStart,"","Start broadcast","Lancer la diffusion","Iniciar la difusión";
    BroadcastNext,"","Broadcast: next track","Diffusion : piste suivante","Difusión: tema siguiente";
    BroadcastFade,"","Broadcast: fade to next track","Diffusion : piste suivante avec fondu","Difusión: tema siguiente con fundido";
    After,"","Pause at end of track","Pause à la fin du morceau","Pausa al final del tema";
    Cancel,"","Cancel scheduled pause","Annuler la pause programmée","Cancelar pausa programada";
    Resume,"","Resume broadcast","Reprendre la diffusion","Reanudar la difusión";
    TandaEnd,"","Pause at end of tanda","Pause à la fin de la tanda","Pausa al final de la tanda";
    Current,"","Show current track","Afficher le morceau en cours","Mostrar tema actual";
    Screen,"","Toggle secondary display","Ouvrir ou fermer l’écran secondaire","Alternar pantalla secundaria";
    Karaoke,"","Toggle karaoke","Activer ou désactiver le karaoké","Alternar karaoke";
    Insert,"","Add after next tanda","Ajouter après la prochaine tanda","Añadir después de la próxima tanda";
    Edit,"","Edit tanda","Modifier la tanda","Modificar la tanda";
    MoveTanda,"","Move or add to a folder","Déplacer ou ajouter à un dossier","Mover o añadir a una carpeta";
    ManageFolders,"","Manage tanda folders","Gérer les dossiers de la tanda","Gestionar carpetas de la tanda";
    RateTanda,"","Rate tanda","Noter la tanda","Puntuar la tanda";
    TandaDetails,"","Toggle tanda details","Afficher ou masquer les détails de la tanda","Mostrar u ocultar detalles de la tanda";
    DeleteTanda,"","Delete tanda","Supprimer la tanda","Eliminar la tanda";
    RemoveTanda,"","Remove tanda from Broadcast","Retirer la tanda de la diffusion","Quitar la tanda de la difusión";
    RemoveTrack,"","Remove track from Broadcast","Retirer le morceau de la diffusion","Quitar el tema de la difusión";
    SaveTanda,"","Save tanda","Enregistrer la tanda","Guardar la tanda";
    Append,"","Add to a tanda","Ajouter à une tanda","Añadir a una tanda";
    Open,"","Open in tab","Ouvrir dans l’onglet","Abrir en la pestaña";
}
use Action::*;

impl Action {
    fn needs_confirmation(self) -> bool {
        matches!(
            self,
            Pause | BroadcastPrevious | BroadcastStop | BroadcastStart | BroadcastNext | BroadcastFade
        )
    }
}

const STORE: &str = "keyboard_shortcuts_v1";
#[derive(Default)]
pub(crate) struct State {
    prefs: Preferences,
    pub(super) blocked: Cell<bool>,
    bindings: HashMap<Action, Chord>,
    capture: Option<Action>,
    pub(crate) message: String,
    filter: TextEdit,
    popup: Option<Popup>,
    details: Option<i64>,
    pub(crate) tanda: Option<i64>,
    pub(crate) tanda_grid: std::cell::RefCell<(Vec<i64>, usize)>,
    pub(crate) tanda_column_by_index: std::cell::RefCell<Vec<usize>>,
    pub(crate) queue_card: Option<i64>,
    pub(crate) queue_track: Option<i64>,
    pub(crate) track_range: Option<navigation::TrackRange>,
    pub(super) discovery_track: Option<i64>,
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
        // Existing custom shortcuts take priority over new defaults.
        for action in [Mark, Sidebar] {
            if !saved.contains_key(&action)
                && bindings.iter().any(|(&a, c)| {
                    a != action && c.same_keys(&bindings[&action], KeyPlatform::current())
                })
            {
                bindings.remove(&action);
            }
        }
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
            prefs: Preferences::load(s),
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
            && (!(a.needs_confirmation() || matches!(a, Listen | Mark))
                || e.mods.cmd || e.mods.ctrl || e.mods.alt)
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

pub(crate) fn reorder_shortcut(e: &KeyEvent) -> bool {
    matches!(e.key, Key::Up | Key::Down)
        && !e.mods.shift && !e.mods.alt
        && if cfg!(target_os = "macos") {
            e.mods.cmd && !e.mods.ctrl
        } else {
            e.mods.ctrl || e.mods.cmd
        }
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
    // Text fields can consume the chord before it reaches the dialog.
    if tx.focus_within("tanda-search") && tandas::navigate_previews(app, e, tx) {
        return true;
    }
    if app.commands.blocked.get() && tx.text_focused() && (e.mods.cmd || e.mods.ctrl) {
        if tx.focus_within("tanda-edit-panel") {
            return focus_section(app, e, tx, "tanda-edit-tabs");
        }
        if tx.focus_within("music-track-edit-dialog") {
            return focus_section(app, e, tx, "track-settings-tabs");
        }
    }
    if !app.commands.blocked.get() && app.commands.popup.is_some() {
        return popup_key(app, e, tx);
    }
    // Let Space preview the selected row before a focused checkbox toggles it.
    if !tx.text_focused() && app.open_select.is_none() && !app.audio.organization_open()
        && (tx.focused().is_none() || navigation::focused_tanda_track(tx).is_some()
            || tx.focused().is_some_and(|k| k.starts_with("music-select-track-") || k == "broadcast-select-track"))
        && app.commands.lookup(e, tx) == Some(Preview)
    {
        return page(app, e, tx);
    }
    if e.mods == Mods::default()
        && !app.commands.blocked.get()
        && app.open_select.is_none()
        && app.track_import.is_none()
        && !app.audio.organization_open()
        && !crate::audio_ui::folders::required(app)
        && navigation::handle(app, &e.key, tx)
    {
        return true;
    }
    if matches!(e.key, Key::Up | Key::Down)
        && !app.commands.blocked.get()
        && !tx.text_focused()
        && app.open_select.is_none()
        && app.track_import.is_none()
        && !app.audio.organization_open()
        && !crate::audio_ui::folders::required(app)
    {
        if e.mods == (Mods { shift: true, ..Default::default() }) {
            return navigation::extend_selection(app, e.key == Key::Down, tx);
        }
        if reorder_shortcut(e) && app.commands.lookup(e, tx).is_none() {
            return navigation::move_selection(app, e.key == Key::Down, tx);
        }
    }
    // Handle navigation before a focused field or native focus traversal
    // consumes the chord. Leave normal text editing to the focused control.
    if (e.mods.cmd || e.mods.ctrl) && !crate::audio_ui::folders::required(app) {
        return global(app, e, tx);
    }
    false
}

pub(crate) fn editor_sidebar(app: &App, e: &KeyEvent, tx: &mut Tx, tabs: &str, panel: &str) -> bool {
    let target = if tx.focus_within(tabs) { panel } else { tabs };
    focus_section(app, e, tx, target)
}

fn focus_section(app: &App, e: &KeyEvent, tx: &mut Tx, target: &str) -> bool {
    if app.commands.lookup(e, tx) != Some(Sidebar)
        || (tx.text_focused() && !e.mods.cmd && !e.mods.ctrl)
    {
        return false;
    }
    if !tx.key_repeat() {
        if target == "tanda-edit-panel" && tandas::focus_first_preview(app, tx) {
            return true;
        }
        tx.focus_next_in(target, true);
    }
    true
}

pub(super) fn global(app: &mut App, e: &KeyEvent, tx: &mut Tx) -> bool {
    if app.commands.blocked.get() || app.commands.popup.is_some() {
        return false;
    }
    if app.track_import.is_some() || app.audio.organization_open() || app.catalog.is_err() {
        return false;
    }
    if let Some(
        a @ (Palette | Settings | Find | Sidebar | Create | NewTangoPlaylist | NewCortinaPlaylist | Tab1
        | Tab2 | Tab3 | Tab4 | Tab5 | NextTab | PrevTab),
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
            .filter(|id| app.commands.tanda_grid.borrow().0.contains(id))
            .map(Item::Tanda);
    }
    if app.active_tab == Tab::Database && !app.gallery_active() {
        return app.commands.discovery_track.map(|id| Item::Track(id, Tab::Database));
    }
    if app.active_tab.is_music_library() {
        if let [id] = app.music.selected_ids().as_slice() {
            return Some(Item::Track(*id, app.active_tab));
        }
    }
    None
}

fn run(app: &mut App, a: Action, item: Option<Item>, tx: &mut Tx) {
    if a == Preview && item.is_none() {
        match app.active_tab {
            Tab::Tandas => {
                let selected = navigation::focused_tanda_track(tx).and_then(|(id, index)| {
                    Some((id, *tandas::track_order(app, Some(id))?.get(index)?))
                }).or_else(|| {
                    let checked = app.music.tanda_selection.borrow();
                    (checked.len() == 1).then(|| *checked.iter().next().unwrap())
                });
                if let Some((id, track)) = selected {
                    tandas::preview_saved_track(app, id, track);
                    return;
                }
            }
            Tab::Broadcast => {
                let queue = &app.audio.broadcast;
                let selected = app.commands.queue_track.or_else(|| {
                    app.commands.queue_card.filter(|&id| queue.entries.iter().any(|e| e.id == id && e.cortina))
                }).or_else(|| {
                    (queue.selected.len() == 1).then(|| *queue.selected.iter().next().unwrap())
                });
                if let Some(id) = selected {
                    broadcast_ui::preview_entry(app, id);
                    return;
                }
            }
            _ => {}
        }
    }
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
        Sidebar => navigation::toggle_sidebar(tab, tx),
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
        SelectionPlaylist if tab.is_music_library() => {
            music_ui::create_playlist_with_tracks(app, app.music.selected_ids(), tab);
        }
        NewTangoPlaylist | NewCortinaPlaylist => {
            app.select_tab(if a == NewTangoPlaylist {
                Tab::Music
            } else {
                Tab::Cortinas
            });
            app.music.new_playlist();
            tx.focus_when_shown("music-edit-name", true);
        }
        Clear => {
            app.commands.track_range = None;
            app.audio.broadcast.selected.clear();
            app.commands.tanda = None;
            if app.commands.discovery_track.take().is_some() {
                app.results_revision += 1;
            }
            app.commands.queue_card = None;
            app.commands.queue_track = None;
            app.music.clear_selection();
        }
        RemoveTanda | RemoveTrack | SaveTanda if tab == Tab::Broadcast => {
            navigation::queue_command(app, a);
        }
        AutoTanda | AutoCortina | GenerateAtEnd => {
            use crate::ball::suggestion::Kind;
            let target = broadcast::QueueTarget::End;
            app.select_tab(Tab::Broadcast);
            let kind = if a == AutoCortina {
                app.audio.broadcast.cortina_picker = Some(target);
                Kind::Cortina
            } else {
                let title = broadcast_ui::graph::insertion_label(app.language(), false);
                tandas::pick_for_broadcast(app, target, title, tx);
                if a == AutoTanda { Kind::Saved } else { Kind::Generate }
            };
            kind.start(app, target);
        }
        GenerateTanda => tandas::generate_automatic(app, None),
        GenerateFromTrack => {
            if let Some(id) = generation_track(app, item) {
                tandas::generate_automatic(app, Some(id));
            }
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
        BroadcastStart if matches!(q.transport, Transport::Idle) && !q.entries.is_empty() => {
            q.start(s, tx)
        }
        BroadcastStop if !matches!(q.transport, Transport::Idle) => q.stop(),
        BroadcastPrevious => q.play_previous(s, tx),
        BroadcastNext | BroadcastFade if q.can_skip(a == BroadcastFade) => {
            q.skip(s, a == BroadcastFade, Instant::now(), tx)
        }
        Pause if playing || matches!(q.transport, Transport::Waiting(_)) => {
            q.toggle_pause(Instant::now(), tx)
        }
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
        DeleteSelection if item.is_none() && (tab.is_music_library() || tab == Tab::Tandas) => {
            music_ui::confirm_selection_deletion(app)
        }
        Playlist
            if item.is_none() && tab.is_music_library() && !app.music.selected_ids().is_empty() =>
        {
            app.music.choose_playlist(None)
        }
        _ => match item.or_else(|| selection(app)) {
            Some(Item::Tanda(id)) => {
                if item.is_some()
                    && matches!(a, MoveTanda | ManageFolders | RateTanda | TandaDetails | DeleteTanda)
                {
                    if tab != Tab::Tandas || !app.commands.tanda_grid.borrow().0.contains(&id) {
                        tandas::show_result(app, id, tx);
                    } else {
                        app.commands.tanda = Some(id);
                        tx.scroll_into_view(format!("tanda-{id}"));
                    }
                }
                match a {
                    Preview | Listen => tandas::preview_tanda(app, id),
                    Edit | Info => tandas::open_edit(app, id),
                    Duplicate => tandas::duplicate(app, id),
                    DeleteTanda => tandas::request_card_delete(app, id),
                    MoveTanda => tandas::folders::move_card(app, id),
                    ManageFolders => tandas::folders::manage_card(app, id),
                    RateTanda => tx.focus_when_shown_in(format!("tanda-{id}"), "star-1", true),
                    TandaDetails => tandas::toggle_details(app, id),
                    Add => tandas::enqueue_tanda(app, id, broadcast::QueueTarget::End),
                    Open => tandas::show_result(app, id, tx),
                    _ => {}
                }
            }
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
                    DeleteTrack if source.is_music_library() => {
                        if let Some(path) = t.file_path.as_ref().filter(|path| path.is_absolute()) {
                            music_ui::prepare_track_deletion(app, vec![(id, path.clone())]);
                        }
                    }
                    Info if db.music_tracks.iter().any(|t| t.id == id && t.is_local) => {
                        crate::track_edit::open(app, id)
                    }
                    Info => app.commands.details = Some(id),
                    Playlist => {
                        music_ui::load_playlists(app);
                        if item.is_some() {
                            app.music.choose_palette_playlist(vec![id]);
                        } else {
                            app.music.choose_playlist(Some(id));
                        }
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
    Recall(usize),
    Complete(&'static str),
    Command(Action),
    AddFrom(Tab),
    More(Tab),
    Result(Item),
}
impl Choice {
    fn needs_confirmation(self) -> bool {
        matches!(self, Self::Command(a) if a.needs_confirmation())
    }
}
struct Row {
    label: String,
    detail: String,
    choice: Choice,
}
#[derive(Default)]
struct Popup {
    hover: Option<usize>,
    basket: Vec<i64>,
    range: Option<(usize, Vec<i64>)>,
    played: HashMap<i64, (i64, String)>,
    clock: Option<(Instant, u64)>,
    past_titles: HashSet<String>,
    unavailable: HashSet<i64>,
    tracks: HashMap<i64, usize>,
    discovery: HashMap<i64, usize>,
    duration_revision: u64,
    file_count: Option<usize>,
    like_count: usize,
    scroll_id: usize,
    available: bool,
    query: TextEdit,
    last: Option<String>,
    rows: Vec<Row>,
    index: Option<usize>,
    item: Option<Item>,
    append: Option<AppendTarget>,
    adding: Option<Tab>,
    expanded: usize,
    previous: Option<Choice>,
    transport: Option<(Option<i64>, bool, bool, Option<i64>, bool, bool)>,
    tandas: Vec<(i64, String, String)>,
}

struct AppendTarget {
    track: i64,
    query: TextEdit,
    item: Option<Item>,
    selected: Option<Choice>,
    expanded: usize,
}

fn open(app: &mut App, tx: &mut Tx) {
    // Recheck paths on the existing worker, including when another tab is open.
    app.discovery_files = None;
    if app.active_tab != Tab::Tandas {
        tandas::load(app);
    }
    let l = app.language();
    let mut popup = Popup::default();
    if let Ok((db, s)) = &app.catalog {
        popup.played = play_history(s);
        popup.clock =
            s.db.query_row("SELECT unixepoch('now','localtime')", [], |row| row.get(0))
                .ok()
                .map(|time| (Instant::now(), time));
        popup.tracks = db
            .music_tracks
            .iter()
            .enumerate()
            .map(|(i, t)| (t.id, i))
            .collect();
        popup.discovery = db
            .tracks
            .iter()
            .enumerate()
            .map(|(i, t)| (t.id, i))
            .collect();
    }
    popup.tandas = app.music.tandas.iter().map(|t| t.command_item(l)).collect();
    popup.past_titles = app
        .audio
        .broadcast
        .history
        .sets
        .iter()
        .flat_map(|(_, set)| set.tracks.iter())
        .flat_map(|t| std::iter::once(t.title.as_str()).chain(t.unsplit_title.as_deref()))
        .map(catalog::key)
        .collect();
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
const CATEGORIES: [Option<Tab>; 6] = [
    None,
    Some(Tab::Music),
    Some(Tab::Tandas),
    Some(Tab::Cortinas),
    Some(Tab::Database),
    Some(Tab::Broadcast),
];

fn select_category(app: &mut App, category: Option<Tab>, tx: &mut Tx) {
    let Some(p) = &mut app.commands.popup else {
        return;
    };
    let code = category.map(prefix).unwrap_or("");
    p.query = TextEdit::new(format!("{code}{}", split(&p.query.text).1));
    p.adding = None;
    refresh(app);
    tx.focus("command-search", true);
}

fn tanda_actions(app: &App, id: i64, mut actions: Vec<Action>) -> Vec<Action> {
    actions.extend([MoveTanda, ManageFolders, RateTanda]);
    if tandas::has_details(app, id) {
        actions.push(TandaDetails);
    }
    actions.push(DeleteTanda);
    actions
}

fn generation_track(app: &App, item: Option<Item>) -> Option<i64> {
    let id = match (item, app.active_tab) {
        (Some(item), _) => local_id(app, Choice::Result(item))?,
        (None, Tab::Broadcast) => {
            let queue = &app.audio.broadcast;
            let entry = match queue.selected.len() {
                0 => app.commands.queue_track?,
                1 => *queue.selected.iter().next()?,
                _ => return None,
            };
            queue.entries.iter().find(|e| e.id == entry && !e.cortina)?.track
        }
        (None, Tab::Tandas) => {
            let checked = app.music.tanda_selection.borrow();
            if checked.len() != 1 {
                return None;
            }
            checked.iter().next()?.1
        }
        (None, _) => local_id(app, Choice::Result(selection(app)?))?,
    };
    let (catalog, _) = app.catalog.as_ref().ok()?;
    let track = match &app.commands.popup {
        Some(p) => p.track(catalog, id, Tab::Music),
        None => catalog.music_tracks.iter().find(|t| t.id == id),
    }?;
    tandas::generation_eligible(track).then_some(id)
}

fn actions(app: &App, item: Option<Item>) -> Vec<Action> {
    if let Some(item) = item {
        let mut list = match item {
            Item::Tanda(id) => tanda_actions(app, id, vec![Listen, Add, Edit, Duplicate, Open]),
            Item::Track(id, tab @ (Tab::Music | Tab::Cortinas)) => {
                let mut list = vec![Listen, Add, Info];
                if tab == Tab::Music {
                    list.push(Append);
                }
                list.extend([Playlist, Reveal, Open]);
                if app.catalog.as_ref().ok()
                    .and_then(|(db, _)| app.commands.popup.as_ref()?.track(db, id, tab))
                    .is_some_and(music_ui::has_absolute_file)
                {
                    list.push(DeleteTrack);
                }
                list
            }
            Item::Track(id, Tab::Database) if app.discovery_has_file(id) => {
                vec![Listen, Add, Append, Info, Open]
            }
            Item::Track(_, _) => vec![Info, Open],
        };
        if generation_track(app, Some(item)).is_some() {
            list.push(GenerateFromTrack);
        }
        return list;
    }
    let mut list = Vec::new();
    match selection(app) {
        Some(Item::Tanda(id)) => {
            list = tanda_actions(app, id, vec![Add, Duplicate, Edit, Listen]);
        }
        Some(Item::Track(id, Tab::Database)) => {
            if app.discovery_has_file(id) {
                list.extend([Add, Listen, Append]);
            }
            list.push(Info);
        }
        Some(Item::Track(_, Tab::Cortinas)) => {
            if app.audio.broadcast.after_next_tanda().is_some() {
                list.push(Insert);
            }
            list.push(Add);
        }
        Some(Item::Track(_, Tab::Music)) => list.extend([Add, Append]),
        Some(Item::Track(..)) => list.push(Add),
        None if app.active_tab == Tab::Music && matches!(app.music.selected_ids().len(), 3 | 4) => {
            list.push(Create)
        }
        _ => {}
    }
    if generation_track(app, None).is_some() {
        list.push(GenerateFromTrack);
    }
    if app.active_tab == Tab::Broadcast {
        list.extend(navigation::queue_actions(app));
    }
    if app.active_tab.is_music_library() && !app.music.selected_ids().is_empty() {
        list.extend([Playlist, SelectionPlaylist]);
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
        if q.tanda_end().is_some() {
            list.push(TandaEnd);
        }
        list.push(Current);
        if q.pause_after.is_some() {
            list.push(Cancel);
        }
    } else if q.is_paused() {
        list.push(Resume);
    } else if matches!(q.transport, Transport::Waiting(_)) {
        list.push(Pause);
    }
    if matches!(q.transport, Transport::Idle) {
        if !q.entries.is_empty() {
            list.push(BroadcastStart);
        }
    } else {
        if q.previous().is_some() {
            list.push(BroadcastPrevious);
        }
        list.push(BroadcastStop);
        if q.can_skip(false) {
            list.push(BroadcastNext);
            if q.can_skip(true) {
                list.push(BroadcastFade);
            }
        }
    }
    list.extend([AutoTanda, AutoCortina, GenerateAtEnd, GenerateTanda]);
    list
}

#[cfg(test)]
mod tests {
    use super::*;
    fn palette_runtime(size: (f32, f32)) -> (tempfile::TempDir, rune::Runtime<App>) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("palette.sqlite");
        catalog::seed_user_tracks(&path, &[1, 2, 3, 4, 5]).unwrap();
        let (_, s) = catalog::open(&path).unwrap();
        s.db.execute_batch(
            "UPDATE tracks SET is_local=1,is_cortina=0 WHERE id BETWEEN 1 AND 5;
        UPDATE tracks SET last_played_at=CURRENT_TIMESTAMP WHERE id=2;",
        )
        .unwrap();
        let mut rt = rune::App::new(spec())
            .on_key_capture(capture)
            .init(move || App::new(catalog::open(&path)))
            .headless_runtime(size, rune::Env::default());
        rt.frame(0.);
        key(&mut rt, Key::Command('p'), true);
        (dir, rt)
    }

    #[test]
    fn palette_ball_commands_preview_before_appending() {
        for action in [AutoTanda, AutoCortina, GenerateAtEnd] {
            let (_dir, mut rt) = palette_runtime((640., 480.));
            let p = rt.state.commands.popup.as_ref().unwrap();
            assert!(p.rows.iter().any(|r| r.choice == Choice::Command(action)));
            rt.update(|app, tx| activate(app, Choice::Command(action), tx));
            rt.frame(0.3);
            assert!(rt.state.commands.popup.is_none());
            assert!(rt.find("suggest-details").is_some(), "{action:?}");
            assert!(rt.state.audio.broadcast.entries.is_empty());
            if action == AutoCortina {
                assert_eq!(rt.state.audio.broadcast.cortina_picker, Some(broadcast::QueueTarget::End));
            } else {
                assert!(rt.state.music.add_to_tanda.is_some());
            }
        }
    }

    #[test]
    fn palette_generates_drafts_from_a_single_track_or_automatically() {
        for action in [GenerateTanda, GenerateFromTrack] {
            let (_dir, mut rt) = palette_runtime((640., 480.));
            rt.update(|app, tx| {
                assert!(!actions(app, None).contains(&GenerateFromTrack));
                let item = Item::Track(1, Tab::Music);
                assert!(actions(app, Some(item)).contains(&GenerateFromTrack));
                let p = app.commands.popup.as_mut().unwrap();
                if action == GenerateFromTrack {
                    p.basket = vec![1];
                    p.last = None;
                    refresh(app);
                }
                let p = app.commands.popup.as_ref().unwrap();
                assert!(p.rows.iter().any(|r| r.choice == Choice::Command(action)));
                activate(app, Choice::Command(action), tx);
            });
            rt.frame(0.3);
            assert!(rt.state.music.tanda_form.is_some(), "{action:?}");
            assert!(rt.state.audio.broadcast.entries.is_empty());
        }
    }

    #[test]
    fn palette_append_search_back_and_confirm() {
        let (_dir, mut rt) = palette_runtime((640., 480.));
        key(&mut rt, Key::Escape, false);
        rt.state.catalog.as_ref().unwrap().1.db.execute_batch(
            "BEGIN;
             INSERT INTO tandas(id,title,primary_orchestra_id,musical_type_id)
             VALUES(88,'Destino',1,1),(89,'Completa',1,1);
             INSERT INTO tanda_tracks(tanda_id,position,track_id)
             VALUES(88,1,1),(89,1,1),(89,2,2),(89,3,3),(89,4,4),(89,5,5);
             COMMIT;"
        ).unwrap();
        key(&mut rt, Key::Command('p'), true);
        rt.paste("t:");
        rt.frame(0.3);
        let p = rt.state.commands.popup.as_ref().unwrap();
        if p.selected() == Some(Choice::Result(Item::Track(1, Tab::Music))) {
            key(&mut rt, Key::Down, false);
        }
        let Some(Choice::Result(Item::Track(track, Tab::Music))) =
            rt.state.commands.popup.as_ref().unwrap().selected() else { panic!() };
        rt.click("command-append");
        rt.frame(0.3);
        let p = rt.state.commands.popup.as_ref().unwrap();
        assert_eq!(p.rows.len(), 1);
        assert_eq!(p.selected(), Some(Choice::Result(Item::Tanda(88))));
        rt.paste("absent");
        rt.frame(0.3);
        assert!(rt.state.commands.popup.as_ref().unwrap().rows.is_empty());
        key(&mut rt, Key::Escape, false);
        assert_eq!(rt.state.commands.popup.as_ref().unwrap().query.text, "t:");
        key(&mut rt, Key::Enter, false);
        let p = rt.state.commands.popup.as_ref().unwrap();
        let i = p.rows.iter().position(|r| r.choice == Choice::Command(Append)).unwrap();
        rt.click(&format!("command-{i}"));
        rt.frame(0.3);
        rt.paste("dest");
        rt.frame(0.3);
        assert_eq!(rt.state.commands.popup.as_ref().unwrap().query.text, "dest");
        let p = rt.state.commands.popup.as_ref().unwrap();
        assert_eq!(p.selected(), Some(Choice::Result(Item::Tanda(88))),
            "rows: {:?}, track: {:?}", p.rows.iter().map(|r| &r.label).collect::<Vec<_>>(),
            p.append.as_ref().map(|a| a.track));
        key(&mut rt, Key::Enter, false);
        assert!(rt.state.commands.popup.is_none());
        assert_eq!(tandas::track_order(&rt.state, Some(88)), Some([1, track].as_slice()));
    }

    #[test]
    fn palette_tanda_has_individual_and_full_preview_controls() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tanda.sqlite");
        catalog::seed_user_tracks(&path, &[1, 3]).unwrap();
        let (_, settings) = catalog::open(&path).unwrap();
        settings.db.execute_batch(
            "BEGIN;
             UPDATE tracks SET is_local=1,is_cortina=0 WHERE id IN (1,3);
             INSERT INTO tandas(id,title,primary_orchestra_id,musical_type_id,description,created_at)
             VALUES(88,'Test',2,1,'Commentaire','2026-12-25');
             INSERT INTO tanda_tracks(tanda_id,position,track_id) VALUES(88,1,1),(88,2,3);
             COMMIT;"
        ).unwrap();
        let mut rt = rune::App::new(spec())
            .on_key_capture(capture)
            .init(move || App::new(catalog::open(&path)))
            .headless_runtime((900., 680.), rune::Env::default());
        rt.frame(0.);
        key(&mut rt, Key::Command('p'), true);
        rt.paste("ta:Test");
        rt.frame(0.3);
        assert!(rt.find("command-pin-0").is_none());
        for key in [
            "command-tanda-info",
            "command-tanda-88-track-0/preview",
            "command-tanda-88-track-1/preview",
            "command-listen",
        ] {
            assert!(rt.find(key).is_some(), "{key}");
        }
        key(&mut rt, Key::Enter, false);
        assert!(rt.find("command-tanda-88-track-1/preview").is_some());
        for expected in [Some(4), None] {
            rt.click("command-inspector/rating-stars/star-4");
            rt.frame(0.3);
            let (_, settings) = rt.state.catalog.as_ref().unwrap();
            let rating: Option<u8> = settings.db.query_row(
                "SELECT rating FROM tandas WHERE id = 88", [], |row| row.get(0)
            ).unwrap();
            assert_eq!(rating, expected);
        }
    }

    #[test]
    fn palette_filters_ranking_and_history() {
        let (_dir, mut rt) = palette_runtime((1120., 800.));
        rt.update(|app, _| {
            let db = &mut app.catalog.as_mut().unwrap().0;
            for t in &mut db.music_tracks {
                t.title = match t.id {
                    1 => "Alma mía",
                    2 => "Alma",
                    3 => "ALMA",
                    _ => "Sin título",
                }
                .into();
                t.year = Some(1937);
                t.bpm = Some(62.);
                t.track_type = "Vals".into();
                t.singers = vec!["Echagüe".into()];
                t.tags = vec!["Énergie".into()];
                t.search = catalog::key(&t.title);
            }
            app.commands.popup.as_mut().unwrap().query = TextEdit::new(
                "t:alma 1935-1939 genre:valse chanteur:echague bpm:60-65 tag:energie nonjoue:30j",
            );
            refresh(app);
        });
        rt.frame(0.3);
        let p = rt.state.commands.popup.as_ref().unwrap();
        assert_eq!(p.rows.len(), 2);
        assert_eq!(
            p.selected(),
            Some(Choice::Result(Item::Track(3, Tab::Music)))
        );
        assert!(rt.find("command-pin-0").is_none());
        let star = "command-inspector/rating-stars/star-4";
        for expected in [Some(4), None] {
            rt.click(star);
            rt.frame(0.3);
            let db = &rt.state.catalog.as_ref().unwrap().0;
            assert_eq!(
                db.music_tracks.iter().find(|t| t.id == 3).unwrap().rating,
                expected
            );
        }
        assert!(rt.find("command-details").is_none());
        rt.frame(0.3);
        assert!(rt.find("command-inspector").is_some());
        key(&mut rt, Key::Enter, false);
        key(&mut rt, Key::Escape, false);
        key(&mut rt, Key::Escape, false);
        let prefs = Preferences::load(Some(&rt.state.catalog.as_ref().unwrap().1));
        assert_eq!(prefs.recent.len(), 1);
        key(&mut rt, Key::Command('p'), true);
        let p = rt.state.commands.popup.as_ref().unwrap();
        assert!(p.rows.iter().any(|r| r.choice == Choice::Recall(0)));
        rt.update(|app, _| {
            app.catalog.as_mut().unwrap().0.liked_tracks.insert(3);
        });
        rt.paste("t:favoris");
        rt.frame(0.3);
        assert_eq!(rt.state.commands.popup.as_ref().unwrap().rows.len(), 1);
    }

    #[test]
    fn palette_selection_across_queries_and_tanda() {
        let (_dir, mut rt) = palette_runtime((640., 480.));
        rt.paste("t:");
        rt.frame(0.3);
        rt.key(KeyEvent {
            key: Key::Down,
            mods: Mods {
                shift: true,
                ..Mods::default()
            },
        });
        rt.frame(0.3);
        let ids = rt.state.commands.popup.as_ref().unwrap().basket.clone();
        assert_eq!(ids.len(), 2);
        rt.update(|app, _| {
            let db = &app.catalog.as_ref().unwrap().0;
            let track = db
                .music_tracks
                .iter()
                .find(|t| !ids.contains(&t.id))
                .unwrap();
            app.commands.popup.as_mut().unwrap().query =
                TextEdit::new(format!("t:{}", track.title));
            refresh(app);
        });
        rt.frame(0.3);
        rt.key(KeyEvent {
            key: Key::Enter,
            mods: Mods {
                alt: true,
                ..Mods::default()
            },
        });
        rt.frame(0.3);
        let p = rt.state.commands.popup.as_ref().unwrap();
        assert_eq!(p.basket.len(), 3);
        assert_eq!(&p.basket[..2], ids);
        for id in [
            "command-search",
            "command-0",
            "command-batch-Create",
            "command-batch-Clear",
        ] {
            assert!(rt.find(id).is_some(), "{id}");
        }
        rt.click("command-batch-Create");
        assert!(rt.state.commands.popup.is_none());
        assert!(rt.state.music.tanda_form.is_some());
    }

    #[test]
    fn palette_arrows_cycle_and_backspace_respects_search_text() {
        let (_dir, mut rt) = palette_runtime((900., 680.));
        assert!(rt.find("command-inspector").is_none());
        rt.paste("fixture");
        rt.frame(0.3);
        for expected in [
            "t:fixture",
            "ta:fixture",
            "c:fixture",
            "d:fixture",
            ">fixture",
            "fixture",
        ] {
            key(&mut rt, Key::Right, false);
            assert_eq!(
                rt.state.commands.popup.as_ref().unwrap().query.text,
                expected
            );
        }
        key(&mut rt, Key::Left, false);
        key(&mut rt, Key::Left, false);
        let previous = rt.state.commands.popup.as_ref().unwrap().selected();
        assert!(rt.find("command-inspector").is_some());
        key(&mut rt, Key::Enter, false);
        assert!(rt.state.commands.popup.as_ref().unwrap().item.is_some());
        assert!(rt.find("command-inspector").is_some());
        key(&mut rt, Key::Backspace, false);
        let p = rt.state.commands.popup.as_ref().unwrap();
        assert!(p.item.is_none());
        assert_eq!(p.selected(), previous);
        assert_eq!(p.query.text, "d:fixture");
        key(&mut rt, Key::Backspace, false);
        assert_eq!(
            rt.state.commands.popup.as_ref().unwrap().query.text,
            "d:fixtur"
        );
        rt.click("clear-search");
        key(&mut rt, Key::Right, false);
        key(&mut rt, Key::Backspace, false);
        assert_eq!(rt.state.commands.popup.as_ref().unwrap().query.text, "");
        key(&mut rt, Key::Backspace, false);
        assert!(rt.state.commands.popup.is_none());
    }

    #[test]
    fn palette_categories_keep_text_and_scroll_to_keyboard_selection() {
        let (_dir, mut rt) = palette_runtime((640., 480.));
        rt.paste("t:bp");
        rt.frame(0.3);
        key(&mut rt, Key::Enter, false);
        assert_eq!(
            rt.state.commands.popup.as_ref().unwrap().query.text,
            "t:bpm:"
        );
        rt.click("clear-search");
        rt.paste("fixture");
        rt.frame(0.3);
        rt.click("command-filter-d:");
        rt.frame(0.3);
        assert_eq!(
            rt.state.commands.popup.as_ref().unwrap().query.text,
            "d:fixture"
        );
        rt.click("command-filter-");
        rt.frame(0.3);
        assert_eq!(
            rt.state.commands.popup.as_ref().unwrap().query.text,
            "fixture"
        );
        rt.update(|app, _| {
            app.commands.popup.as_mut().unwrap().query = TextEdit::new(">");
            refresh(app);
        });
        rt.frame(0.3);
        for _ in 0..10 {
            key(&mut rt, Key::Down, false);
        }
        assert!(rt.find("command-10").is_some());
        assert!(rt.find("command-search").is_some());
    }

    #[test]
    fn palette_creates_both_playlist_kinds_by_keyboard() {
        let (_dir, mut rt) = palette_runtime((1080., 800.));
        for (kind, tab) in [("cortina", Tab::Cortinas), ("tango", Tab::Music)] {
            rt.paste(&format!(">playlist {kind}"));
            rt.frame(0.3);
            key(&mut rt, Key::Enter, false);
            assert_eq!(rt.state.active_tab, tab);
            assert!(rt.find("music-edit-name").is_some());
            rt.paste(kind);
            rt.frame(0.3);
            key(&mut rt, Key::Enter, false);
            assert!(rt
                .state
                .music
                .playlists()
                .any(|p| p.name == kind && p.is_cortina == (tab == Tab::Cortinas)));
            key(&mut rt, Key::Command('p'), true);
        }
    }

    #[test]
    fn shift_arrows_extend_and_contract_from_clicked_track() {
        let (_dir, mut rt) = palette_runtime((1080., 800.));
        key(&mut rt, Key::Escape, false);
        let (x, y) = rt.find("music-select-track-1").unwrap();
        rt.pointer_down(x + 110., y);
        rt.pointer_up(x + 110., y);
        rt.frame(0.3);
        let anchor = rt.state.music.selected_ids();
        assert_eq!(anchor.len(), 1);
        for (arrow, count) in [
            (Key::Down, 2),
            (Key::Down, 3),
            (Key::Up, 2),
            (Key::Up, 1),
            (Key::Up, 2),
            (Key::Up, 2),
        ] {
            rt.key(KeyEvent {
                key: arrow,
                mods: Mods {
                    shift: true,
                    ..Default::default()
                },
            });
            rt.frame(0.3);
            let selected = rt.state.music.selected_ids();
            assert_eq!(selected.len(), count);
            assert!(selected.contains(&anchor[0]));
        }
    }

    #[test]
    fn palette_suppr_uses_checked_tracks_before_opening() {
        let (dir, mut rt) = palette_runtime((1080., 800.));
        key(&mut rt, Key::Escape, false);
        rt.update(|app, _| {
            let (db, settings) = app.catalog.as_mut().unwrap();
            settings.set_language(Language::French).unwrap();
            for t in &mut db.music_tracks {
                t.file_path = Some(dir.path().join(format!("{}.wav", t.id)));
            }
        });
        for i in 0..2 {
            rt.click(&format!("music-select-track-{i}"));
            rt.frame(0.3);
            let ids = rt.state.music.selected_ids();
            assert_eq!(ids.len(), i + 1);
            key(&mut rt, Key::Command('p'), true);
            rt.paste("suppr");
            rt.frame(0.3);
            let p = rt.state.commands.popup.as_ref().unwrap();
            assert_eq!(p.selected(), Some(Choice::Command(DeleteSelection)));
            assert!(p.rows[0].label.ends_with(&format!("({})", ids.len())));
            key(&mut rt, Key::Enter, false);
            assert!(rt.find("music-delete-confirm").is_some());
            rt.click("music-delete-cancel");
            rt.frame(0.3);
            assert_eq!(rt.state.music.selected_ids(), ids);
        }
    }

    #[test]
    fn palette_delete_requires_known_files_and_confirmation() {
        let (dir, mut rt) = palette_runtime((640., 480.));
        rt.update(|app, _| {
            let db = &mut app.catalog.as_mut().unwrap().0;
            for t in &mut db.music_tracks {
                t.file_path = Some(dir.path().join(format!("{}.wav", t.id)));
            }
        });
        rt.paste("t:");
        rt.frame(0.3);
        rt.click("command-delete-track");
        rt.frame(0.3);
        assert!(rt.find("music-delete-confirm").is_some());
        rt.click("music-delete-cancel");
        rt.frame(0.3);
        key(&mut rt, Key::Command('p'), true);
        rt.paste("t:");
        rt.frame(0.3);
        key(&mut rt, Key::Enter, false);
        let p = rt.state.commands.popup.as_ref().unwrap();
        let i = p.rows.iter().position(|r| r.choice == Choice::Command(DeleteTrack)).unwrap();
        for _ in 0..i {
            key(&mut rt, Key::Down, false);
        }
        key(&mut rt, Key::Enter, false);
        assert!(rt.find("music-delete-confirm").is_some());
        rt.click("music-delete-cancel");
        rt.frame(0.3);
        key(&mut rt, Key::Command('p'), true);
        rt.update(|app, _| {
            app.commands.popup.as_mut().unwrap().basket = vec![3, 1];
            let db = &mut app.catalog.as_mut().unwrap().0;
            let t = db.music_tracks.iter_mut().find(|t| t.id == 1).unwrap();
            let path = t.file_path.take();
            assert!(!batch_allowed(app, app.commands.popup.as_ref().unwrap(), DeleteSelection));
            let db = &mut app.catalog.as_mut().unwrap().0;
            db.music_tracks.iter_mut().find(|t| t.id == 1).unwrap().file_path = path;
        });
        rt.frame(0.3);
        rt.click("command-batch-DeleteSelection");
        rt.frame(0.3);
        assert!(rt.find("music-delete-confirm").is_some());
    }

    #[test]
    fn palette_new_playlist_uses_cortinas_in_selection_order() {
        let (_dir, mut rt) = palette_runtime((1000., 800.));
        rt.update(|app, _| {
            let (db, settings) = app.catalog.as_mut().unwrap();
            settings
                .db
                .execute("UPDATE tracks SET is_cortina=1 WHERE id IN (1,3)", [])
                .unwrap();
            for track in &mut db.music_tracks {
                if matches!(track.id, 1 | 3) {
                    track.is_cortina = true;
                }
            }
            app.commands.popup.as_mut().unwrap().basket = vec![3, 1];
        });
        rt.frame(0.3);
        rt.click("command-batch-SelectionPlaylist");
        rt.frame(0.3);
        assert_eq!(rt.state.active_tab, Tab::Cortinas);
        rt.paste("Cortinas test");
        rt.frame(0.3);
        key(&mut rt, Key::Enter, false);
        let list = rt
            .state
            .music
            .playlists()
            .find(|p| p.name == "Cortinas test")
            .unwrap();
        assert!(list.is_cortina);
        assert_eq!(
            list.tracks.iter().map(|t| t.track).collect::<Vec<_>>(),
            [3, 1]
        );
    }

    #[test]
    fn escape_closes_dialog_before_unchecking_tracks() {
        let (_dir, mut rt) = palette_runtime((1080., 800.));
        key(&mut rt, Key::Escape, false);
        for i in 0..3 {
            rt.click(&format!("music-select-track-{i}"));
            rt.frame(0.3);
        }
        let ids = rt.state.music.selected_ids();
        assert_eq!(ids.len(), 3);
        rt.click("music-selection-create-tanda");
        rt.frame(0.3);
        assert!(rt.state.music.tanda_form.is_some());
        key(&mut rt, Key::Escape, false);
        assert!(rt.state.music.tanda_form.is_none());
        assert_eq!(rt.state.music.selected_ids(), ids);
        key(&mut rt, Key::Escape, false);
        assert!(rt.state.music.selected_ids().is_empty());
        assert!(rt.find("music-selection-clear-button").is_none());
    }

    #[test]
    fn selection_playlist_from_library_and_picker() {
        let (_dir, mut rt) = palette_runtime((1080., 800.));
        key(&mut rt, Key::Escape, false);
        for i in [0, 2, 3] {
            rt.click(&format!("music-select-track-{i}"));
            rt.frame(0.3);
        }
        let ids = rt.state.music.selected_ids();
        assert_eq!(ids.len(), 3);
        key(&mut rt, Key::Command('p'), true);
        let rows = &rt.state.commands.popup.as_ref().unwrap().rows;
        for action in [Create, Playlist, SelectionPlaylist] {
            assert!(rows.iter().any(|r| r.choice == Choice::Command(action)));
        }
        key(&mut rt, Key::Escape, false);
        rt.click("music-selection-actions-trigger");
        rt.frame(0.3);
        rt.click("music-selection-new-playlist");
        rt.frame(0.3);
        rt.paste("From library");
        rt.frame(0.3);
        key(&mut rt, Key::Enter, false);
        let created = rt
            .state
            .music
            .playlists()
            .find(|p| p.name == "From library")
            .unwrap();
        assert_eq!(
            created.tracks.iter().map(|t| t.track).collect::<Vec<_>>(),
            ids
        );

        key(&mut rt, Key::Command('p'), true);
        rt.update(|app, tx| {
            app.commands.popup.as_mut().unwrap().basket = vec![3, 1];
            batch(app, Playlist, tx);
        });
        rt.frame(0.3);
        rt.click("music-add-new-playlist");
        rt.frame(0.3);
        rt.paste("From palette");
        rt.frame(0.3);
        key(&mut rt, Key::Enter, false);
        let created = rt
            .state
            .music
            .playlists()
            .find(|p| p.name == "From palette")
            .unwrap();
        assert_eq!(
            created.tracks.iter().map(|t| t.track).collect::<Vec<_>>(),
            [3, 1]
        );
    }

    #[test]
    fn palette_playlist_uses_result_kind_from_another_tab() {
        let (_dir, mut rt) = palette_runtime((960., 700.));
        rt.update(|app, tx| {
            app.catalog
                .as_ref()
                .unwrap()
                .1
                .db
                .execute(
                    "INSERT INTO playlists(id,name,is_cortina,sort_position) VALUES(88,'Test',0,1)",
                    [],
                )
                .unwrap();
            app.active_tab = Tab::Cortinas;
            app.commands.popup.as_mut().unwrap().basket = vec![3, 1];
            batch(app, Playlist, tx);
        });
        rt.frame(0.3);
        rt.click("music-add-to-88");
        let list = rt.state.music.playlists().find(|p| p.id == 88).unwrap();
        assert_eq!(
            list.tracks.iter().map(|t| t.track).collect::<Vec<_>>(),
            [3, 1]
        );
        assert_eq!(rt.state.active_tab, Tab::Cortinas);
    }

    #[test]
    fn palette_batch_queues_in_order_without_changing_library_selection() {
        let (dir, mut rt) = palette_runtime((960., 700.));
        rt.update(|app, tx| {
            let db = &mut app.catalog.as_mut().unwrap().0;
            for t in &mut db.music_tracks {
                let path = dir.path().join(format!("{}.wav", t.id));
                std::fs::write(&path, []).unwrap();
                t.file_path = Some(path);
            }
            app.music.select_all_tracks();
            let original = app.music.selected_ids();
            app.commands.popup.as_mut().unwrap().basket = vec![3, 1, 2];
            batch(app, Add, tx);
            assert_eq!(app.music.selected_ids(), original);
            assert_eq!(
                app.audio
                    .broadcast
                    .entries
                    .iter()
                    .map(|e| e.track)
                    .collect::<Vec<_>>(),
                [3, 1, 2]
            );
        });
    }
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
    fn broadcast_commands_follow_the_player_and_require_confirmation() {
        let (dir, mut rt) = palette_runtime((800., 600.));
        let file = dir.path().join("track.flac");
        std::fs::write(&file, []).unwrap();
        rt.update(|app, tx| {
            assert!(!actions(app, None).contains(&BroadcastStart));
            let (_, settings) = app.catalog.as_ref().unwrap();
            let q = &mut app.audio.broadcast;
            q.add_tanda(settings, &[(1, &file), (2, &file), (3, &file)], None).unwrap();
            let id = q.entries[1].id;
            q.entries[0].played = true;
            assert!(actions(app, None).contains(&BroadcastStart));
            app.audio.broadcast.transport = Transport::Playing {
                id,
                fade: None,
                paused_at: None,
            };
            let list = actions(app, None);
            assert!(!list.contains(&BroadcastStart));
            for action in [BroadcastPrevious, BroadcastStop, BroadcastNext, BroadcastFade] {
                assert!(list.contains(&action));
                assert!(!app.commands.bindings.contains_key(&action));
                let query = format!(">{}", action.name(app.language()));
                app.commands.popup.as_mut().unwrap().query = TextEdit::new(&query);
                refresh(app);
                let p = app.commands.popup.as_ref().unwrap();
                assert_eq!(p.rows[0].choice, Choice::Command(action));
                assert_eq!(p.index, None);
            }
            run(app, BroadcastStop, None, tx);
            assert!(matches!(app.audio.broadcast.transport, Transport::Idle));
            assert!(!actions(app, None).contains(&BroadcastNext));
        });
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
        let (_, mut settings) = catalog::open(&path).unwrap();
        settings
            .set_listening_service(catalog::ListeningService::Spotify, true)
            .unwrap();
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
            rt.frame(0.3);
            rt.click("like--2016700");
            rt.frame(0.3);
            assert_eq!(rt.find("command-inspector/rating-stars").is_some(), present);
            assert!(rt
                .state
                .catalog
                .as_ref()
                .unwrap()
                .0
                .liked_tracks
                .contains(&-2016700));
            key(&mut rt, Key::Enter, false);
            rt.click("command-inspector/like--2016700");
            rt.frame(0.3);
            assert!(!rt
                .state
                .catalog
                .as_ref()
                .unwrap()
                .0
                .liked_tracks
                .contains(&-2016700));
            for service in ["youtube", "spotify"] {
                assert_eq!(
                    rt.find(&format!("command-inspector/listen-{service}"))
                        .is_some(),
                    !present
                );
            }
            assert!(rt.find("command-inspector/listen-deezer").is_none());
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
        key(&mut rt, Key::Down, false);
        assert_eq!(selection(&rt.state), Some(Item::Tanda(88)));
        key(&mut rt, Key::Command('p'), true);
        let delete = DeleteTanda.name(rt.state.language());
        key(&mut rt, Key::Text(delete.into()), false);
        key(&mut rt, Key::Enter, false);
        assert!(rt.state.music.tanda_deletion.is_some());
        key(&mut rt, Key::Escape, false);
        click(&mut rt, "tanda-88");
        assert_eq!(selection(&rt.state), None);
        click(&mut rt, "tanda-88");
        assert_eq!(selection(&rt.state), Some(Item::Tanda(88)));
        let commands = actions(&rt.state, None);
        for action in [Add, Duplicate, Edit, Listen, MoveTanda, ManageFolders, RateTanda, DeleteTanda] {
            assert!(commands.contains(&action));
        }
        key(&mut rt, Key::Command('1'), true);
        key(&mut rt, Key::Command('f'), true);
        key(&mut rt, Key::Text(" ".into()), false);
        assert_eq!(rt.state.music.search(Tab::Music).query.text, " ");
    }

    #[test]
    fn editor_sidebar_follows_the_top_dialog() {
        let (_dir, mut rt) = palette_runtime((1080., 800.));
        key(&mut rt, Key::Escape, false);
        rt.set_full_keyboard_access(false);
        rt.update(|app, _| {
            app.catalog.as_ref().unwrap().1.db.execute_batch(
                "BEGIN;
                 INSERT INTO tandas(id,title,musical_type_id) SELECT 88,'Test',min(id) FROM musical_types;
                 INSERT INTO tanda_tracks(tanda_id,position,track_id) VALUES(88,1,1),(88,2,2);
                 COMMIT;"
            ).unwrap();
            tandas::open_edit(app, 88);
        });
        rt.frame(0.3);
        key(&mut rt, Key::Down, false);
        rt.update(|_, tx| assert!(tx.focus_within("tanda-draft-0") && tx.focus_within("preview"), "{:?}", tx.focused_path()));
        key(&mut rt, Key::Command('b'), true);
        rt.update(|_, tx| assert!(tx.focus_within("tanda-tab-tracks"), "{:?}", tx.focused_path()));
        key(&mut rt, Key::Command('b'), true);
        rt.update(|_, tx| assert!(tx.focus_within("tanda-draft-0") && tx.focus_within("preview"), "{:?}", tx.focused_path()));
        key(&mut rt, Key::Down, false);
        rt.update(|_, tx| assert!(tx.focus_within("tanda-draft-1"), "{:?}", tx.focused_path()));
        key(&mut rt, Key::Up, false);
        rt.update(|_, tx| assert!(tx.focus_within("tanda-draft-0")));
        rt.click("tanda-search");
        key(&mut rt, Key::Down, false);
        rt.update(|_, tx| assert!(tx.focus_within("preview"), "{:?}", tx.focused_path()));
        let mut first = String::new();
        rt.update(|_, tx| first = tx.focused_path().unwrap().to_owned());
        let row = first.strip_suffix("/preview").unwrap();
        let (_, track) = row.rsplit_once("/tanda-result-").unwrap();
        let details = format!("tanda-result-details-{track}");
        for (arrow, action) in [
            (Key::Left, "track-audio-settings-button"),
            (Key::Left, details.as_str()),
            (Key::Right, "track-audio-settings-button"),
            (Key::Right, "preview"),
            (Key::Right, "add"),
            (Key::Right, "add"),
            (Key::Left, "preview"),
        ] {
            key(&mut rt, arrow, false);
            rt.update(|_, tx| {
                assert_eq!(tx.focused_path().unwrap(), format!("{row}/{action}"));
            });
        }
        key(&mut rt, Key::Down, false);
        rt.update(|_, tx| assert_ne!(tx.focused_path().unwrap(), first));
        key(&mut rt, Key::Up, false);
        rt.update(|_, tx| assert_eq!(tx.focused_path().unwrap(), first));
        for _ in 0..4 {
            key(&mut rt, Key::Down, false);
            rt.update(|_, tx| assert!(tx.focus_within("preview"), "{:?}", tx.focused_path()));
        }
        for _ in 0..4 {
            key(&mut rt, Key::Up, false);
        }
        rt.update(|_, tx| assert_eq!(tx.focused_path().unwrap(), first));
        rt.click("tanda-draft-1/tanda-draft-track-description");
        rt.frame(0.3);
        rt.update(|_, tx| assert!(tx.focus_within("tanda-draft-1") && tx.focus_within("preview"), "{:?}", tx.focused_path()));
        rt.click("tanda-search");
        key(&mut rt, Key::Command('b'), true);
        rt.update(|_, tx| assert!(tx.focus_within("tanda-tab-tracks"), "{:?}", tx.focused_path()));
        key(&mut rt, Key::Down, false);
        assert!(rt.find("tanda-name").is_some());
        key(&mut rt, Key::Up, false);
        assert!(rt.find("tanda-search").is_some());
        rt.click("tanda-draft-0/track-audio-settings-button");
        rt.frame(0.3);
        key(&mut rt, Key::Command('b'), true);
        rt.update(|_, tx| assert!(tx.focus_within("track-tab-information"), "{:?}", tx.focused_path()));
        rt.click("music-track-title");
        key(&mut rt, Key::Command('b'), true);
        rt.update(|_, tx| assert!(tx.focus_within("track-tab-information"), "{:?}", tx.focused_path()));
        key(&mut rt, Key::Down, false);
        key(&mut rt, Key::Down, false);
        assert!(rt.find("track-audio-playback-start").is_some());
        key(&mut rt, Key::Command('b'), true);
        rt.update(|_, tx| assert!(tx.focus_within("music-track-playback-scroll"), "{:?}", tx.focused_path()));
        key(&mut rt, Key::Command('b'), true);
        rt.update(|_, tx| assert!(tx.focus_within("track-tab-playback")));
        rt.click("music-track-cancel");
        rt.frame(0.3);
        assert!(rt.find("tanda-search").is_some());
    }

    #[test]
    fn sidebar_arrows_follow_playlists() {
        let (_dir, mut rt) = palette_runtime((1080., 800.));
        key(&mut rt, Key::Escape, false);
        rt.update(|app, _| {
            app.catalog.as_ref().unwrap().1.db.execute_batch(
                "INSERT INTO playlists(id,name,is_cortina,sort_position)
                 VALUES(88,'A',0,1),(89,'B',0,2);"
            ).unwrap();
            music_ui::load_playlists(app);
        });
        rt.frame(0.3);
        for (full_access, click) in [(false, false), (false, true), (true, false), (true, true)] {
            rt.set_full_keyboard_access(full_access);
            if click {
                rt.click("music-all-tracks");
            } else {
                key(&mut rt, Key::Command('b'), true);
            }
            for (arrow, row, control) in [
                (Key::Down, "sidebar-rows", "smart-0"),
                (Key::Down, "music-playlist-root-88", "select-playlist"),
                (Key::Down, "music-playlist-root-89", "select-playlist"),
                (Key::Up, "music-playlist-root-88", "select-playlist"),
                (Key::Right, "music-playlist-root-88", "edit-playlist"),
                (Key::Left, "music-playlist-root-88", "select-playlist"),
                (Key::Right, "music-playlist-root-88", "edit-playlist"),
                (Key::Down, "music-playlist-root-89", "select-playlist"),
            ] {
                key(&mut rt, arrow, false);
                rt.update(|_, tx| {
                    assert!(
                        tx.focus_within(row) && tx.focus_within(control),
                        "{:?}", tx.focused_path()
                    );
                });
            }
            key(&mut rt, Key::Up, false);
            key(&mut rt, Key::Up, false);
            rt.update(|_, tx| assert!(tx.focus_within("smart-0")));
            key(&mut rt, Key::Up, false);
            rt.update(|_, tx| assert!(tx.focus_within("music-all-tracks")));
            key(&mut rt, Key::Escape, false);
        }
    }

    #[test]
    fn arrows_select_tracks_and_sidebar_controls() {
        let (_dir, mut rt) = palette_runtime((1080., 800.));
        key(&mut rt, Key::Escape, false);
        key(&mut rt, Key::Down, false);
        let first = selection(&rt.state).unwrap();
        key(&mut rt, Key::Down, false);
        assert_ne!(selection(&rt.state), Some(first));
        key(&mut rt, Key::Command('f'), true);
        key(&mut rt, Key::Up, false);
        assert_eq!(selection(&rt.state), Some(first));
        rt.update(|app, tx| {
            app.select_tab(Tab::Database);
            app.browsed_orchestra = Some(1);
            app.filters.values.orchestra = Some(1);
            tx.blur();
        });
        rt.frame(0.3);
        key(&mut rt, Key::Down, false);
        assert!(matches!(selection(&rt.state), Some(Item::Track(_, Tab::Database))));
        assert!(rt.find("discovery-selection").is_some());
        key(&mut rt, Key::Command('1'), true);
        key(&mut rt, Key::Command('a'), true);
        key(&mut rt, Key::Down, false);
        assert_eq!(selection(&rt.state), Some(first));
        key(&mut rt, Key::Command('b'), true);
        rt.update(|_, tx| assert!(tx.focus_within("music-all-tracks")));
        key(&mut rt, Key::Down, false);
        rt.update(|_, tx| assert!(tx.focus_within(music_ui::PLAYLIST_SIDEBAR)));
        assert_eq!(selection(&rt.state), Some(first));
        key(&mut rt, Key::Escape, false);
        key(&mut rt, Key::Down, false);
        assert_ne!(selection(&rt.state), Some(first));
    }

    #[test]
    fn arrows_follow_grid_columns_and_folder_focus() {
        let (_dir, mut rt) = palette_runtime((1080., 800.));
        key(&mut rt, Key::Escape, false);
        rt.update(|app, _| {
            let (_, settings) = app.catalog.as_ref().unwrap();
            settings.db.execute_batch(
                "BEGIN;
                 INSERT INTO tanda_folders(id,name) VALUES(91,'A'),(92,'B');
                 INSERT INTO tanda_folders(id,name,parent_id) VALUES(93,'Child',91);
                 INSERT INTO tandas(id,title,primary_orchestra_id,musical_type_id)
                 VALUES(81,'One',1,1),(82,'Two',1,1),(83,'Three',1,1),(84,'Four',1,1);
                 INSERT INTO tanda_tracks(tanda_id,position,track_id)
                 VALUES(81,1,1),(82,1,2),(83,1,3),(84,1,4),
                       (81,2,5),(82,2,5),(83,2,5),(84,2,5);
                 COMMIT;"
            ).unwrap();
            app.select_tab(Tab::Tandas);
        });
        rt.frame(0.3);
        rt.frame(0.3);
        let (ids, columns) = rt.state.commands.tanda_grid.borrow().clone();
        assert_eq!(columns, 2);
        key(&mut rt, Key::Down, false);
        key(&mut rt, Key::Right, false);
        assert_eq!(selection(&rt.state), Some(Item::Tanda(ids[1])));
        key(&mut rt, Key::Down, false);
        assert_eq!(selection(&rt.state), Some(Item::Tanda(ids[3])));
        key(&mut rt, Key::Enter, false);
        rt.update(|_, tx| assert!(tx.focus_within(&format!("tanda-browse-{}-0", ids[3]))));
        key(&mut rt, Key::Down, false);
        rt.update(|_, tx| assert!(tx.focus_within(&format!("tanda-browse-{}-1", ids[3]))));
        assert_eq!(tandas::track_order(&rt.state, Some(ids[3])).unwrap()[1], 5);
        key(&mut rt, Key::Up, true);
        assert_eq!(tandas::track_order(&rt.state, Some(ids[3])).unwrap()[0], 5);
        rt.update(|_, tx| assert!(tx.focus_within(&format!("tanda-browse-{}-0", ids[3]))));
        key(&mut rt, Key::Down, true);
        assert_eq!(tandas::track_order(&rt.state, Some(ids[3])).unwrap()[1], 5);
        key(&mut rt, Key::Left, false);
        key(&mut rt, Key::Command('p'), true);
        let rate = RateTanda.name(rt.state.language());
        key(&mut rt, Key::Text(rate.into()), false);
        key(&mut rt, Key::Enter, false);
        rt.update(|_, tx| assert!(tx.focus_within("star-1"), "{:?}", tx.focused_path()));
        key(&mut rt, Key::Right, false);
        rt.update(|_, tx| {
            assert!(tx.focus_within("star-2"));
            assert!(tx.focus_within(&format!("tanda-{}", ids[3])));
        });
        key(&mut rt, Key::Enter, false);
        let (_, settings) = rt.state.catalog.as_ref().unwrap();
        let rating: Option<u8> = settings.db.query_row(
            "SELECT rating FROM tandas WHERE id = ?1", [ids[3]], |r| r.get(0)
        ).unwrap();
        assert_eq!(rating, Some(2));
        rt.set_full_keyboard_access(false);
        key(&mut rt, Key::Command('b'), true);
        key(&mut rt, Key::Down, false);
        rt.update(|_, tx| assert!(tx.focus_within("tanda-folder-unfiled")));
        key(&mut rt, Key::Down, false);
        rt.update(|_, tx| assert!(tx.focus_within("smart-0")));
        key(&mut rt, Key::Down, false);
        rt.update(|_, tx| assert!(tx.focus_within("tanda-folder-91")));
        key(&mut rt, Key::Right, false);
        rt.update(|_, tx| assert!(tx.focus_within("tanda-folder-expand-91")));
        key(&mut rt, Key::Down, false);
        rt.update(|_, tx| assert!(tx.focus_within("tanda-folder-92")));
        key(&mut rt, Key::Command('b'), true);
        key(&mut rt, Key::Up, false);
        assert_eq!(selection(&rt.state), Some(Item::Tanda(ids[1])));
    }

    #[test]
    fn enter_and_shift_arrows_select_and_move_tracks_inside_tandas_and_broadcast() {
        let (dir, mut rt) = palette_runtime((1120., 900.));
        key(&mut rt, Key::Escape, false);
        let file = dir.path().join("track.flac");
        std::fs::write(&file, []).unwrap();
        rt.update(|app, _| {
            let (_, settings) = app.catalog.as_ref().unwrap();
            settings.db.execute_batch(
                "BEGIN;
                 INSERT INTO tandas(id,title,primary_orchestra_id,musical_type_id) VALUES(81,'One',1,1);
                 INSERT INTO tanda_tracks(tanda_id,position,track_id) VALUES(81,1,1),(81,2,2),(81,3,3);
                 COMMIT;"
            ).unwrap();
            app.audio.broadcast.add_tanda(settings, &[(1, &file), (2, &file), (3, &file)], None).unwrap();
        });
        for tab in [Tab::Tandas, Tab::Broadcast] {
            rt.update(|app, tx| {
                app.select_tab(tab);
                if tab == Tab::Broadcast {
                    let q = &mut app.audio.broadcast;
                    q.collapsed_tandas.insert(q.entries[0].id);
                }
                tx.blur();
            });
            rt.frame(0.3);
            rt.frame(0.3);
            key(&mut rt, Key::Down, false);
            key(&mut rt, Key::Enter, false);
            if tab == Tab::Broadcast {
                let first = rt.state.audio.broadcast.entries[0].id;
                assert_eq!(rt.state.commands.queue_track, Some(first));
                assert!(!rt.state.audio.broadcast.collapsed_tandas.contains(&first));
            }
            for (arrow, count) in [(Key::Down, 2), (Key::Down, 3), (Key::Up, 2), (Key::Up, 1), (Key::Down, 2)] {
                rt.key(KeyEvent { key: arrow, mods: Mods { shift: true, ..Default::default() } });
                rt.frame(0.3);
                if tab == Tab::Tandas {
                    assert_eq!(music_ui::action_ids(&rt.state).len(), count);
                } else {
                    assert_eq!(rt.state.audio.broadcast.selected.len(), count);
                }
            }
            key(&mut rt, Key::Down, true);
            if tab == Tab::Tandas {
                assert_eq!(tandas::track_order(&rt.state, Some(81)).unwrap(), [3, 1, 2]);
            } else {
                let entries = &rt.state.audio.broadcast.entries;
                assert_eq!(entries.iter().map(|e| e.track).collect::<Vec<_>>(), [3, 1, 2]);
                assert_eq!(rt.state.commands.queue_track, Some(entries[2].id));
            }
            key(&mut rt, Key::Escape, false);
            assert!(rt.state.music.tanda_selection.borrow().is_empty());
            assert!(rt.state.audio.broadcast.selected.is_empty());
        }
        rt.update(|app, tx| {
            let q = &mut app.audio.broadcast;
            q.transport = Transport::Preparing(q.entries[1].id);
            assert_eq!(app.commands.queue_track, Some(q.entries[2].id));
            assert!(capture(app, &KeyEvent {
                key: Key::Up, mods: Mods { shift: true, ..Default::default() }
            }, tx));
        });
        let queue = &rt.state.audio.broadcast;
        assert!(queue.selected.contains(&queue.entries[2].id));
        assert!(!queue.selected.contains(&queue.entries[1].id));
    }

    #[test]
    fn arrows_and_palette_remove_only_the_selected_queue_tanda() {
        let (dir, mut rt) = palette_runtime((1120., 900.));
        key(&mut rt, Key::Escape, false);
        let file = dir.path().join("track.flac");
        std::fs::write(&file, []).unwrap();
        rt.update(|app, _| {
            let (_, settings) = app.catalog.as_ref().unwrap();
            for _ in 0..2 {
                app.audio.broadcast.add_tanda(settings, &[(1, &file), (2, &file)], None).unwrap();
            }
            app.select_tab(Tab::Broadcast);
        });
        rt.frame(0.3);
        let ids: Vec<_> = rt.state.audio.broadcast.entries.iter().map(|e| e.id).collect();
        key(&mut rt, Key::Down, false);
        key(&mut rt, Key::Down, false);
        assert_eq!(rt.state.commands.queue_card, Some(ids[2]));
        key(&mut rt, Key::Right, false);
        assert_eq!(rt.state.commands.queue_track, Some(ids[2]));
        key(&mut rt, Key::Down, true);
        assert_eq!(rt.state.audio.broadcast.entries[3].id, ids[2]);
        assert_eq!(rt.state.commands.queue_card, Some(ids[3]));
        assert_eq!(rt.state.commands.queue_track, Some(ids[2]));
        key(&mut rt, Key::Down, true);
        key(&mut rt, Key::Up, true);
        assert_eq!(rt.state.audio.broadcast.entries[2].id, ids[2]);
        assert_eq!(rt.state.commands.queue_card, Some(ids[2]));
        key(&mut rt, Key::Left, false);
        key(&mut rt, Key::Up, true);
        assert_eq!(rt.state.audio.broadcast.entries[0].id, ids[2]);
        key(&mut rt, Key::Down, true);
        assert_eq!(rt.state.audio.broadcast.entries[2].id, ids[2]);
        rt.update(|app, _| {
            app.audio.broadcast.transport = Transport::Preparing(ids[3]);
            assert!(!actions(app, None).contains(&RemoveTanda));
            app.audio.broadcast.transport = Transport::Idle;
        });
        key(&mut rt, Key::Command('p'), true);
        assert_eq!(rt.state.commands.popup.as_ref().unwrap().rows[0].choice,
            Choice::Command(RemoveTanda));
        key(&mut rt, Key::Enter, false);
        assert!(rt.state.audio.broadcast.pending_removal == Some(broadcast::Removal::Tanda(ids[2])));
        assert_eq!(rt.state.audio.broadcast.entries.len(), 4);
        for _ in 0..5 {
            let mut focused = false;
            rt.update(|_, tx| focused = tx.focus_within("broadcast-remove-confirm"));
            if focused { break; }
            key(&mut rt, Key::Tab, false);
        }
        key(&mut rt, Key::Text(" ".into()), false);
        rt.frame(0.4);
        assert!(rt.state.commands.queue_card.is_none());
        assert!(rt.state.audio.broadcast.entries.iter().map(|e| e.id).eq(ids[..2].iter().copied()));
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
    if app.catalog.is_err() {
        return vec![];
    }
    let l = app.language();
    let query = p.query.text.trim();
    let expanded = if p.last.as_ref().is_some_and(|last| last != &p.query.text) {
        0
    } else {
        p.expanded
    };
    if p.append.is_some() {
        return results(app, p, &Query::parse(query), Tab::Tandas, 100 + expanded);
    }
    let (source, raw) = split(query);
    let commands = source == Some(Tab::Broadcast);
    let parsed = Query::parse(raw);
    let words = if commands {
        catalog::search_words(raw)
    } else {
        parsed.words.clone()
    };
    let prefs = &app.commands.prefs;
    let mut rows = Vec::new();
    if p.item.is_some() || commands || (source.is_none() && !parsed.filtered()) {
        let mut list = actions(app, p.item);
        let mut delete_count = p.basket.len();
        if p.item.is_none() {
            if !p.basket.is_empty() {
                list.retain(|a| !matches!(a, Playlist | SelectionPlaylist | GenerateFromTrack));
                if let [id] = p.basket.as_slice() {
                    if generation_track(app, Some(Item::Track(*id, Tab::Music))).is_some() {
                        list.push(GenerateFromTrack);
                    }
                }
                if batch_allowed(app, p, Playlist) {
                    list.extend([Playlist, SelectionPlaylist]);
                }
                if batch_allowed(app, p, DeleteSelection) {
                    list.push(DeleteSelection);
                }
            } else if app.active_tab.is_music_library() || app.active_tab == Tab::Tandas {
                if let Some(files) = music_ui::selection_files(app) {
                    delete_count = files.len();
                    list.push(DeleteSelection);
                }
            }
            let mut other = vec![
                Settings,
                Find,
                Tab1,
                Tab2,
                Tab3,
                Tab4,
                Tab5,
                NextTab,
                PrevTab,
                Screen,
                NewTangoPlaylist,
                NewCortinaPlaylist,
            ];
            if app.audio.preview_track().is_some() {
                other.extend([
                    Preview, Back, Forward, Previous, Next, Start, Ending, Louder, Quieter,
                ]);
            }
            if app.active_tab != Tab::Database {
                other.push(Sidebar);
            }
            if matches!(selection(app), Some(Item::Track(..))) && !list.contains(&Info) {
                other.push(Info);
            }
            if !list.contains(&Create) {
                other.push(Create);
            }
            other.sort_by_key(|a| {
                (
                    !prefs.commands.contains(a),
                    std::cmp::Reverse(prefs.usage.get(a).copied().unwrap_or(0)),
                )
            });
            if query.is_empty() {
                other.retain(|a| prefs.commands.contains(a) || prefs.usage.contains_key(a));
                other.truncate(prefs.commands.len() + 3);
            }
            list.extend(other);
        }
        for a in list {
            let mut label = a.name(l).to_string();
            if a == BroadcastStart && app.audio.broadcast.next().is_none() {
                label = l.tr(
                    "Broadcast: play the list again",
                    "Diffusion : rejouer la liste",
                    "Difusión: volver a reproducir la lista",
                ).into();
            }
            if p.item.is_none() && matches!(a, Playlist | SelectionPlaylist | DeleteSelection) {
                let count = if a == DeleteSelection {
                    if delete_count == 1 {
                        label = DeleteTrack.name(l).to_string();
                    }
                    delete_count
                } else if p.basket.is_empty() {
                    app.music.selected_ids().len()
                } else {
                    p.basket.len()
                };
                label.push_str(&format!(" ({count})"));
            }
            if a == Create
                && app.active_tab == Tab::Music
                && matches!(app.music.selected_ids().len(), 3 | 4)
            {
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
        if query.is_empty() {
            for &id in &prefs.tandas {
                if let Some((_, name, _)) = p.tandas.iter().find(|t| t.0 == id) {
                    rows.push(Row {
                        label: name.clone(),
                        detail: tab_label(Tab::Tandas, l).into(),
                        choice: Choice::Result(Item::Tanda(id)),
                    });
                }
            }
            for (i, q) in prefs.recent.iter().enumerate() {
                rows.push(Row {
                    label: q.clone(),
                    detail: String::new(),
                    choice: Choice::Recall(i),
                });
            }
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
        if query.is_empty() {
            return rows;
        }
    }
    let limit = if source.is_some() { 100 + expanded } else { 8 };
    let mut groups = Vec::new();
    for tab in SOURCES {
        if source.is_some_and(|s| s != tab) {
            continue;
        }
        let group = results(app, p, &parsed, tab, limit);
        if !group.is_empty() {
            groups.push(group);
        }
    }
    let phrase = words.concat();
    let priority = |g: &Vec<Row>| {
        let label = catalog::key(&g[0].label);
        if label == phrase {
            0
        } else if label.starts_with(&phrase) {
            1
        } else {
            2
        }
    };
    groups.sort_by_key(priority);
    // Keep source headings together, but put an exact title ahead of a partial command.
    if !phrase.is_empty() && groups.first().is_some_and(|g| priority(g) == 0) {
        rows.splice(0..0, groups.remove(0));
    }
    rows.extend(groups.into_iter().flatten());
    let mut suggestions = completions(raw, l);
    suggestions.extend(rows);
    suggestions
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
        matches!(q.transport, Transport::Idle),
        matches!(q.transport, Transport::Playing { fade: Some(_), .. }),
    ));
    let available =
        matches!(p.item,Some(Item::Track(id,Tab::Database)) if app.discovery_has_file(id));
    let files = app.discovery_files.as_ref().map(|m| m.len());
    let likes = app
        .catalog
        .as_ref()
        .map_or(0, |(db, _)| db.liked_tracks.len());
    let duration_changed = p.duration_revision != app.audio.durations_revision
        && p.query.text.contains(':')
        && Query::parse(split(&p.query.text).1).duration();
    if p.last.as_deref() == Some(&p.query.text)
        && p.transport == transport
        && p.available == available
        && p.file_count == files
        && (p.item.is_some() || p.like_count == likes)
        && !duration_changed
    {
        return false;
    }
    // Never redirect Enter to a new command when playback changes under the cursor.
    let same_query = p.last.as_deref() == Some(&p.query.text);
    let previous = p.index.and_then(|i| p.rows.get(i)).map(|r| r.choice);
    if p.transport.is_some_and(|t| {
        t.0 != q.current() || t.1 != matches!(q.transport, Transport::Playing { .. })
    }) {
        if let Ok((_, s)) = &app.catalog {
            app.commands.popup.as_mut().unwrap().played = play_history(s);
        }
    }
    let p = app.commands.popup.as_ref().unwrap();
    let result = rows(app, p);
    // Avoid filesystem probes on every frame of the preview waveform.
    let mut unavailable = HashSet::new();
    if let Ok((db, _)) = &app.catalog {
        let items = result
            .iter()
            .filter_map(|row| match row.choice {
                Choice::Result(item) => Some(item),
                _ => None,
            })
            .chain(p.item);
        for item in items {
            if let Item::Track(id, tab @ (Tab::Music | Tab::Cortinas)) = item {
                if p.track(db, id, tab)
                    .is_none_or(|t| t.playback_path().is_none() || t.missing_file())
                {
                    unavailable.insert(id);
                }
            }
        }
    }
    let p = app.commands.popup.as_mut().unwrap();
    p.unavailable = unavailable;
    p.hover = None;
    p.range = None;
    if !same_query {
        p.scroll_id = p.scroll_id.wrapping_add(1);
    }
    if p.last.is_some() && !same_query {
        p.expanded = 0;
    }
    p.rows = result;
    let availability_changed =
        p.available != available || files != p.file_count || duration_changed;
    p.file_count = files;
    p.like_count = likes;
    p.duration_revision = app.audio.durations_revision;
    p.available = available;
    p.transport = transport;
    p.last = Some(p.query.text.clone());
    p.index = (!same_query && !p.rows.is_empty() && !p.rows[0].choice.needs_confirmation())
        .then_some(0);
    if same_query
        && previous.is_some()
        && (availability_changed || matches!(previous, Some(Choice::Result(_))))
    {
        p.index = p.rows.iter().position(|r| Some(r.choice) == previous);
    } else if duration_changed
        && previous.is_none()
        && !p.rows.is_empty()
        && matches!(p.rows[0].choice, Choice::Result(_))
    {
        p.index = Some(0);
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
        Choice::Recall(i) => {
            let Some(query) = app.commands.prefs.recent.get(i) else {
                return;
            };
            p.query = TextEdit::new(query);
            p.adding = None;
        }
        Choice::Complete(field) => {
            let (_, raw) = split(&p.query.text);
            let at = p.query.text.len() - raw.split_whitespace().last().map_or(0, str::len);
            p.query = TextEdit::new(format!("{}{field}", &p.query.text[..at]));
        }
        Choice::More(tab) => {
            let filter = prefix(tab);
            let at = p.rows.iter().position(|r| r.choice == choice).unwrap_or(0);
            if p.append.is_some() || p.query.text.trim_start().to_lowercase().starts_with(filter) {
                p.expanded += 100;
            } else {
                p.query = TextEdit::new(format!("{filter}{}", p.query.text));
                p.query.focused = true;
            }
            p.last = None;
            refresh(app);
            let p = app.commands.popup.as_mut().unwrap();
            p.index = Some(if p.expanded == 0 { 8 } else { at }).filter(|&i| i < p.rows.len());
            if let Some(i) = p.index {
                tx.scroll_into_view(format!("command-{i}"));
            }
            tx.focus("command-search", true);
            return;
        }
        Choice::AddFrom(tab) => {
            p.adding = Some(tab);
            p.query = TextEdit::new(prefix(tab));
            p.query.focused = true;
        }
        Choice::Result(Item::Tanda(id)) if p.append.is_some() => {
            let track = p.append.as_ref().unwrap().track;
            app.commands.popup = None;
            tx.blur();
            tandas::append_track(app, id, track);
            return;
        }
        Choice::Result(item) => {
            p.previous = Some(choice);
            p.item = Some(item);
            p.last = None;
            remember(app, None, None);
        }
        Choice::Command(a) => {
            let keep_open = matches!(
                a, Preview | Listen | Back | Forward | Start | Ending | Previous | Next | Louder | Quieter
            );
            if p.append.is_some() && !keep_open {
                return;
            }
            if matches!(a, Playlist | SelectionPlaylist | DeleteSelection) && p.item.is_none() && !p.basket.is_empty()
            {
                batch(app, a, tx);
                return;
            }
            let item = p.item.or_else(|| {
                if a == GenerateFromTrack {
                    if let [id] = p.basket.as_slice() {
                        return Some(Item::Track(*id, Tab::Music));
                    }
                }
                p.index.and_then(|i| match p.rows[i].choice {
                    Choice::Result(item) => Some(item),
                    _ => None,
                })
            });
            if item.is_some() && a != Info && !actions(app, item).contains(&a) {
                return;
            }
            remember(app, Some(a), item);
            if a == Append {
                if let Some(source) = item.or_else(|| selection(app)) {
                    if let Some(track) = local_id(app, Choice::Result(source)) {
                        let p = app.commands.popup.as_mut().unwrap();
                        p.append = Some(AppendTarget {
                            track,
                            query: std::mem::take(&mut p.query),
                            item: p.item.replace(source),
                            selected: p.selected(),
                            expanded: std::mem::take(&mut p.expanded),
                        });
                        p.last = None;
                        refresh(app);
                        tx.focus_when_shown("command-search", true);
                        return;
                    }
                }
            }
            if !keep_open {
                app.commands.popup = None;
                tx.blur();
            }
            if a == Preview {
                if let Ok((_, s)) = &app.catalog {
                    app.audio.toggle_preview(s);
                }
            } else {
                run(app, a, item, tx);
            }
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

fn local_id(app: &App, choice: Choice) -> Option<i64> {
    match choice {
        Choice::Result(Item::Track(id, Tab::Music | Tab::Cortinas)) => Some(id),
        Choice::Result(Item::Track(id, Tab::Database)) => {
            let files = app.discovery_files.as_ref()?.get(&id)?;
            if let [id] = files.tracks.as_slice() {
                Some(*id)
            } else {
                None
            }
        }
        _ => None,
    }
}

fn select_track(app: &mut App, i: usize, range: bool, tx: &mut Tx) {
    let Some(p) = app.commands.popup.as_ref() else {
        return;
    };
    let mut ids = p.basket.clone();
    let mut anchor = None;
    if range {
        let (start, base) = p
            .range
            .clone()
            .unwrap_or_else(|| (p.index.unwrap_or(i), ids.clone()));
        ids = base.clone();
        anchor = Some((start, base));
        for r in p.rows.iter().take(start.max(i) + 1).skip(start.min(i)) {
            if let Some(id) = local_id(app, r.choice) {
                if !ids.contains(&id) {
                    ids.push(id);
                }
            }
        }
    } else if let Some(id) = p.rows.get(i).and_then(|r| local_id(app, r.choice)) {
        if let Some(n) = ids.iter().position(|v| *v == id) {
            ids.remove(n);
        } else {
            ids.push(id);
        }
    }
    let p = app.commands.popup.as_mut().unwrap();
    p.range = anchor;
    p.basket = ids;
    p.index = Some(i);
    tx.focus("command-search", true);
    tx.scroll_into_view(format!("command-{i}"));
}

fn batch_allowed(app: &App, p: &Popup, a: Action) -> bool {
    let Ok((db, _)) = &app.catalog else {
        return false;
    };
    let mut regular = 0;
    for &id in &p.basket {
        let Some(t) = p.track(db, id, Tab::Music) else {
            return false;
        };
        if a == DeleteSelection && !music_ui::has_absolute_file(t) {
            return false;
        }
        regular += usize::from(!t.is_cortina);
    }
    !p.basket.is_empty()
        && match a {
            Create => matches!(regular, 3 | 4) && regular == p.basket.len(),
            Playlist | SelectionPlaylist => regular == 0 || regular == p.basket.len(),
            Add | DeleteSelection => true,
            _ => false,
        }
}

fn batch(app: &mut App, a: Action, tx: &mut Tx) {
    let Some(p) = app.commands.popup.as_ref() else {
        return;
    };
    if a == Clear {
        let p = app.commands.popup.as_mut().unwrap();
        p.basket.clear();
        p.range = None;
        p.last = None;
        refresh(app);
        return;
    }
    if !batch_allowed(app, p, a) {
        return;
    }
    remember(app, None, None);
    let Some(p) = app.commands.popup.take() else {
        return;
    };
    tx.blur();
    match a {
        Add => {
            let tracks = p.basket.iter().map(|&id| (p.tracks[&id], id)).collect();
            music_ui::enqueue_palette(app, tracks);
            if app.error.is_some() {
                app.commands.popup = Some(p);
            }
        }
        Playlist => {
            music_ui::load_playlists(app);
            app.music.choose_palette_playlist(p.basket);
        }
        SelectionPlaylist => {
            let Ok((db, _)) = &app.catalog else { return };
            let tab = if p
                .track(db, p.basket[0], Tab::Music)
                .is_some_and(|t| t.is_cortina)
            {
                Tab::Cortinas
            } else {
                Tab::Music
            };
            music_ui::create_playlist_with_tracks(app, p.basket, tab);
        }
        DeleteSelection => {
            let Ok((db, _)) = &app.catalog else { return };
            let files = p.basket.iter().map(|&id| {
                Some((id, p.track(db, id, Tab::Music)?.file_path.clone()?))
            }).collect::<Option<Vec<_>>>();
            if let Some(files) = files {
                music_ui::prepare_track_deletion(app, files);
            }
        }
        Create => tandas::open(app, p.basket),
        _ => {}
    }
}

fn preview_step(app: &mut App, forward: bool, tx: &mut Tx) {
    let Some(p) = app.commands.popup.as_ref() else {
        return;
    };
    if p.item.is_some() {
        return;
    }
    let start = p.index.unwrap_or(0);
    let len = p.rows.len();
    let next = (1..=len)
        .map(|n| {
            if forward {
                (start + n) % len
            } else {
                (start + len - n) % len
            }
        })
        .find(|&i| {
            matches!(p.rows[i].choice, Choice::Result(item)
            if actions(app,Some(item)).contains(&Listen))
        });
    if let Some(i) = next {
        app.commands.popup.as_mut().unwrap().index = Some(i);
        tx.scroll_into_view(format!("command-{i}"));
        activate(app, Choice::Command(Listen), tx);
    }
}

fn popup_key(app: &mut App, e: &KeyEvent, tx: &mut Tx) -> bool {
    refresh(app);
    if e.mods == Mods::default() && matches!(&e.key, Key::Text(s) if s == " ") {
        if tx.text_focused() {
            return false;
        }
        if tx.key_repeat() || app.audio.preview_track().is_some() {
            if !tx.key_repeat() {
                app.audio.clear_preview();
            }
            return true;
        }
    }
    let shortcut = app.commands.lookup(e, tx);
    let Some(p) = app.commands.popup.as_mut() else {
        return false;
    };
    if e.mods.shift
        && !e.mods.cmd
        && !e.mods.ctrl
        && !e.mods.alt
        && p.item.is_none()
        && matches!(e.key, Key::Up | Key::Down)
        && !p.rows.is_empty()
    {
        let at = p.index.unwrap_or(0);
        let i = if e.key == Key::Up {
            at.saturating_sub(1)
        } else {
            (at + 1).min(p.rows.len() - 1)
        };
        select_track(app, i, true, tx);
        return true;
    }
    if e.mods.cmd || e.mods.ctrl || e.mods.alt {
        if shortcut == Some(Mark) && p.item.is_none() {
            if let Some(i) = p.index.filter(|_| !tx.key_repeat()) {
                select_track(app, i, false, tx);
            }
            return true;
        }
        if let Some(a @ (Create | Playlist | SelectionPlaylist | DeleteSelection | Add | Clear)) = shortcut {
            if !p.basket.is_empty() && p.item.is_none() {
                if !tx.key_repeat() {
                    batch(app, a, tx);
                }
                return true;
            }
        }
        if let Some(a @ (Back | Forward | Start | Ending | Louder | Quieter | Next | Previous)) =
            shortcut
        {
            if matches!(a, Next | Previous)
                && p.item.is_none()
                && !matches!(p.selected(), Some(Choice::Result(Item::Tanda(_))))
            {
                preview_step(app, a == Next, tx);
            } else {
                AudioUi::command(app, a);
            }
            return true;
        }
    }
    if let Some(a @ (Listen | Add | Info | Edit | Append | Playlist | Duplicate | Open | Reveal | DeleteTrack)) =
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
        Key::Left | Key::Right if p.item.is_none() => {
            let current = split(&p.query.text).0;
            let at = CATEGORIES
                .iter()
                .position(|&tab| tab == current)
                .unwrap_or(0);
            let step = if e.key == Key::Right {
                1
            } else {
                CATEGORIES.len() - 1
            };
            select_category(app, CATEGORIES[(at + step) % CATEGORIES.len()], tx);
        }
        Key::Backspace if p.append.is_some() && !p.query.text.is_empty() => return false,
        Key::Backspace if p.item.is_none() && !split(&p.query.text).1.is_empty() => {
            return false;
        }
        Key::Backspace if tx.key_repeat() => {}
        Key::Backspace if p.item.is_none() && split(&p.query.text).0.is_some() => {
            select_category(app, None, tx);
        }
        Key::Escape | Key::Backspace => {
            if let Some(previous) = p.append.take() {
                p.query = previous.query;
                p.item = previous.item;
                p.expanded = previous.expanded;
                p.last = None;
                if p.item.is_none() {
                    tx.focus_when_shown("command-search", true);
                }
                refresh(app);
                let p = app.commands.popup.as_mut().unwrap();
                p.index = p.rows.iter().position(|row| Some(row.choice) == previous.selected);
                if let Some(i) = p.index {
                    tx.scroll_into_view(format!("command-{i}"));
                }
            } else if p.item.take().is_some() {
                p.last = None;
                refresh(app);
                tx.focus_when_shown("command-search", true);
                if let Some(i) = app.commands.popup.as_ref().and_then(|p| p.index) {
                    tx.scroll_into_view(format!("command-{i}"));
                }
            } else {
                app.commands.popup = None;
            }
        }
        Key::Up | Key::Down if n > 0 => {
            p.range = None;
            p.index = Some(if e.key == Key::Up {
                (p.index.unwrap_or(0) + n - 1) % n
            } else {
                p.index.map_or(0, |i| (i + 1) % n)
            });
            tx.scroll_into_view(format!("command-{}", p.index.unwrap()));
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
    view::render(app, p, size, layers, l);
}
