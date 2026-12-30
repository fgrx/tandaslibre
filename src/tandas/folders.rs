use super::TANDAS_SCROLL;
use crate::{
    appearance::{IconButton, Role},
    audio_ui::FOLDER_ICON,
    catalog::Tab,
    i18n::Language,
    music_ui::{self, ADD_ICON, EDIT_ICON},
    ui::{self, App, DragViewport},
};
use rune::{
    col, el, row, text, Drag, El, HasPopup, Phase, Pick, ScrollSpec, TextEdit, Tx,
};
use rune_kit::{
    ButtonVariant, Checkbox, Dialog, IconButtonVariant, Kit, Menu, MenuItem, Placement,
    SelectAppearance, TextInput,
};
use rusqlite::{params, Connection};
use std::collections::{HashMap, HashSet};
use crate::broadcast::QueueTarget;

pub(crate) const SIDEBAR: &str = "tanda-sidebar";
const SCROLL: &str = "tanda-folder-scroll";
const PARENT_SELECT: &str = "tanda-folder-parent";
const EDIT_WIDTH: f32 = 420.0;
const ROW_HEIGHT: f32 = 28.0;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Scope {
    #[default]
    All,
    Unfiled,
    Folder(i64),
}

impl Scope {
    fn label(self, lang: Language) -> &'static str {
        match self {
            Self::All => lang.tr("All tandas", "Toutes les tandas", "Todas las tandas"),
            Self::Unfiled => lang.tr("No folder", "Sans dossier", "Sin carpeta"),
            Self::Folder(_) => unreachable!("a folder has its own name"),
        }
    }

    fn folder(self) -> Option<i64> {
        match self {
            Self::Folder(id) => Some(id),
            _ => None,
        }
    }
}

struct Folder {
    id: i64,
    parent: Option<i64>,
    name: String,
    icon: Option<String>,
}

#[derive(Default)]
struct Library {
    folders: HashMap<i64, Folder>,
    children: HashMap<Option<i64>, Vec<i64>>,
    memberships: HashMap<i64, HashMap<i64, i64>>, // tanda ID → folder ID → membership ID
}

impl Library {
    fn read(db: &Connection) -> rusqlite::Result<Self> {
        let mut library = Self::default();
        let mut folders = db.prepare(
            "SELECT id, parent_id, name, icon FROM tanda_folders ORDER BY name COLLATE NOCASE, id",
        )?;
        for folder in folders.query_map([], |row| {
            Ok(Folder {
                id: row.get(0)?,
                parent: row.get(1)?,
                name: row.get(2)?,
                icon: row.get(3)?,
            })
        })? {
            let folder = folder?;
            library
                .children
                .entry(folder.parent)
                .or_default()
                .push(folder.id);
            library.folders.insert(folder.id, folder);
        }
        let mut links = db.prepare("SELECT tanda_id, folder_id, id FROM tanda_folder_tandas")?;
        let mut rows = links.query([])?;
        while let Some(row) = rows.next()? {
            library
                .memberships
                .entry(row.get(0)?)
                .or_default()
                .insert(row.get(1)?, row.get(2)?);
        }
        Ok(library)
    }

    fn children(&self, parent: Option<i64>) -> &[i64] {
        self.children.get(&parent).map_or(&[], Vec::as_slice)
    }

    fn ancestors(&self, parent: Option<i64>) -> impl Iterator<Item = &Folder> {
        std::iter::successors(parent.and_then(|id| self.folders.get(&id)), |folder| {
            self.folders.get(&folder.parent?)
        })
    }

    fn path(&self, id: i64) -> String {
        let mut names: Vec<_> = self
            .ancestors(Some(id))
            .map(|folder| folder.name.as_str())
            .collect();
        names.reverse();
        names.join(" / ")
    }

    fn tree(&self, descend: impl Fn(i64) -> bool) -> impl Iterator<Item = (&Folder, usize)> {
        let mut stack: Vec<_> = self
            .children(None)
            .iter()
            .rev()
            .map(|&id| (id, 0))
            .collect();
        std::iter::from_fn(move || {
            let (id, depth) = stack.pop()?;
            if descend(id) {
                stack.extend(
                    self.children(Some(id))
                        .iter()
                        .rev()
                        .map(|&id| (id, depth + 1)),
                );
            }
            Some((&self.folders[&id], depth))
        })
    }
}

struct EditFolder {
    id: Option<i64>,
    name: TextEdit,
    parent: Option<i64>,
    icon: Option<String>,
    deleting: bool,
}

struct EditMemberships {
    tanda: i64,
    original: HashSet<i64>,
    selected: HashSet<i64>,
}

struct MoveTanda {
    tanda: i64,
    from: Option<i64>,
    destination: Option<i64>,
}

#[derive(Clone, Copy)]
struct DropTanda {
    tanda: i64,
    from: i64,
    to: i64,
}

#[derive(Default)]
pub(crate) struct State {
    library: Library,
    scope: Scope,
    expanded: HashSet<i64>,
    edit: Option<EditFolder>,
    actions: Option<i64>,
    memberships: Option<EditMemberships>,
    moving: Option<MoveTanda>,
    pending_drop: Option<DropTanda>,
    viewport: DragViewport,
    drag: Option<CardDrag>,
}

impl State {
    pub(crate) fn show_created(&mut self, folder: Option<i64>) {
        self.scope = folder.map_or(Scope::All, Scope::Folder);
    }

    pub(crate) fn dragging_card(&self) -> bool {
        self.drag.as_ref().is_some_and(|drag| drag.preview_at.is_some())
    }

    pub(crate) fn insertion(&self) -> Option<QueueTarget> {
        self.drag.as_ref()?.broadcast.insertion
    }

    pub(crate) fn close_overlays(&mut self) {
        self.edit = None;
        self.actions = None;
        self.memberships = None;
        self.moving = None;
        self.pending_drop = None;
        self.drag = None;
    }

    pub(super) fn selected_folder(&self) -> Option<i64> {
        self.scope.folder()
    }

    pub(super) fn is_dragging(&self, tanda: i64) -> bool {
        self.drag
            .as_ref()
            .is_some_and(|drag| drag.tanda == tanda && drag.preview_at.is_some())
    }

    pub(super) fn title(&self, lang: Language) -> &str {
        match self.scope {
            Scope::Folder(id) => &self.library.folders[&id].name,
            scope => scope.label(lang),
        }
    }

    pub(super) fn includes(&self, tanda: i64) -> bool {
        match self.scope {
            Scope::All => true,
            Scope::Unfiled => !self.library.memberships.contains_key(&tanda),
            Scope::Folder(id) => self
                .library
                .memberships
                .get(&tanda)
                .is_some_and(|ids| ids.contains_key(&id)),
        }
    }

    pub(super) fn addition_order(&self, tanda: i64) -> Option<i64> {
        let folder = self.selected_folder()?;
        self.library.memberships.get(&tanda)?.get(&folder).copied()
    }

    fn reload(&mut self, library: Library) {
        self.library = library;
        self.expanded
            .retain(|id| self.library.folders.contains_key(id));
        if self
            .selected_folder()
            .is_some_and(|id| !self.library.folders.contains_key(&id))
        {
            self.scope = Scope::All;
        }
    }
}

pub(super) fn load(app: &mut App) {
    let Ok((_, settings)) = &app.catalog else {
        return;
    };
    match Library::read(&settings.db) {
        Ok(library) => app.music.tanda_folders.reload(library),
        Err(error) => {
            app.error = Some((
                app.language().tr(
                    "Could not load tanda folders",
                    "Impossible de charger les dossiers de tandas",
                    "No se pudieron cargar las carpetas de tandas",
                ),
                error.to_string(),
            ));
        }
    }
}

fn write<T>(app: &mut App, edit: impl FnOnce(&Connection) -> rusqlite::Result<T>) -> Option<T> {
    let Ok((_, settings)) = &mut app.catalog else {
        return None;
    };
    let result = (|| {
        let tx = settings.record(crate::history::Action::TandaFolder)?;
        let value = edit(&tx)?;
        let library = Library::read(&tx)?;
        tx.commit()?;
        Ok::<_, rusqlite::Error>((value, library))
    })();
    match result {
        Ok((value, library)) => {
            app.music.tanda_folders.reload(library);
            Some(value)
        }
        Err(error) => {
            app.error = Some((
                app.language().tr(
                    "Could not update tanda folders",
                    "Impossible de modifier les dossiers de tandas",
                    "No se pudieron actualizar las carpetas de tandas",
                ),
                error.to_string(),
            ));
            None
        }
    }
}

pub(super) fn add_to_folder(db: &Connection, tanda: i64, folder: i64) -> rusqlite::Result<()> {
    db.execute(
        "INSERT INTO tanda_folder_tandas (tanda_id, folder_id) VALUES (?1, ?2)
         ON CONFLICT (tanda_id, folder_id) DO NOTHING",
        params![tanda, folder],
    )?;
    Ok(())
}

pub(crate) fn snapshot(app: &mut App, name: &str, ids: &[i64]) -> bool {
    let Some(id) = write(app, |db| {
        let id = db.query_row("INSERT INTO tanda_folders(name) VALUES (?) RETURNING id",
            [name], |r| r.get(0))?;
        for &tanda in ids { add_to_folder(db, tanda, id)?; }
        Ok(id)
    }) else { return false };
    app.music.smart.clear(Tab::Tandas);
    app.music.tanda_folders.show_created(Some(id));
    app.music.tanda_filters = Default::default();
    app.music.tanda_filters.sort = super::TandaSort::FolderAddition;
    true
}

fn remove_from_folder(db: &Connection, tanda: i64, folder: i64) -> rusqlite::Result<()> {
    db.execute(
        "DELETE FROM tanda_folder_tandas WHERE tanda_id = ?1 AND folder_id = ?2",
        params![tanda, folder],
    )?;
    Ok(())
}

pub(super) fn remove_card_from_folder(app: &mut App, tanda: i64, folder: i64) {
    if write(app, |db| remove_from_folder(db, tanda, folder)).is_some() {
        app.notify(app.language().tr(
            "Tanda removed from the playlist",
            "Tanda retirée de la playlist",
            "Tanda quitada de la lista",
        ));
    }
}

fn move_tanda(app: &mut App, tanda: i64, from: Option<i64>, to: i64) -> bool {
    if from == Some(to) {
        return false;
    }
    let saved = write(app, |db| {
        add_to_folder(db, tanda, to)?;
        if let Some(from) = from {
            remove_from_folder(db, tanda, from)?;
        }
        Ok(())
    })
    .is_some();
    if saved {
        app.notify(app.language().tr(
            "Tanda filing saved",
            "Classement enregistré",
            "Clasificación guardada",
        ));
    }
    saved
}

fn save_folder(app: &mut App, tx: &mut Tx) {
    let Some(edit) = &app.music.tanda_folders.edit else {
        return;
    };
    let name = edit.name.text.trim().to_owned();
    if name.is_empty() {
        return;
    }
    let (id, parent, icon) = (edit.id, edit.parent, edit.icon.clone());
    let Some(saved) = write(app, |db| {
        if let Some(id) = id {
            let changed = db.execute(
                "WITH RECURSIVE descendants(id) AS (
                     SELECT ?1 UNION SELECT f.id FROM tanda_folders f JOIN descendants d ON f.parent_id = d.id
                 )
                 UPDATE tanda_folders SET name = ?2, parent_id = ?3, icon = ?4
                 WHERE id = ?1 AND NOT EXISTS (SELECT 1 FROM descendants WHERE id = ?3)",
                params![id, name, parent, icon],
            )?;
            if changed == 0 {
                return Err(rusqlite::Error::QueryReturnedNoRows);
            }
            Ok(id)
        } else {
            db.query_row(
                "INSERT INTO tanda_folders (name, parent_id, icon) VALUES (?1, ?2, ?3) RETURNING id",
                params![name, parent, icon],
                |row| row.get(0),
            )
        }
    }) else {
        return;
    };
    let state = &mut app.music.tanda_folders;
    state
        .expanded
        .extend(state.library.ancestors(parent).map(|folder| folder.id));
    if id.is_none() {
        select_scope(app, Scope::Folder(saved), tx);
    }
    close_edit(app);
    app.notify(
        app.language()
            .tr("Folder saved", "Dossier enregistré", "Carpeta guardada"),
    );
}

fn delete_folder(app: &mut App, id: i64, tx: &mut Tx) {
    let scope = app.music.tanda_folders.scope;
    if write(app, |db| {
        db.execute("DELETE FROM tanda_folders WHERE id = ?1", [id])?;
        Ok(())
    })
    .is_some()
    {
        if app.music.tanda_folders.scope != scope {
            reset_scroll(app, tx);
        }
        close_edit(app);
        app.notify(app.language().tr(
            "Folder deleted. Tandas kept.",
            "Dossier supprimé. Tandas conservées.",
            "Carpeta eliminada. Tandas conservadas.",
        ));
    }
}

fn save_memberships(app: &mut App) {
    let Some(edit) = &app.music.tanda_folders.memberships else {
        return;
    };
    let tanda = edit.tanda;
    let removed: Vec<_> = edit.original.difference(&edit.selected).copied().collect();
    let added: Vec<_> = edit.selected.difference(&edit.original).copied().collect();
    if write(app, |db| {
        for folder in added {
            add_to_folder(db, tanda, folder)?;
        }
        for folder in removed {
            remove_from_folder(db, tanda, folder)?;
        }
        Ok(())
    })
    .is_some()
    {
        app.music.tanda_folders.memberships = None;
        app.notify(app.language().tr(
            "Tanda filing saved",
            "Classement enregistré",
            "Clasificación guardada",
        ));
    }
}

fn reset_scroll(app: &App, tx: &mut Tx) {
    app.forget_tab_scroll(Tab::Tandas, TANDAS_SCROLL);
    tx.scroll_to_instant(TANDAS_SCROLL, 0.0, 0.0);
}

fn select_scope(app: &mut App, scope: Scope, tx: &mut Tx) {
    if app.music.smart.clear(Tab::Tandas) || app.music.tanda_folders.scope != scope {
        app.music.tanda_folders.scope = scope;
        reset_scroll(app, tx);
    }
}

fn new_label(lang: Language, parent: Option<i64>) -> &'static str {
    if parent.is_some() {
        lang.tr("New subfolder", "Nouveau sous-dossier", "Nueva subcarpeta")
    } else {
        lang.tr("New folder", "Nouveau dossier", "Nueva carpeta")
    }
}

pub(super) fn sidebar(app: &App) -> El {
    let kit = &app.panel_kit(Role::Sidebars);
    let lang = app.language();
    let state = &app.music.tanda_folders;
    let parent = state.selected_folder();
    let label = new_label(lang, parent);
    let entries = col().key(ui::SIDEBAR_ROWS).growth(crate::motion::growth()).w_full().gap(3.0).pr(5.0)
        .child(music_ui::smart::sidebar(app, &[])).children(
        state
            .library
            .tree(|id| state.expanded.contains(&id))
            .map(|(folder, depth)| folder_row(app, kit, folder, depth)),
    );
    let viewport = app.tab_scroll_for(
        Tab::Tandas,
        SCROLL,
        state
            .viewport
            .bind(col().w_full().grow(1.0).min_h(0.0).child(entries)),
    );
    col()
        .key(SIDEBAR)
        .w(196.0)
        .min_h(0.0)
        .padding(10.0)
        .gap(6.0)
        .fill(kit.c.layer_01)
        .child(
            row()
                .center_y()
                .gap(4.0)
                .child(
                    text(lang.tr("Folders", "Dossiers", "Carpetas"))
                        .font(kit.ty.body_medium)
                        .color(kit.c.text_base)
                        .grow(1.0),
                )
                .child(
                    IconButton::new(&ADD_ICON)
                        .variant(IconButtonVariant::Ghost)
                        .label(label)
                        .help(label)
                        .on_press(move |s: &mut App| {
                            s.music.tanda_folders.edit = Some(EditFolder {
                                id: None,
                                name: TextEdit::default(),
                                parent,
                                icon: None,
                                deleting: false,
                            });
                        })
                        .build(kit)
                        .key("tanda-folder-new")
                        .tab_always(true),
                ),
        )
        .children(
            [
                (Scope::All, &ui::TANDAS_TAB_ICON, "tanda-folder-all"),
                (Scope::Unfiled, &FOLDER_ICON, "tanda-folder-unfiled"),
            ]
            .map(|(scope, glyph, key)| {
                music_ui::sidebar_button(scope.label(lang), glyph, state.scope == scope && !app.music.smart.selected(Tab::Tandas), false)
                    .on_press_tx(move |s, tx| select_scope(s, scope, tx))
                    .build(kit)
                    .press_on_return()
                    .tab_always(true)
                    .key(key)
                    .w_full()
                    .h(ROW_HEIGHT)
                    .justify_start()
            }),
        )
        .child(kit.scroll_bar(viewport).grow(1.0).min_h(0.0))
}

fn folder_row(app: &App, kit: &Kit, folder: &Folder, depth: usize) -> El {
    let id = folder.id;
    let state = &app.music.tanda_folders;
    let active = state.scope == Scope::Folder(id);
    let receiving = state.drag.as_ref().and_then(|drag| drag.target) == Some(id);
    let open = state.expanded.contains(&id);
    let lang = app.language();
    let mut target = music_ui::sidebar_button(
        &folder.name,
        music_ui::custom_icon(folder.icon.as_deref(), &FOLDER_ICON),
        active || receiving,
        false,
    )
    .on_press_tx(move |s, tx| select_scope(s, Scope::Folder(id), tx))
    .build(kit)
    .press_on_return()
    .key(format!("tanda-folder-{id}"))
    .grow(1.0)
    .min_w(0.0)
    .shrink()
    .h(ROW_HEIGHT)
    .justify_start();
    if receiving {
        target = target.border(2.0, kit.c.border_focus);
    }
    let expand = (!state.library.children(Some(id)).is_empty()).then(|| {
        let label = if open {
            lang.tr("Collapse folder", "Replier le dossier", "Contraer carpeta")
        } else {
            lang.tr("Expand folder", "Déplier le dossier", "Desplegar carpeta")
        };
        IconButton::new(kit.glyph.triangle_right)
            .label(format!("{label} : {}", folder.name))
            .help(label)
            .variant(IconButtonVariant::Ghost)
            .on_press(move |s: &mut App| {
                let expanded = &mut s.music.tanda_folders.expanded;
                if open {
                    expanded.remove(&id);
                } else {
                    expanded.insert(id);
                }
            })
            .build(kit)
            .press_on_return()
            .key(format!("tanda-folder-expand-{id}"))
            .rotate(if open { std::f32::consts::FRAC_PI_2 } else { 0. })
            .rotate_motion(crate::motion::ease(0.18))
            .expanded(open)
            .w(20.0)
            .h(ROW_HEIGHT)
    });
    ui::sidebar_row()
        .key(format!("folder-row-{id}"))
        .transition(rune::Transition::opacity())
        .transition_motion(crate::motion::ease(0.18), crate::motion::ease(0.12))
        .w_full()
        .pl(depth.min(5) as f32 * 9.0)
        .center_y()
        .hit()
        .data(DropFolder(id))
        .child(target)
        .children(expand)
        .children(active.then(|| {
            let label = lang.tr("Edit folder", "Modifier le dossier", "Editar carpeta");
            IconButton::new(&EDIT_ICON)
                .variant(IconButtonVariant::Ghost)
                .label(label)
                .help(label)
                .on_press(move |s: &mut App| {
                    let state = &mut s.music.tanda_folders;
                    let folder = &state.library.folders[&id];
                    state.edit = Some(EditFolder {
                        id: Some(id),
                        name: TextEdit::new(&folder.name),
                        parent: folder.parent,
                        icon: folder.icon.clone(),
                        deleting: false,
                    });
                })
                .build(kit)
                .key("tanda-folder-edit")
                .w(24.0)
                .h(ROW_HEIGHT)
        }))
}

struct DropFolder(i64);

struct CardDrag {
    broadcast: music_ui::BroadcastDrag,
    tanda: i64,
    musical_type: String,
    titles: Vec<String>,
    from: Option<i64>,
    target: Option<i64>,
    preview_at: Option<[f32; 2]>,
}

pub(super) fn start_drag(app: &mut App, tanda: Option<i64>) {
    let source = tanda.and_then(|id| app.music.tandas.iter().find(|t| t.id == id));
    let lang = app.language();
    let state = &mut app.music.tanda_folders;
    state.drag = source.and_then(|tanda| {
        // Resolve labels once, so pointer movement never scans the music library.
        let catalog = &app.catalog.as_ref().ok()?.0;
        let tracks: Vec<_> = tanda.tracks.iter().map(|&id| catalog.find_track(id)).collect();
        let musical_type = super::card_type(&tanda.musical_type, tracks.iter().flatten()
            .map(|track| (track.track_type.as_str(), track.is_cortina)));
        Some(CardDrag {
            broadcast: music_ui::BroadcastDrag::default(),
            tanda: tanda.id,
            musical_type: musical_type.to_owned(),
            titles: tracks.iter().take(4).map(|&track| super::track_title(track, lang).to_owned()).collect(),
            from: state.selected_folder(),
            target: None,
            preview_at: None,
        })
    });
}

pub(crate) fn poll_drag(app: &mut App, now: f64, tx: &mut Tx) {
    if !app.music.tanda_folders.drag.as_mut().is_some_and(|d| d.broadcast.ready(now, tx)) {
        return;
    }
    // Switching tabs closes the library overlays, including their drag state.
    let source = app.music.tanda_folders.drag.take();
    app.music.tanda_drag = None;
    app.select_tab(Tab::Broadcast);
    app.music.tanda_folders.drag = source;
}

pub(crate) fn broadcast_target(app: &mut App, target: Option<QueueTarget>, dropping: bool) {
    let state = &mut app.music.tanda_folders;
    if dropping {
        if let (Some(source), Some(target)) = (state.drag.take(), target) {
            super::enqueue_tanda(app, source.tanda, target);
        }
    } else if let Some(source) = &mut state.drag {
        source.broadcast.insertion = target;
    }
}

pub(super) fn drag(app: &mut App, drag: &Drag, tx: &mut Tx) -> bool {
    let over_tab = app.over_tab(Tab::Broadcast, drag.window_point());
    let dragging_track = app.music.tanda_drag.is_some();
    let state = &mut app.music.tanda_folders;
    let Some(source) = &mut state.drag else {
        return false;
    };
    let from = source.from;
    let dropping = drag.phase == Phase::Up;
    let [x, y] = drag.window_point();
    let [left, top, width, height] = state.viewport.rect.get();
    let over_folders = (left..left + width).contains(&x) && (top..top + height).contains(&y);
    let moved = drag.dx.hypot(drag.dy) > 4.0;
    if drag.cancelled() {
        state.drag = None;
        return false;
    }
    source.broadcast.update(moved && over_tab, app.active_tab == Tab::Broadcast, tx);
    if moved && over_tab {
        source.preview_at = Some([x, y]);
        source.target = None;
        if dropping {
            let id = source.tanda;
            state.drag = None;
            app.select_tab(Tab::Broadcast);
            super::enqueue_tanda(app, id, QueueTarget::End);
        }
        return true;
    }
    if app.active_tab == Tab::Broadcast {
        source.preview_at = Some([x, y]);
        crate::broadcast_ui::drag_from_library(app, [x, y], dropping, tx);
        return true;
    }
    if dropping && (!moved || !over_folders) {
        if !moved {
            app.commands.tanda = (app.commands.tanda != Some(source.tanda)).then_some(source.tanda);
        }
        state.drag = None;
        return false;
    }
    source.preview_at = (moved && (!dragging_track || over_folders)).then_some([x, y]);
    if !moved || !over_folders {
        source.target = None;
        return false;
    }
    if !dropping {
        state.viewport.scroll_near_edge(SCROLL, [x, y], tx);
    }
    tx.element_at_in_with(
        SIDEBAR,
        x,
        y,
        Pick::new().interactive(true),
        move |s: &mut App, hit, _| {
            let target = hit
                .and_then(|hit| Some(hit.data::<DropFolder>()?.0))
                .filter(|&id| Some(id) != from);
            let state = &mut s.music.tanda_folders;
            if dropping {
                if let (Some(source), Some(target)) = (state.drag.take(), target) {
                    if let Some(from) = source.from {
                        state.pending_drop = Some(DropTanda {
                            tanda: source.tanda,
                            from,
                            to: target,
                        });
                    } else {
                        move_tanda(s, source.tanda, None, target);
                    }
                }
            } else if let Some(source) = &mut state.drag {
                source.target = target;
            }
        },
    );
    true
}

pub(crate) fn drag_preview(app: &App, size: [f32; 2]) -> Option<El> {
    let state = &app.music.tanda_folders;
    let drag = state.drag.as_ref()?;
    let [x, y] = drag.preview_at?;
    let tanda = app
        .music
        .tandas
        .iter()
        .find(|tanda| tanda.id == drag.tanda)?;
    let lang = app.language();
    let title = tanda
        .title
        .as_deref()
        .or(tanda.orchestra.as_deref())
        .unwrap_or_else(|| super::untitled(lang));
    let target = drag.target.and_then(|id| state.library.folders.get(&id));
    let musical_type = drag.musical_type.as_str();
    let color = app.track_color(None, musical_type, musical_type.eq_ignore_ascii_case("Cortina"));
    let subtitle = if app.over_tab(Tab::Broadcast, [x, y]) {
        lang.tr("Append to Broadcast", "Fin de diffusion", "Final de la difusión")
    } else if app.active_tab == Tab::Broadcast {
        lang.tr("Broadcast", "Diffusion", "Difusión")
    } else if let Some(folder) = target {
        &folder.name
    } else {
        tanda.orchestra.as_deref().filter(|name| *name != title).unwrap_or(musical_type)
    };
    let titles = drag.titles.iter().map(String::as_str).collect();
    Some(ui::drag_cards::preview(
        app, size, [x, y], ui::drag_cards::Hand::Tanda(tanda.tracks.len(), titles), color, title, subtitle,
    ))
}

fn membership_label(lang: Language) -> &'static str {
    lang.tr(
        "Tanda folders",
        "Dossiers de la tanda",
        "Carpetas de la tanda",
    )
}

pub(super) fn folder_actions(app: &App, kit: &Kit, tanda: i64) -> El {
    let label = membership_label(app.language());
    let open = app.music.tanda_folders.actions == Some(tanda);
    IconButton::new(&FOLDER_ICON)
        .variant(IconButtonVariant::Ghost)
        .label(label)
        .help(label)
        .on_press(move |s: &mut App| {
            s.music.tanda_folders.actions = (!open).then_some(tanda);
            s.open_select = None;
        })
        .build(kit)
        .key(format!("tanda-folder-actions-{tanda}-trigger"))
        .has_popup(HasPopup::Menu)
        .expanded(open)
}

fn folder_menu(app: &App, tanda: i64, layers: &mut Vec<El>) {
    let lang = app.language();
    Menu::new(format!("tanda-folder-actions-{tanda}"))
        .label(membership_label(lang))
        .open(true)
        .placement(Placement::BottomEnd)
        .on_close(|s: &mut App| s.music.tanda_folders.actions = None)
        .item(
            MenuItem::new(lang.tr(
                "Move or add to a folder",
                "Déplacer ou ajouter à un dossier",
                "Mover o añadir a una carpeta",
            ))
            .key("tanda-choose-destination")
            .on_select(move |s| move_card(s, tanda)),
        )
        .item(
            MenuItem::new(lang.tr("Manage folders", "Gérer les dossiers", "Gestionar carpetas"))
                .key("tanda-manage-folders")
                .on_select(move |s| manage_card(s, tanda)),
        )
        .build(&app.menu_kit(), layers);
}

pub(crate) fn move_card(app: &mut App, tanda: i64) {
    let state = &mut app.music.tanda_folders;
    let from = state.selected_folder().or_else(|| {
        let folders = state.library.memberships.get(&tanda)?;
        folders.keys().copied().next().filter(|_| folders.len() == 1)
    });
    state.actions = None;
    state.moving = Some(MoveTanda { tanda, from, destination: None });
}

pub(crate) fn manage_card(app: &mut App, tanda: i64) {
    let state = &mut app.music.tanda_folders;
    let original = state.library.memberships.get(&tanda).into_iter()
        .flat_map(|folders| folders.keys().copied()).collect::<HashSet<_>>();
    state.actions = None;
    state.memberships = Some(EditMemberships {
        tanda,
        selected: original.clone(),
        original,
    });
}

fn folder_select(
    app: &App,
    key: &'static str,
    label: &str,
    options: Vec<(Option<i64>, String)>,
    current: Option<i64>,
    choose: impl Fn(&mut App, Option<i64>) + Clone + 'static,
    layers: &mut Vec<El>,
) -> El {
    let kit = &app.dialog_kit();
    let selected = options.iter().position(|(id, _)| *id == current);
    let (ids, labels): (Vec<_>, Vec<_>) = options.into_iter().unzip();
    let placeholder = app.language().tr(
        "Choose a folder",
        "Choisir un dossier",
        "Elegir una carpeta",
    );
    let select = ui::select(
        app,
        key,
        label,
        labels,
        selected,
        placeholder,
        move |s, index| {
            choose(s, ids[index]);
        },
    )
    .appearance(SelectAppearance::Field)
    .fill()
    .menu_width(EDIT_WIDTH - 24.0)
    .build(kit, layers);
    ui::filter_field(kit, label, select)
}

fn destination_label(lang: Language) -> &'static str {
    lang.tr(
        "Destination folder",
        "Dossier de destination",
        "Carpeta de destino",
    )
}

pub(super) fn creation_folder_field(
    app: &App,
    current: Option<i64>,
    layers: &mut Vec<El>,
) -> Option<El> {
    let library = &app.music.tanda_folders.library;
    if library.folders.is_empty() {
        return None;
    }
    let lang = app.language();
    let mut options = vec![(None, Scope::Unfiled.label(lang).to_owned())];
    options.extend(
        library
            .tree(|_| true)
            .map(|(folder, _)| (Some(folder.id), library.path(folder.id))),
    );
    Some(folder_select(
        app,
        "tanda-creation-folder",
        destination_label(lang),
        options,
        current,
        |s, folder| {
            if let Some(form) = &mut s.music.tanda_form {
                form.folder = folder;
            }
        },
        layers,
    ))
}

fn close_move(app: &mut App) {
    app.music.tanda_folders.moving = None;
    app.open_select = None;
}

fn move_dialog(app: &App, form: &MoveTanda, layers: &mut Vec<El>) {
    let lang = app.language();
    let kit = &app.dialog_kit();
    let library = &app.music.tanda_folders.library;
    let mut popups = Vec::new();
    let mut body = col().w_full().padding(12.0).gap(12.0);
    if library.folders.is_empty() {
        body = body.child(empty_folders(lang, kit));
    } else {
        if let Some(memberships) = library.memberships.get(&form.tanda) {
            let mut options = vec![(
                None,
                lang.tr(
                    "Keep current folders",
                    "Conserver les dossiers actuels",
                    "Conservar las carpetas actuales",
                )
                .to_owned(),
            )];
            options.extend(
                library
                    .tree(|_| true)
                    .filter(|(folder, _)| memberships.contains_key(&folder.id))
                    .map(|(folder, _)| (Some(folder.id), library.path(folder.id))),
            );
            body = body.child(folder_select(
                app,
                "tanda-move-source",
                lang.tr("Source folder", "Dossier de départ", "Carpeta de origen"),
                options,
                form.from,
                |s, from| {
                    if let Some(form) = &mut s.music.tanda_folders.moving {
                        form.from = from;
                        if form.destination == from {
                            form.destination = None;
                        }
                    }
                },
                &mut popups,
            ));
        }
        let options: Vec<_> = library
            .tree(|_| true)
            .filter(|(folder, _)| Some(folder.id) != form.from)
            .map(|(folder, _)| (Some(folder.id), library.path(folder.id)))
            .collect();
        body = if options.is_empty() {
            body.child(ui::copy(
                lang.tr(
                    "There are no other folders.",
                    "Il n’y a pas d’autre dossier.",
                    "No hay otras carpetas.",
                ),
                kit,
            ))
        } else {
            body.child(folder_select(
                app,
                "tanda-move-destination",
                destination_label(lang),
                options,
                form.destination,
                |s, destination| {
                    if let Some(form) = &mut s.music.tanda_folders.moving {
                        form.destination = destination;
                    }
                },
                &mut popups,
            ))
        };
    }
    let mut actions = row()
        .w_full()
        .justify_end()
        .gap(8.0)
        .child(ui::action(lang.cancel()).on_press(close_move).build(kit));
    if !library.folders.is_empty() {
        let label = if form.from.is_some() {
            lang.tr("Move", "Déplacer", "Mover")
        } else {
            lang.tr("Add", "Ajouter", "Añadir")
        };
        let (tanda, from, to) = (form.tanda, form.from, form.destination);
        actions = actions.child(
            ui::action(label)
                .variant(ButtonVariant::Submit)
                .disabled(to.is_none())
                .on_press(move |s| {
                    if to.is_some_and(|to| move_tanda(s, tanda, from, to)) {
                        close_move(s);
                    }
                })
                .build(kit)
                .default_button()
                .key("tanda-move-confirm"),
        );
    }
    Dialog::new(
        "tanda-move-dialog",
        lang.tr(
            "Move or add to a folder",
            "Déplacer ou ajouter à un dossier",
            "Mover o añadir a una carpeta",
        ),
    )
    .open(true)
    .fit()
    .width(EDIT_WIDTH)
    .close_label(lang.close())
    .on_close(close_move)
    .child(body.child(actions))
    .build(kit, layers);
    layers.extend(popups);
}

fn drop_dialog(app: &App, drop: DropTanda, layers: &mut Vec<El>) {
    let lang = app.language();
    let kit = &app.dialog_kit();
    let library = &app.music.tanda_folders.library;
    let source = lang.tr("Source folder", "Dossier de départ", "Carpeta de origen");
    let destination = destination_label(lang);
    let separator = lang.tr(": ", "\u{a0}: ", ": ");
    let close = |s: &mut App| s.music.tanda_folders.pending_drop = None;
    let save = move |s: &mut App, from| {
        if move_tanda(s, drop.tanda, from, drop.to) {
            close(s);
        }
    };
    let actions = row()
        .w_full()
        .justify_end()
        .gap(8.0)
        .child(
            ui::action(lang.cancel())
                .on_press(close)
                .build(kit)
                .key("tanda-drop-cancel"),
        )
        .child(
            ui::action(lang.tr("Move", "Déplacer", "Mover"))
                .on_press(move |s| save(s, Some(drop.from)))
                .build(kit)
                .key("tanda-drop-move"),
        )
        .child(
            ui::action(lang.tr(
                "Add without moving",
                "Ajouter sans déplacer",
                "Añadir sin mover",
            ))
            .variant(ButtonVariant::Submit)
            .on_press(move |s| save(s, None))
            .build(kit)
            .default_button()
            .key("tanda-drop-add"),
        );
    Dialog::new(
        "tanda-drop-dialog",
        lang.tr(
            "Move or add the tanda",
            "Déplacer ou ajouter la tanda",
            "Mover o añadir la tanda",
        ),
    )
    .open(true)
    .fit()
    .width(EDIT_WIDTH)
    .close_label(lang.close())
    .on_close(close)
    .child(
        col()
            .w_full()
            .padding(12.0)
            .gap(12.0)
            .child(
                col()
                    .w_full()
                    .gap(4.0)
                    .child(ui::copy(
                        format!("{source}{separator}{}", library.path(drop.from)),
                        kit,
                    ))
                    .child(ui::copy(
                        format!("{destination}{separator}{}", library.path(drop.to)),
                        kit,
                    )),
            )
            .child(actions),
    )
    .build(kit, layers);
}

fn close_edit(app: &mut App) {
    app.music.tanda_folders.edit = None;
    if app.open_select == Some(PARENT_SELECT) {
        app.open_select = None;
    }
}

pub(super) fn overlays(app: &App, layers: &mut Vec<El>) {
    let state = &app.music.tanda_folders;
    if let Some(tanda) = state.actions {
        folder_menu(app, tanda, layers);
    }
    if let Some(edit) = &state.edit {
        folder_dialog(app, edit, layers);
    }
    if let Some(edit) = &state.memberships {
        membership_dialog(app, edit, layers);
    }
    if let Some(form) = &state.moving {
        move_dialog(app, form, layers);
    }
    if let Some(drop) = state.pending_drop {
        drop_dialog(app, drop, layers);
    }
}

fn folder_dialog(app: &App, edit: &EditFolder, layers: &mut Vec<El>) {
    let lang = app.language();
    let kit = &app.dialog_kit();
    let cancel = lang.tr("Cancel", "Annuler", "Cancelar");
    let delete = lang.tr("Delete folder", "Supprimer le dossier", "Eliminar carpeta");
    let save = lang.tr("Save", "Enregistrer", "Guardar");
    let create = lang.tr("Create", "Créer", "Crear");
    let title = if edit.deleting {
        delete
    } else if edit.id.is_some() {
        lang.tr("Edit folder", "Modifier le dossier", "Editar carpeta")
    } else {
        new_label(lang, edit.parent)
    };
    let dialog = Dialog::new("tanda-folder-dialog", title)
        .open(true)
        .fit()
        .width(EDIT_WIDTH)
        .close_label(lang.close())
        .on_close(close_edit);
    let mut body = col().w_full().padding(12.0).gap(12.0);
    if let (true, Some(id)) = (edit.deleting, edit.id) {
        let message = lang.tr(
            "The folder and its subfolders will be deleted. Tandas stay in the library and appear in No folder if they have no other folder.",
            "Le dossier et ses sous-dossiers seront supprimés. Les tandas restent dans la bibliothèque et apparaissent dans Sans dossier si elles ne sont rangées nulle part ailleurs.",
            "Se eliminarán la carpeta y sus subcarpetas. Las tandas siguen en la biblioteca y aparecen en Sin carpeta si no están guardadas en otra carpeta.",
        );
        body = body.child(ui::copy(message, kit)).child(
            row()
                .w_full()
                .justify_end()
                .gap(8.0)
                .child(
                    ui::action(cancel)
                        .on_press(|s: &mut App| {
                            if let Some(edit) = &mut s.music.tanda_folders.edit {
                                edit.deleting = false;
                            }
                        })
                        .build(kit),
                )
                .child(
                    ui::action(delete)
                        .variant(ButtonVariant::Danger)
                        .on_press_tx(move |s, tx| delete_folder(s, id, tx))
                        .build(kit)
                        .no_press_on_return()
                        .key("tanda-folder-delete-confirm"),
                ),
        );
    } else {
        let library = &app.music.tanda_folders.library;
        let label = lang.tr("Parent folder", "Dossier parent", "Carpeta superior");
        let mut parents = vec![(
            None,
            lang.tr("Top level", "À la racine", "Nivel superior")
                .to_owned(),
        )];
        parents.extend(library.tree(|_| true).filter_map(|(folder, _)| {
            let allowed = edit.id.is_none_or(|id| {
                !library
                    .ancestors(Some(folder.id))
                    .any(|parent| parent.id == id)
            });
            allowed.then(|| (Some(folder.id), library.path(folder.id)))
        }));
        let selected = parents.iter().position(|(id, _)| *id == edit.parent);
        let (choices, labels): (Vec<_>, Vec<_>) = parents.into_iter().unzip();
        let selector = ui::select(
            app,
            PARENT_SELECT,
            label,
            labels,
            selected,
            label,
            move |s, index| {
                if let Some(edit) = &mut s.music.tanda_folders.edit {
                    edit.parent = choices[index];
                }
            },
        )
        .appearance(SelectAppearance::Field)
        .fill()
        .menu_width(EDIT_WIDTH - 24.0)
        .build(kit, layers);
        let name = lang.tr("Name", "Nom", "Nombre");
        let input = TextInput::new(&edit.name)
            .label(name)
            .placeholder(name)
            .width(None)
            .on_edit(|s: &mut App| &mut s.music.tanda_folders.edit.as_mut().unwrap().name)
            .on_submit(save_folder)
            .build(&app.field_kit(kit, Role::Form))
            .key("tanda-folder-name");
        body = body
            .child(ui::filter_field(kit, name, input).w_full())
            .child(ui::filter_field(kit, label, selector).w_full())
            .child(music_ui::icon_field(
                kit,
                lang,
                edit.icon.as_deref(),
                &FOLDER_ICON,
                "tanda-folder-icon",
                |s, icon| {
                    if let Some(edit) = &mut s.music.tanda_folders.edit {
                        edit.icon = icon;
                    }
                },
            ))
            .child(
                row()
                    .w_full()
                    .center_y()
                    .gap(8.0)
                    .children(edit.id.map(|_| {
                        ui::action(delete)
                            .variant(ButtonVariant::Ghost)
                            .on_press(|s: &mut App| {
                                if let Some(edit) = &mut s.music.tanda_folders.edit {
                                    edit.deleting = true;
                                }
                            })
                            .build(kit)
                            .no_press_on_return()
                            .key("tanda-folder-delete")
                    }))
                    .child(el().grow(1.0))
                    .child(ui::action(cancel).on_press(close_edit).build(kit))
                    .child(
                        ui::action(if edit.id.is_some() { save } else { create })
                            .variant(ButtonVariant::Submit)
                            .disabled(edit.name.text.trim().is_empty())
                            .on_press_tx(save_folder)
                            .build(kit)
                            .default_button()
                            .key("tanda-folder-save"),
                    ),
            );
    }
    dialog.child(body).build(kit, layers);
}

fn empty_folders(lang: Language, kit: &Kit) -> El {
    ui::copy(
        lang.tr(
            "Create a folder in the sidebar to file this tanda.",
            "Créez un dossier dans le panneau de gauche pour y ranger cette tanda.",
            "Crea una carpeta en la barra lateral para guardar esta tanda.",
        ),
        kit,
    )
}

fn membership_dialog(app: &App, edit: &EditMemberships, layers: &mut Vec<El>) {
    let lang = app.language();
    let kit = &app.dialog_kit();
    let library = &app.music.tanda_folders.library;
    let close = |s: &mut App| s.music.tanda_folders.memberships = None;
    let mut body = col().w_full().padding(12.0).gap(12.0);
    if library.folders.is_empty() {
        body = body.child(empty_folders(lang, kit));
    } else {
        let list = col()
            .w_full()
            .gap(4.0)
            .pr(6.0)
            .children(library.tree(|_| true).map(|(folder, depth)| {
                let id = folder.id;
                row()
                    .w_full()
                    .min_h(26.0)
                    .pl(depth.min(6) as f32 * 12.0)
                    .center_y()
                    .child(
                        Checkbox::new(edit.selected.contains(&id))
                            .label(&folder.name)
                            .on_toggle(move |s: &mut App| {
                                if let Some(edit) = &mut s.music.tanda_folders.memberships {
                                    if !edit.selected.remove(&id) {
                                        edit.selected.insert(id);
                                    }
                                }
                            })
                            .build(kit)
                            .key(format!("tanda-membership-{id}"))
                            .help(library.path(id)),
                    )
            }));
        let height = (library.folders.len() as f32 * 30.0).min(260.0);
        let viewport = col()
            .w_full()
            .h(height)
            .scroll(ScrollSpec::default())
            .child(list);
        body = body.child(kit.scroll_bar(viewport));
    }
    let mut actions = row()
        .w_full()
        .justify_end()
        .gap(8.0)
        .child(ui::action(lang.close()).on_press(close).build(kit));
    if !library.folders.is_empty() {
        actions = actions.child(
            ui::action(lang.tr("Save", "Enregistrer", "Guardar"))
                .variant(ButtonVariant::Submit)
                .disabled(edit.original == edit.selected)
                .on_press(save_memberships)
                .build(kit)
                .default_button()
                .key("tanda-membership-save"),
        );
    }
    Dialog::new("tanda-membership-dialog", membership_label(lang))
        .open(true)
        .fit()
        .width(EDIT_WIDTH)
        .close_label(lang.close())
        .on_close(close)
        .child(body.child(actions))
        .build(kit, layers);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog;
    use rune::{Env, Key, KeyEvent, Mods, Runtime};

    #[test]
    fn organizes_tandas_with_nested_folders_and_multiple_memberships() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("tandas.sqlite");
        crate::catalog::seed_user_tracks(&path, &[2]).unwrap();
        let (_, mut settings) = catalog::open(&path).unwrap();
        settings.set_language(Language::French).unwrap();
        let db = &settings.db;
        db.execute_batch(
            "BEGIN;
             UPDATE tracks SET is_local = 1 WHERE id = 2;
              INSERT INTO tandas (id, title, musical_type_id, description)
              SELECT 41, 'Example tanda', min(id), 'Tanda note' FROM musical_types;
              INSERT INTO tanda_tracks (tanda_id, position, track_id) VALUES (41, 1, 1), (41, 2, 3);
             COMMIT;",
        )
        .unwrap();
        let mut runtime = rune::App::new(ui::spec())
            .init(move || App::new(catalog::open(&path)))
            .headless_runtime((640.0, 480.0), Env::default());
        runtime.frame(0.0);
        let click = |rt: &mut Runtime<App>, key: &str| {
            let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
            rt.pointer_move(x, y);
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.3);
        };
        let create = |rt: &mut Runtime<App>, name: &str| {
            click(rt, "tanda-folder-new");
            click(rt, "tanda-folder-name");
            rt.key(KeyEvent {
                key: Key::Text(name.to_owned()),
                mods: Mods::default(),
            });
            rt.frame(0.3);
            click(rt, "tanda-folder-icon-star");
            click(rt, "tanda-folder-save");
            rt.state.music.tanda_folders.selected_folder().unwrap()
        };
        let drag = |rt: &mut Runtime<App>, source: &str, folder| {
            let (x, y) = rt
                .find(source)
                .unwrap_or_else(|| panic!("missing {source}"));
            let (target_x, target_y) = rt.find(&format!("tanda-folder-{folder}")).unwrap();
            rt.pointer_move(x, y);
            rt.pointer_down(x, y);
            rt.pointer_move(target_x, target_y);
            rt.frame(0.1);
            assert_eq!(
                rt.state
                    .music
                    .tanda_folders
                    .drag
                    .as_ref()
                    .and_then(|drag| drag.target),
                Some(folder),
                "drag from {source} at ({x}, {y})",
            );
            let ([preview_x, preview_y, _, _], _) = rt.presented("tanda-drag-preview").unwrap();
            assert!(rt.presented("drag-card-front").is_some());
            assert!(rt.presented("drag-card-left").is_none());
            assert!(rt.elements().iter().any(|e| e.path.contains("tanda-drag-preview")
                && e.text.as_deref() == Some("Example tanda")));
            assert!((preview_x - (target_x + 14.0)).abs() <= 1.0);
            assert!((preview_y - (target_y + 14.0)).abs() <= 1.0);
            rt.pointer_up(target_x, target_y);
            rt.frame(0.3);
            assert!(rt.presented("tanda-drag-preview").is_none());
        };
        let stored = || Library::read(db).unwrap();
        let memberships = |tanda| {
            stored().memberships[&tanda]
                .keys()
                .copied()
                .collect::<HashSet<_>>()
        };
        let shows_saved = |rt: &Runtime<App>| {
            rt.elements()
                .iter()
                .any(|el| el.text.as_deref() == Some("Classement enregistré"))
        };
        click(&mut runtime, "t-tandas");
        let parent = create(&mut runtime, "Archives");
        let child = create(&mut runtime, "Soirées");
        let count = |rt: &Runtime<App>| {
            rt.elements().into_iter().find(|e| e.path.ends_with("tandas-list-count"))
                .unwrap().text.unwrap()
        };
        assert_eq!(count(&runtime), "(0)");
        let (root, _) = runtime.presented("tanda-folder-all").unwrap();
        let (folder, _) = runtime
            .presented(&format!("tanda-folder-{parent}"))
            .unwrap();
        assert_eq!(root[0], folder[0]);
        assert_eq!(stored().folders[&child].parent, Some(parent));
        assert_eq!(stored().folders[&child].icon.as_deref(), Some("star"));
        assert!(runtime.find("tanda-41").is_none());
        click(&mut runtime, "tanda-folder-unfiled");
        drag(&mut runtime, "tanda-41", child);
        assert!(shows_saved(&runtime));
        assert!(runtime.find("tanda-41").is_none());
        click(&mut runtime, "tanda-folder-all");
        let other = create(&mut runtime, "Favoris");
        click(&mut runtime, &format!("tanda-folder-{child}"));
        assert_eq!(count(&runtime), "(1)");
        click(&mut runtime, "tanda-folder-edit");
        click(&mut runtime, "tanda-folder-parent-trigger");
        click(&mut runtime, "option2");
        click(&mut runtime, "tanda-folder-save");
        assert_eq!(stored().folders[&child].parent, Some(other));
        click(&mut runtime, "tanda-folder-edit");
        click(&mut runtime, "tanda-folder-parent-trigger");
        click(&mut runtime, "option1");
        click(&mut runtime, "tanda-folder-save");
        assert_eq!(stored().folders[&child].parent, Some(parent));
        click(&mut runtime, "tanda-folder-all");
        drag(&mut runtime, "tanda-track-description-41-0", other);
        assert_eq!(memberships(41), HashSet::from([child, other]));

        click(&mut runtime, &format!("tanda-folder-{child}"));
        drag(&mut runtime, "tanda-41/tanda-details", parent);
        assert_eq!(memberships(41), HashSet::from([child, other]));
        click(&mut runtime, "tanda-drop-cancel");
        assert_eq!(memberships(41), HashSet::from([child, other]));
        assert!(runtime.find("tanda-41").is_some());

        drag(&mut runtime, "tanda-41/tanda-details", parent);
        click(&mut runtime, "tanda-drop-add");
        assert_eq!(memberships(41), HashSet::from([parent, child, other]));
        assert!(runtime.find("tanda-41").is_some());

        drag(&mut runtime, "tanda-41/tanda-details", parent);
        click(&mut runtime, "tanda-drop-move");
        assert_eq!(memberships(41), HashSet::from([parent, other]));
        assert!(runtime.find("tanda-41").is_none());
        click(&mut runtime, "tanda-folder-all");
        let actions = "tanda-folder-actions-41-trigger";
        click(&mut runtime, actions);
        click(&mut runtime, "tanda-choose-destination");
        click(&mut runtime, "tanda-move-source-trigger");
        click(&mut runtime, "option1"); // Archives
        click(&mut runtime, "tanda-move-destination-trigger");
        click(&mut runtime, "option0"); // Archives / Soirées
        click(&mut runtime, "tanda-move-confirm");
        assert_eq!(memberships(41), HashSet::from([child, other]));

        click(&mut runtime, actions);
        click(&mut runtime, "tanda-manage-folders");
        click(&mut runtime, &format!("tanda-membership-{parent}"));
        click(&mut runtime, "tanda-membership-save");
        assert_eq!(memberships(41), HashSet::from([parent, child, other]));
        click(&mut runtime, &format!("tanda-folder-{parent}"));
        click(&mut runtime, "tanda-folder-edit");
        click(&mut runtime, "tanda-folder-delete");
        click(&mut runtime, "tanda-folder-delete-confirm");
        assert_eq!(memberships(41), HashSet::from([other]));
        assert!(!stored().folders.contains_key(&child));
        assert!(runtime.find("tanda-41").is_some());

        let new_parent = create(&mut runtime, "Atelier");
        runtime.update(|app, _| {
            super::super::open(app, vec![2]);
            let form = app.music.tanda_form.as_mut().unwrap();
            assert_eq!(form.folder, Some(new_parent));
            form.name = TextEdit::new("Nouvelle tanda");
            form.orchestra = Some(0);
            form.musical_type = Some(0);
        });
        runtime.frame(0.3);
        let ([scroll_x, scroll_y, scroll_width, _], _) =
            runtime.presented("tanda-create-scroll").unwrap();
        let ([name_x, name_y, _, _], _) = runtime.presented("tanda-name").unwrap();
        let ([field_x, _, field_width, _], _) = runtime.presented("tanda-type-trigger").unwrap();
        assert!(name_x >= scroll_x + 6.0 && name_y >= scroll_y + 6.0);
        assert!(field_x + field_width <= scroll_x + scroll_width - 6.0);
        for key in [
            "tanda-tags-trigger",
            "tanda-comment",
            "tanda-creation-folder-trigger",
        ] {
            let ([x, _, width, _], _) = runtime.presented(key).unwrap();
            assert!((x - field_x).abs() <= 1.0, "{key}: left edge");
            assert!((width - field_width).abs() <= 1.0, "{key}: width");
        }
        click(&mut runtime, "tanda-creation-folder-trigger");
        click(&mut runtime, "option2"); // Favoris
        assert_eq!(
            runtime.state.music.tanda_form.as_ref().unwrap().folder,
            Some(other)
        );
        click(&mut runtime, "tanda-create");
        assert!(
            runtime.state.music.tanda_form.is_none(),
            "{:?}",
            runtime.state.error
        );
        let created: i64 = db
            .query_row(
                "SELECT id FROM tandas WHERE title = 'Nouvelle tanda'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(memberships(created), HashSet::from([other]));

        click(&mut runtime, &format!("tanda-folder-{other}"));
        click(&mut runtime, "tanda-folder-edit");
        click(&mut runtime, "tanda-folder-delete");
        click(&mut runtime, "tanda-folder-delete-confirm");
        assert!(stored().memberships.is_empty());
        assert!(runtime.state.music.tanda_folders.scope == Scope::All);
        click(&mut runtime, "tanda-folder-unfiled");
        assert!(runtime.find("tanda-41").is_some());
        assert!(runtime.find(&format!("tanda-{created}")).is_some());
        assert_eq!(super::super::read(db, Some(41)).unwrap()[0].tracks, [1, 3]);
    }
}
