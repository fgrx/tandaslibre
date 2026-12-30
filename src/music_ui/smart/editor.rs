use super::*;
use crate::appearance::{Button, IconButton};

const BRAIN: Icon = Icon::svg(
    "smart-brain",
    r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M12 5a3 3 0 0 0-6 0v1a4 4 0 0 0-2.7 6.2A4 4 0 0 0 5 19a3.6 3.6 0 0 0 7-.6V5Zm0 0a3 3 0 0 1 6 0v1a4 4 0 0 1 2.7 6.2A4 4 0 0 1 19 19a3.6 3.6 0 0 1-7-.6M6 6a3 3 0 0 0 2 3m10-3a3 3 0 0 1-2 3M5 19a3.5 3.5 0 0 1 3-4m11 4a3.5 3.5 0 0 0-3-4m-4-5a3 3 0 0 1-3 3m3-3a3 3 0 0 0 3 3"/></svg>"#,
);
fn new_label(l: Language, tab: Tab) -> &'static str {
    if tab == Tab::Tandas {
        return l.tr("New smart folder", "Nouveau dossier intelligent", "Nueva carpeta inteligente");
    }
    l.tr(
        "New smart playlist",
        "Nouvelle playlist intelligente",
        "Nueva lista inteligente",
    )
}
fn rules_label(l: Language) -> &'static str {
    l.tr("Edit rules", "Modifier les règles", "Editar reglas")
}
fn add_folder(l: Language) -> &'static str {
    l.tr("New subfolder", "Nouveau sous-dossier", "Nueva subcarpeta")
}
fn remove_label(l: Language) -> &'static str {
    l.tr("Delete", "Supprimer", "Eliminar")
}
fn save_label(l: Language) -> &'static str {
    l.tr("Save", "Enregistrer", "Guardar")
}
fn auto_label(l: Language) -> &'static str {
    l.tr(
        "Restore automatic title",
        "Rétablir le nom automatique",
        "Restaurar nombre automático",
    )
}
fn current(a: &mut App) -> &mut Edit {
    a.music.smart.edit.as_mut().unwrap()
}
fn close(a: &mut App) {
    a.music.smart.close()
}
fn entry(a: &App, id: u64) -> Option<&Entry> {
    a.music.smart.lists[slot(a.active_tab)]
        .iter()
        .find(|e| e.id == id)
}

#[derive(Clone, Copy, PartialEq)]
enum Panel {
    Form,
    Actions,
    Add,
    Delete,
    Fields,
    Operators,
    Values,
    Sort,
    Folder,
}
pub(super) struct Edit {
    pub(super) entry: Entry,
    pub(super) preview: Vec<i64>,
    pub(super) dirty: bool,
    pub(super) page: usize,
    panel: Panel,
    pub(super) name: TextEdit,
    search: TextEdit,
    end: TextEdit,
    path: Vec<usize>,
    options: Vec<(String, String)>,
    offset: usize,
    auto_name: Option<String>,
}
impl Edit {
    pub(super) fn sync_name(&mut self, l: Language, d: &Data) {
        if self.entry.query.is_none() {
            return;
        }
        if !self.name.text.trim().is_empty() && self.auto_name.as_deref() != Some(&self.name.text) {
            self.auto_name = None;
            return;
        }
        let mut entry = self.entry.clone();
        entry.name.clear();
        let auto = if self.query().root.valid() {
            entry.label(l, d)
        } else {
            String::new()
        };
        if auto != self.name.text {
            self.name = TextEdit::new(&auto)
        }
        self.auto_name = Some(auto);
    }
    fn query(&self) -> &Query {
        self.entry.query.as_ref().unwrap()
    }
    fn rule(&self) -> &Rule {
        at(&self.query().root, &self.path)
    }
    fn modify(&mut self, path: &[usize]) -> &mut Rule {
        self.dirty = true;
        let q = self.entry.query.as_mut().unwrap();
        q.template = None;
        let mut r = &mut q.root;
        for &i in path {
            r = &mut r.children[i]
        }
        r
    }
    fn set(&mut self, values: Vec<String>) {
        self.modify(&self.path.clone()).values = values;
        self.panel = Panel::Form;
    }
}
fn at<'a>(mut r: &'a Rule, path: &[usize]) -> &'a Rule {
    for &i in path {
        r = &r.children[i]
    }
    r
}
fn start(a: &mut App, e: Entry, panel: Panel) {
    a.music.smart.edit = Some(Edit {
        name: TextEdit::new(&e.name),
        entry: e,
        preview: vec![],
        page: 0,
        dirty: true,
        panel,
        auto_name: None,
        path: vec![],
        options: vec![],
        offset: 0,
        search: Default::default(),
        end: Default::default(),
    });
}
fn open(a: &mut App, id: u64, panel: Panel) {
    if let Some(e) = entry(a, id).cloned() {
        start(a, e, panel)
    }
}
fn new(a: &mut App, parent: u64, panel: Panel, folder: bool) {
    let added = if a.active_tab == Tab::Tandas {
        Created
    } else {
        Added
    };
    let field = if a.active_tab == Tab::Cortinas {
        Artist
    } else {
        Orchestra
    };
    let query = (!folder).then(|| Query {
        root: Rule::group(vec![Rule::new(field, Op::Is, &[])]),
        sort: added,
        desc: true,
        template: None,
    });
    start(
        a,
        Entry {
            id: 0,
            parent,
            name: String::new(),
            query,
        },
        panel,
    );
}
fn persist(a: &mut App, tx: &mut Tx) {
    let i = slot(a.active_tab);
    let mut lists = a.music.smart.lists.clone();
    let edit = current(a);
    let mut e = edit.entry.clone();
    e.name = edit.name.text.trim().to_owned();
    if edit.auto_name.as_deref() == Some(&edit.name.text) {
        e.name.clear()
    }
    if e.query
        .as_ref()
        .map_or(e.name.is_empty(), |q| !q.root.valid())
    {
        return;
    }
    if e.id == 0 {
        e.id = lists[i].iter().map(|x| x.id).max().unwrap_or(0) + 1
    }
    let (parent, id, is_folder) = (e.parent, e.id, e.query.is_none());
    if let Some(old) = lists[i].iter_mut().find(|x| x.id == id) {
        *old = e
    } else {
        lists[i].push(e)
    }
    if commit(a, lists) {
        let state = &mut a.music.smart;
        let mut next = Some(parent);
        while let Some(p) = next {
            if !state.expanded.insert((i, p)) && p == 0 {
                break;
            }
            next = state.lists[i].iter().find(|x| x.id == p).map(|x| x.parent)
        }
        if is_folder {
            state.expanded.insert((i, id));
        } else {
            select(a, Selection::Saved(id), tx)
        }
    }
}
fn delete(a: &mut App) {
    let i = slot(a.active_tab);
    let (id, parent) = {
        let e = &current(a).entry;
        (e.id, e.parent)
    };
    let mut lists = a.music.smart.lists.clone();
    lists[i].retain(|e| e.id != id);
    for x in &mut lists[i] {
        if x.parent == id {
            x.parent = parent
        }
    }
    if commit(a, lists) && a.music.smart.saved(a.active_tab) == Some(id) {
        a.music.smart.clear(a.active_tab);
        a.music.invalidate()
    }
}
fn snapshot(a: &mut App) {
    let l = a.language();
    let edit = a.music.smart.edit.as_ref().unwrap();
    let name = format!(
        "{} – {}",
        edit.entry.label(l, &a.music.smart.data),
        l.tr("Copy", "Copie", "Copia")
    );
    let ids = edit.preview.clone();
    let ok = if a.active_tab == Tab::Tandas {
        tandas::folders::snapshot(a, &name, &ids)
    } else {
        super::super::save(
            a,
            EditPlaylist::CreatePlaylist {
                name: &name,
                tracks: &ids,
                description: None,
                icon: None,
                folder: None,
                is_cortina: a.active_tab == Tab::Cortinas,
            },
        )
    };
    if ok && a.active_tab.is_music_library() {
        let search = a.music.search_mut(a.active_tab);
        search.filters.reset(None);
        search.sort = Some(TrackSort::Usual);
    }
    if ok {
        close(a)
    }
}
use crate::playlists::Edit as EditPlaylist;
pub(crate) fn edit_button(a: &App) -> El {
    let id = a.music.smart.saved(a.active_tab).unwrap();
    Button::new(rules_label(a.language()))
        .icon(&BRAIN)
        .on_press(move |a: &mut App| open(a, id, Panel::Form))
        .build(&a.kit)
        .key("smart-edit")
}
pub(crate) fn sidebar(a: &App, words: &[String]) -> El {
    let mut body = col().w_full().gap(3.).key("smart-sidebar");
    if a.music.smart.loaded {
        body = tree(a, words, body, 0, 0)
    }
    body
}
fn tree(a: &App, words: &[String], mut body: El, parent: u64, depth: usize) -> El {
    let s = &a.music.smart;
    let i = slot(a.active_tab);
    let l = a.language();
    let k = &a.panel_kit(Role::Sidebars);
    if depth == 1 {
        for &kind in Builtin::for_tab(a.active_tab) {
            let name = kind.label(l);
            if !playlist_name_matches(name, words) {
                continue;
            }
            let active = s.builtin(a.active_tab) == Some(kind);
            body = body.child(
                ui::sidebar_row().w_full().pl(8.).child(
                    sidebar_button(name, &BRAIN, active, false)
                        .on_press_tx(move |a: &mut App, tx| select(a, Selection::Builtin(kind), tx))
                        .build(k)
                        .h(26.)
                        .grow(1.)
                        .shrink()
                        .min_w(0.)
                        .justify_start()
                        .press_on_return()
                        .tab_always(true)
                        .key(format!("smart-{kind:?}")),
                ),
            );
        }
    }
    let mut entries: Vec<_> = s.lists[i]
        .iter()
        .filter(|e| e.parent == parent)
        .map(Some)
        .collect();
    if depth == 0 {
        entries = vec![None]
    }
    for e in entries {
        let id = e.map_or(0, |x| x.id);
        let folder = e.is_none_or(|e| e.query.is_none());
        let root = title(l, a.active_tab);
        let name = e.map_or_else(|| root.into(), |x| x.label(l, &s.data));
        if !folder && !playlist_name_matches(&name, words) {
            continue;
        }
        let expanded = s.expanded.contains(&(i, id)) || !words.is_empty();
        let glyph = if folder && id != 0 {
            &FOLDER_ICON
        } else {
            &BRAIN
        };
        let mut button = sidebar_button(&name, glyph, s.saved(a.active_tab) == Some(id), false);
        if id == 0 {
            button = button.label_with(move |_, c| {
                text(root)
                    .font(TextStyle::new(12., 600.))
                    .color(c)
                    .wrap()
                    .min_w(0.)
                    .shrink()
            });
        }
        if folder {
            button = button
                .expanded(expanded)
                .trailing_with(move |c| text(if expanded { "⌄" } else { "›" }).color(c));
        }
        let mut line = ui::sidebar_row()
            .w_full()
            .center_y()
            .pl((depth.min(4) * 8) as f32)
            .child(
                button
                    .on_press_tx(move |a: &mut App, tx| {
                        if folder {
                            let set = &mut a.music.smart.expanded;
                            if !set.remove(&(i, id)) {
                                set.insert((i, id));
                            }
                        } else {
                            select(a, Selection::Saved(id), tx)
                        }
                    })
                    .build(k)
                    .h(if id == 0 { 38. } else { 26. })
                    .grow(1.)
                    .shrink()
                    .min_w(0.)
                    .justify_start()
                    .press_on_return()
                    .tab_always(true)
                    .key(format!("smart-{id}")),
            );
        if folder {
            let label = if a.active_tab == Tab::Tandas {
                l.tr(
                    "Add smart folder or subfolder",
                    "Ajouter un dossier intelligent ou un sous-dossier",
                    "Añadir carpeta inteligente o subcarpeta",
                )
            } else {
                l.tr(
                    "Add playlist or subfolder",
                    "Ajouter une playlist ou un sous-dossier",
                    "Añadir lista o subcarpeta",
                )
            };
            line = line.child(
                IconButton::new(&ADD_ICON)
                    .variant(IconButtonVariant::Ghost)
                    .label(label)
                    .help(label)
                    .on_press(move |a: &mut App| new(a, id, Panel::Add, true))
                    .build(k)
                    .key(format!("smart-add-{id}"))
                    .tab_always(true),
            );
        }
        if id != 0 {
            let label = l.tr("Actions", "Actions", "Acciones");
            line = line.child(
                IconButton::new(&EDIT_ICON)
                    .variant(IconButtonVariant::Ghost)
                    .label(label)
                    .help(label)
                    .on_press(move |a: &mut App| open(a, id, Panel::Actions))
                    .build(k)
                    .key(format!("smart-actions-{id}"))
                    .tab_always(true),
            );
        }
        body = body.child(line);
        if folder && expanded && depth <= s.lists[i].len() {
            body = tree(a, words, body, id, depth + 1)
        }
    }
    body
}
fn option(k: &Kit, label: impl Into<String>, action: impl Fn(&mut App) + 'static) -> El {
    Button::new(label)
        .variant(ButtonVariant::Ghost)
        .on_press(action)
        .build(k)
        .w_full()
        .justify_start()
}
const RESTORE: Icon = Icon::svg(
    "smart-restore-title",
    r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M3 4v6h6M3.5 10a9 9 0 1 1 1 7"/></svg>"#,
);

fn actions(a: &App, k: &Kit, e: &Edit, width: f32, height: f32) -> El {
    let l = a.language();
    let compact = height < 540.;
    let stacked = width < 550.;
    let gap = if compact { 10. } else { 18. };
    let mut body = col().gap(gap).px(18.).pt(8.).pb(16.).w_full();
    let p = e.entry.parent;
    if e.panel == Panel::Add {
        return body
            .child(
                ui::action(new_label(l, a.active_tab))
                    .icon(&BRAIN)
                    .variant(ButtonVariant::Submit)
                    .on_press(move |a: &mut App| new(a, p, Panel::Form, false))
                    .build(k)
                    .w_full()
                    .h(40.)
                    .key("smart-new"),
            )
            .child(
                ui::action(add_folder(l))
                    .icon(&FOLDER_ICON)
                    .variant(ButtonVariant::Outline)
                    .on_press(move |a: &mut App| new(a, p, Panel::Form, true))
                    .build(k)
                    .w_full()
                    .h(40.)
                    .key("smart-folder-new"),
            );
    }
    if e.panel == Panel::Delete {
        let msg = if e.entry.query.is_none() {
            l.tr(
                "Items will move to the parent folder.",
                "Le contenu sera déplacé dans le dossier parent.",
                "El contenido pasará a la carpeta superior.",
            )
        } else {
            l.tr(
                "Delete these rules? Library items will be kept.",
                "Supprimer ces règles ? Le contenu de la bibliothèque sera conservé.",
                "¿Eliminar las reglas? Se conservará la biblioteca.",
            )
        };
        return body.child(ui::copy(msg, k)).child(
            row()
                .w_full()
                .gap(8.)
                .justify_end()
                .child(
                    Button::new(l.tr("Cancel", "Annuler", "Cancelar"))
                        .on_press(close)
                        .build(k),
                )
                .child(
                    Button::new(remove_label(l))
                        .variant(ButtonVariant::Danger)
                        .on_press(delete)
                        .build(k)
                        .key("smart-confirm-delete"),
                ),
        );
    }
    let pair = |first: El, second: El| {
        if stacked {
            col()
                .w_full()
                .gap(8.)
                .child(first.w_full())
                .child(second.w_full())
        } else {
            row()
                .w_full()
                .gap(12.)
                .child(first.w(0.).grow(1.))
                .child(second.w(0.).grow(1.))
        }
    };
    let section = |label: &str, content: El| {
        col()
            .w_full()
            .gap(7.)
            .child(text(label).font(k.ty.body_medium).color(k.c.text_base))
            .child(content)
    };
    let secondary = |label: &str, glyph: &'static Icon| {
        ui::action(label)
            .icon(glyph)
            .variant(ButtonVariant::Outline)
    };
    let button_height = if compact { 34. } else { 40. };
    let rename = secondary(l.tr("Rename", "Renommer", "Renombrar"), &EDIT_ICON)
        .on_press_tx(|a: &mut App, tx| {
            current(a).panel = Panel::Form;
            tx.focus("smart-name", true)
        })
        .build(k)
        .h(button_height)
        .key("smart-rename");
    if e.entry.query.is_some() {
        let rules = ui::action(rules_label(l))
            .icon(&BRAIN)
            .variant(ButtonVariant::Submit)
            .on_press(|a: &mut App| current(a).panel = Panel::Form)
            .build(k)
            .h(button_height + 4.)
            .w_full()
            .key("smart-rules");
        let restore = secondary(auto_label(l), &RESTORE)
            .disabled(e.entry.name.is_empty())
            .on_press_tx(|a: &mut App, tx| {
                current(a).name.clear();
                persist(a, tx)
            })
            .build(k)
            .h(button_height)
            .key("smart-restore");
        let duplicate = secondary(l.tr("Duplicate", "Dupliquer", "Duplicar"), &DUPLICATE_ICON)
            .on_press(|a: &mut App| {
                let l = a.language();
                let name = a
                    .music
                    .smart
                    .edit
                    .as_ref()
                    .unwrap()
                    .entry
                    .label(l, &a.music.smart.data);
                let e = current(a);
                e.entry.id = 0;
                e.name = TextEdit::new(format!("{name} – {}", l.tr("Copy", "Copie", "Copia")));
                e.panel = Panel::Form
            })
            .build(k)
            .w_full()
            .h(button_height)
            .key("smart-duplicate");
        let copy = secondary(
            if a.active_tab == Tab::Tandas {
                l.tr(
                    "Copy to a regular folder",
                    "Copier dans un dossier classique",
                    "Copiar a una carpeta normal",
                )
            } else {
                l.tr(
                    "Create a regular copy",
                    "Créer une copie classique",
                    "Crear una copia normal",
                )
            },
            if a.active_tab == Tab::Tandas {
                &FOLDER_ICON
            } else {
                &PLAYLIST_ICON
            },
        )
        .on_press(snapshot)
        .build(k)
        .w_full()
        .h(button_height)
        .key("smart-snapshot");
        let explained = |button: El, hint: &str| {
            col().gap(6.).child(button).child(
                text(hint)
                    .font(k.ty.ui)
                    .color(k.c.text_muted)
                    .wrap()
                    .w_full(),
            )
        };
        let copies = pair(
            explained(
                duplicate,
                l.tr(
                    "The copy keeps the rules.",
                    "La copie conserve les règles.",
                    "La copia conserva las reglas.",
                ),
            ),
            explained(
                copy,
                l.tr(
                    "Keep only the current results.",
                    "Seuls les résultats actuels sont copiés.",
                    "Copia solo los resultados actuales.",
                ),
            ),
        );
        body = body
            .child(rules)
            .child(section(
                l.tr("Title", "Titre", "Título"),
                pair(rename, restore),
            ))
            .child(section(l.tr("Copies", "Copies", "Copias"), copies));
    } else {
        body = body.child(rename.w_full());
    }
    body = body
        .child(a.divider(k, Divider::horizontal()))
        .child(
            row()
                .w_full()
                .center_y()
                .child(
                    ui::action(remove_label(l))
                        .icon(&TRASH_ICON)
                        .variant(ButtonVariant::Danger)
                        .on_press(|a: &mut App| current(a).panel = Panel::Delete)
                        .build(k)
                        .no_press_on_return()
                        .key("smart-delete"),
                )
                .child(spacer())
                .child(
                    ui::action(l.close())
                        .on_press(close)
                        .build(k)
                        .key("smart-close"),
                ),
        )
        .key("smart-actions-body");
    if e.entry.query.is_some() && (height < 445. || stacked && height < 640.) {
        k.scroll_bar(
            col()
                .w_full()
                .h((height - 115.).max(130.))
                .scroll(ScrollSpec::default())
                .child(body),
        )
    } else {
        body
    }
}

fn pick(a: &mut App, path: Vec<usize>, panel: Panel) {
    let l = a.language();
    let tab = a.active_tab;
    let state = &a.music.smart;
    let d = &state.data;
    let mut options = BTreeMap::new();
    let mut search = TextEdit::default();
    let mut end = TextEdit::default();
    if panel == Panel::Values {
        let r = at(&state.edit.as_ref().unwrap().query().root, &path);
        let f = r.field;
        if f.choices() {
            let items = if matches!(f, Main | TandaGenre | TandaTag | TandaVoice) {
                &d.tandas
            } else {
                &d.tracks
            };
            for value in items.values().flat_map(|x| x.values(f)).chain(&r.values) {
                options
                    .entry(value.clone())
                    .or_insert_with(|| d.label(f, value, l));
            }
            if f == Playlist {
                options.extend(d.playlists.clone())
            }
        } else {
            if let Some(v) = r.values.first() {
                search = TextEdit::new(v)
            }
            if let Some(v) = r.values.get(1) {
                end = TextEdit::new(v)
            }
        }
    }
    if panel == Panel::Folder {
        let edit = &state.edit.as_ref().unwrap().entry;
        options.insert("0".into(), title(l, tab).into());
        for folder in state.lists[slot(tab)].iter().filter(|e| e.query.is_none()) {
            let mut names = vec![];
            let mut next = Some(folder);
            while let Some(x) = next {
                if x.id == edit.id {
                    names.clear();
                    break;
                }
                names.push(x.name.clone());
                next = entry(a, x.parent);
            }
            if !names.is_empty() {
                names.reverse();
                options.insert(folder.id.to_string(), names.join(" / "));
            }
        }
    }
    let edit = current(a);
    edit.options = options.into_iter().collect();
    edit.options
        .sort_by_cached_key(|(_, name)| catalog::key(name));
    edit.offset = 0;
    edit.search = search;
    edit.end = end;
    edit.path = path;
    edit.panel = panel;
}
fn control(k: &Kit, label: &str, path: &[usize], panel: Panel) -> El {
    let path = path.to_vec();
    let name = label.to_owned();
    let arrow = k.glyph.chevron_down;
    Button::new(label)
        .variant(ButtonVariant::Outline)
        .help(label)
        .label_with(move |font, c| {
            text(name)
                .font(font)
                .color(c)
                .grow(1.)
                .truncate()
                .shrink()
                .min_w(0.)
        })
        .trailing_with(move |c| icon(arrow, 12.).color(c))
        .on_press(move |a: &mut App| pick(a, path.clone(), panel))
        .build(k)
        .shrink()
        .min_w(0.)
}
fn rules(a: &App, k: &Kit, body: El, r: &Rule, path: Vec<usize>) -> El {
    let l = a.language();
    let p = path.clone();
    let group = r.field.group();
    let mut line = row()
        .w_full()
        .pl((path.len().saturating_sub(1).min(5) * 16) as f32)
        .gap(6.)
        .center_y();
    if group {
        line = line
            .child(
                Button::new(r.field.label(l))
                    .on_press(move |a: &mut App| {
                        let r = current(a).modify(&p);
                        r.field = if r.field == All { Any } else { All };
                    })
                    .build(k)
                    .key(format!("smart-match-{path:?}")),
            )
            .child(spacer());
    } else {
        line = line
            .child(
                control(k, r.field.label(l), &path, Panel::Fields)
                    .key(format!("smart-field-{path:?}")),
            )
            .child(
                control(k, r.op.label(l), &path, Panel::Operators)
                    .key(format!("smart-op-{path:?}")),
            );
        if r.needs_value() {
            let display = r
                .values
                .iter()
                .map(|v| a.music.smart.data.label(r.field, v, l))
                .collect::<Vec<_>>()
                .join(if r.op == Op::Between { " – " } else { ", " });
            let label = if display.is_empty() {
                l.tr("Choose", "Choisir", "Elegir")
            } else {
                &display
            };
            line = line.child(
                control(k, label, &path, Panel::Values)
                    .grow(1.)
                    .key(format!("smart-value-{path:?}")),
            );
        } else {
            line = line.child(spacer())
        }
    }
    if let Some((&idx, parent)) = path.split_last() {
        let parent = parent.to_vec();
        line = line.child(
            Button::new("−")
                .help(l.tr("Remove", "Retirer", "Quitar"))
                .variant(ButtonVariant::Ghost)
                .on_press(move |a: &mut App| {
                    current(a).modify(&parent).children.remove(idx);
                })
                .build(k),
        );
    }
    let mut body = body.child(line);
    if group {
        for (i, c) in r.children.iter().enumerate() {
            let mut p = path.clone();
            p.push(i);
            body = rules(a, k, body, c, p)
        }
        let add = |group: bool| {
            let label = if group {
                l.tr("Add group", "Ajouter un groupe", "Añadir grupo")
            } else {
                l.tr("Add condition", "Ajouter une condition", "Añadir condición")
            };
            let p = path.clone();
            Button::new(label)
                .icon(&ADD_ICON)
                .variant(ButtonVariant::Ghost)
                .on_press(move |a: &mut App| {
                    let f = if a.active_tab == Tab::Cortinas {
                        Artist
                    } else {
                        Orchestra
                    };
                    let r = Rule::new(f, Op::Is, &[]);
                    let children = &mut current(a).modify(&p).children;
                    let mut next = p.clone();
                    next.push(children.len());
                    children.push(if group {
                        next.push(0);
                        Rule::group(vec![r])
                    } else {
                        r
                    });
                    pick(a, next, Panel::Fields);
                })
                .build(k)
                .key(format!("smart-add-{group}-{path:?}"))
        };
        body = body.child(
            row()
                .pl((path.len().min(5) * 16) as f32)
                .gap(6.)
                .child(add(false))
                .child(add(true)),
        )
    }
    body
}

fn sort_fields(tab: Tab) -> Vec<Field> {
    match tab {
        Tab::Tandas => vec![
            Created, Name, Main, TandaGenre, Rating, Average, Duration, Count, Played, Plays,
            Random,
        ],
        Tab::Cortinas => vec![
            Added, Name, Artist, Genre, Date, Rating, Bpm, Duration, Played, Plays, Random,
        ],
        _ => vec![
            Added, Date, Orchestra, Singer, Name, Genre, Rating, Quality, Bpm, Duration, Played,
            Plays, Random,
        ],
    }
}

fn condition_picker(a: &App, k: &Kit, e: &Edit, width: f32, compact: bool) -> El {
    let l = a.language();
    let selected = e.rule().field;
    let section = |label: &str, glyph: &'static Icon, fields: &[Field]| {
        let heading = row()
            .w_full()
            .center_y()
            .gap(8.)
            .px(6.)
            .h(23.)
            .child(icon(glyph, 16.).color(k.c.text_accent))
            .child(text(label).font(k.ty.body_medium).color(k.c.text_base));
        col()
            .w_full()
            .gap(if compact { 2. } else { 5. })
            .child(heading)
            .children(fields.iter().map(|&f| {
                let active = f == selected;
                let mut button = Button::new(f.label(l))
                    .variant(if active {
                        ButtonVariant::Contrast
                    } else {
                        ButtonVariant::Outline
                    })
                    .label_with(move |font, color| {
                        text(f.label(l))
                            .font(font)
                            .color(color)
                            .grow(1.)
                            .min_w(0.)
                            .truncate()
                    });
                if active {
                    let check = k.glyph.check;
                    button = button.trailing_with(move |color| {
                        icon(check, 16.).color(color).key("smart-field-selected")
                    });
                }
                button
                    .on_press(move |a: &mut App| {
                        let e = current(a);
                        if e.rule().field != f {
                            let path = e.path.clone();
                            *e.modify(&path) = Rule::new(f, f.ops()[0], &[]);
                        }
                        e.panel = Panel::Form;
                    })
                    .build(k)
                    .w_full()
                    .h(if compact { 25. } else { 32. })
                    .justify_start()
                    .checked(active)
                    .help(f.label(l))
                    .key(format!("smart-field-{f:?}"))
            }))
    };
    let gap = if compact { 8. } else { 16. };
    let column = || col().gap(gap);
    let (left, right) = if a.active_tab == Tab::Tandas {
        (
            column().child(section(
                l.tr("Tanda", "Tanda", "Tanda"),
                &PLAYLIST_ICON,
                &[
                    Main, TandaGenre, TandaVoice, TandaTag, Count, Duration, Rating, Average,
                    Created, Played, Plays,
                ],
            )),
            column().child(section(
                l.tr(
                    "At least one track",
                    "Au moins un morceau",
                    "Al menos un tema",
                ),
                &LIBRARY_ICON,
                &[
                    Orchestra,
                    Singer,
                    Voice,
                    Genre,
                    MusicalType,
                    Year,
                    Bpm,
                    Quality,
                    Tag,
                    Playlist,
                ],
            )),
        )
    } else {
        let cortina = a.active_tab == Tab::Cortinas;
        let credit = if cortina { Artist } else { Orchestra };
        let library: &[Field] = if cortina {
            &[Added, Tag, Playlist]
        } else {
            &[Tag, Playlist, InTanda]
        };
        let history: &[Field] = if cortina {
            &[Rating, Quality, Played, Plays]
        } else {
            &[Rating, Quality, Added, Played, Plays]
        };
        (
            column()
                .child(section(
                    l.tr("Performers", "Interprètes", "Intérpretes"),
                    &MICROPHONE_ICON,
                    &[credit, Singer, Voice],
                ))
                .child(section(
                    l.tr("Recording", "Enregistrement", "Grabación"),
                    &LIBRARY_ICON,
                    &[Genre, MusicalType, Year, Bpm, Duration],
                )),
            column()
                .child(section(
                    l.tr("Library", "Bibliothèque", "Biblioteca"),
                    &FOLDER_ICON,
                    library,
                ))
                .child(section(
                    l.tr(
                        "Ratings and history",
                        "Notes et historique",
                        "Valoraciones e historial",
                    ),
                    &STAR_FILLED,
                    history,
                )),
        )
    };
    if width < 510. {
        col()
            .w_full()
            .gap(gap)
            .child(left.w_full())
            .child(right.w_full())
    } else {
        row()
            .w_full()
            .gap(20.)
            .child(left.w(0.).grow(1.))
            .child(right.w(0.).grow(1.))
    }
}
fn pager(k: &Kit, page: usize, pages: usize, preview: bool) -> El {
    let step = |next: bool| {
        Button::new(if next { "›" } else { "‹" })
            .variant(ButtonVariant::Outline)
            .disabled(if next { page + 1 >= pages } else { page == 0 })
            .on_press(move |a: &mut App| {
                let e = current(a);
                let p = if preview { &mut e.page } else { &mut e.offset };
                *p = if next {
                    page + 1
                } else {
                    page.saturating_sub(1)
                }
            })
            .build(k)
    };
    row()
        .gap(6.)
        .center_y()
        .child(step(false))
        .child(
            text(format!("{} / {pages}", page + 1))
                .font(k.ty.body)
                .color(k.c.text_muted),
        )
        .child(step(true))
}
fn choices(a: &App, k: &Kit, e: &Edit) -> El {
    let l = a.language();
    let mut body = col().w_full().gap(5.);
    match e.panel {
        Panel::Sort => {
            for f in sort_fields(a.active_tab) {
                body = body.child(
                    option(k, f.label(l), move |a| {
                        let e = current(a);
                        e.entry.query.as_mut().unwrap().sort = f;
                        e.dirty = true;
                        e.panel = Panel::Form;
                    })
                    .key(format!("smart-field-{f:?}")),
                )
            }
        }
        Panel::Operators => {
            for &op in e.rule().field.ops() {
                body = body.child(
                    option(k, op.label(l), move |a| {
                        let e = current(a);
                        let p = e.path.clone();
                        let r = e.modify(&p);
                        if r.field.date() && op != r.op || !r.needs_value() {
                            r.values.clear()
                        }
                        if op != Op::Between && !r.field.choices() {
                            r.values.truncate(1)
                        }
                        r.op = op;
                        e.panel = Panel::Form
                    })
                    .key(format!("smart-op-{op:?}")),
                )
            }
        }
        Panel::Values | Panel::Folder => {
            let folder = e.panel == Panel::Folder;
            let multi = folder || e.rule().field.choices();
            let between = !folder && e.rule().op == Op::Between;
            let period = !folder && matches!(e.rule().op, Op::Since | Op::Older);
            let label = if multi {
                l.tr("Search", "Rechercher", "Buscar")
            } else if period {
                l.tr(
                    "Days or months (90, 3m)",
                    "Jours ou mois (90, 3m)",
                    "Días o meses (90, 3m)",
                )
            } else if e.rule().field.date() {
                "YYYY-MM-DD"
            } else {
                e.rule().field.label(l)
            };
            let input = TextInput::new(&e.search)
                .label(label)
                .placeholder(label)
                .width(None)
                .on_edit(|a: &mut App| {
                    let e = current(a);
                    e.offset = 0;
                    &mut e.search
                })
                .build(k)
                .key("smart-input");
            let mut line = row().w_full().gap(8.).child(input.grow(1.));
            if between {
                let to = l.tr("To", "À", "Hasta");
                line = line.child(
                    TextInput::new(&e.end)
                        .label(to)
                        .placeholder(to)
                        .width(None)
                        .on_edit(|a: &mut App| &mut current(a).end)
                        .build(k)
                        .grow(1.)
                        .key("smart-end"),
                );
            }
            body = body.child(line);
            if multi {
                let words = catalog::search_words(&e.search.text);
                let options: Vec<_> = e
                    .options
                    .iter()
                    .filter(|(_, name)| playlist_name_matches(name, &words))
                    .collect();
                if options.is_empty() {
                    body = body.child(ui::copy(
                        l.tr("No matches", "Aucun résultat", "Sin resultados"),
                        k,
                    ))
                }
                if options.len() > 12 {
                    body = body.child(pager(k, e.offset, options.len().div_ceil(12), false))
                }
                for (value, name) in options.into_iter().skip(e.offset * 12).take(12) {
                    let v = value.clone();
                    if folder {
                        body = body.child(option(k, name, move |a| {
                            let e = current(a);
                            e.entry.parent = v.parse().unwrap();
                            e.panel = Panel::Form
                        }));
                    } else {
                        body = body.child(
                            Checkbox::new(e.rule().values.contains(value))
                                .label(name)
                                .on_toggle(move |a: &mut App| {
                                    let e = current(a);
                                    let p = e.path.clone();
                                    let values = &mut e.modify(&p).values;
                                    if values.contains(&v) {
                                        values.retain(|x| x != &v)
                                    } else {
                                        values.push(v.clone())
                                    }
                                })
                                .build(k)
                                .key(format!("smart-choice-{value}")),
                        )
                    }
                }
            } else {
                let mut values = vec![e.search.text.trim().to_owned()];
                if between {
                    values.push(e.end.text.trim().to_owned())
                }
                let mut test = e.rule().clone();
                test.values.clone_from(&values);
                body = body.child(
                    Button::new(l.tr("Apply", "Appliquer", "Aplicar"))
                        .variant(ButtonVariant::Submit)
                        .disabled(!test.valid())
                        .on_press(move |a: &mut App| current(a).set(values.clone()))
                        .build(k)
                        .default_button()
                        .key("smart-apply"),
                );
                if period {
                    for v in ["1", "7", "30", "3m", "6m", "year"] {
                        body = body.child(option(
                            k,
                            a.music.smart.data.label(e.rule().field, v, l),
                            move |a| current(a).set(vec![v.into()]),
                        ))
                    }
                }
            }
        }
        _ => {}
    }
    body
}
fn preview(a: &App, k: &Kit, e: &Edit) -> El {
    let l = a.language();
    let data = &a.music.smart.data;
    let items = data.items(a.active_tab);
    let tanda = a.active_tab == Tab::Tandas;
    let count = e.preview.len();
    let seconds = e
        .preview
        .iter()
        .map(|id| items.get(id)?.first(Duration).parse::<u64>().ok())
        .sum::<Option<u64>>();
    let kind = match (tanda, count) {
        (true, 1) => "tanda",
        (true, _) => "tandas",
        (false, 1) => l.tr("track", "morceau", "tema"),
        (false, _) => l.tr("tracks", "morceaux", "temas"),
    };
    let mut head = row().w_full().center_y().gap(6.).child(
        text(format!("{count} {kind}"))
            .font(k.ty.body_medium)
            .color(k.c.text_base),
    );
    if let Some(seconds) = seconds.filter(|_| count > 0) {
        let duration =
            crate::audio_ui::duration_label(Some(std::time::Duration::from_secs(seconds)));
        head = head.child(
            text(format!("·  {duration}"))
                .font(k.ty.ui)
                .color(k.c.text_muted),
        );
    }
    if count > 10 {
        head = head
            .child(spacer())
            .child(pager(k, e.page, count.div_ceil(10), true))
    }
    let mut body = col().w_full().gap(2.).child(head.pb(4.));
    for &id in e.preview.iter().skip(e.page * 10).take(10) {
        let Some(x) = items.get(&id) else { continue };
        let playing = a
            .audio
            .active_preview()
            .is_some_and(|(t, _)| x.members.as_ref().map_or(t.id == id, |m| m.contains(&t.id)));
        let label = if playing {
            "Pause"
        } else {
            l.tr("Preview", "Préécouter", "Escuchar")
        };
        let name = if x.first(Name).is_empty() {
            format!("Tanda #{id}")
        } else {
            x.first(Name).into()
        };
        let artist = x.first(if tanda {
            Main
        } else if a.active_tab == Tab::Cortinas {
            Artist
        } else {
            Orchestra
        });
        let meta = [artist, x.first(Year)]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
        body = body.child(
            row()
                .w_full()
                .gap(8.)
                .center_y()
                .child(
                    IconButton::new(if playing {
                        &crate::audio_ui::PAUSE_ICON
                    } else {
                        &crate::audio_ui::PLAY_ICON
                    })
                    .variant(IconButtonVariant::Ghost)
                    .label(label)
                    .help(label)
                    .on_press(move |a: &mut App| {
                        if tanda {
                            tandas::preview_tanda(a, id)
                        } else if let Ok((db, s)) = &a.catalog {
                            if let Some(t) = db.find_track(id) {
                                a.audio
                                    .search(s, db, t, catalog::PlaybackMode::Preview, None);
                            }
                        }
                    })
                    .build(k)
                    .key(format!("smart-listen-{id}")),
                )
                .child(
                    text(name)
                        .font(k.ty.body)
                        .color(k.c.text_base)
                        .grow(1.)
                        .shrink()
                        .min_w(0.)
                        .truncate(),
                )
                .child(
                    text(meta)
                        .font(k.ty.ui)
                        .color(k.c.text_muted)
                        .shrink()
                        .min_w(0.)
                        .truncate(),
                ),
        )
    }
    body
}
fn form(a: &App, k: &Kit, e: &Edit) -> El {
    let l = a.language();
    let mut body = col().w_full().gap(8.);
    let label = l.tr("Name", "Nom", "Nombre");
    let input = TextInput::new(&e.name)
        .label(label)
        .placeholder(label)
        .width(None)
        .on_edit(|a: &mut App| &mut current(a).name)
        .build(&a.field_kit(k, Role::Form))
        .key("smart-name");
    let mut name = row()
        .w_full()
        .center_y()
        .gap(6.)
        .child(input.grow(1.).min_w(0.));
    if e.entry.query.is_some() {
        name = name.child(
            Button::new("↻")
                .variant(ButtonVariant::Outline)
                .help(auto_label(l))
                .disabled(e.auto_name.as_deref() == Some(&e.name.text))
                .on_press(|a: &mut App| {
                    let e = current(a);
                    e.name.clear();
                    e.dirty = true
                })
                .build(k)
                .key("smart-auto"),
        );
    }
    body = body.child(name);
    let folder = entry(a, e.entry.parent).map_or(title(l, a.active_tab), |e| &e.name);
    let mut line = row()
        .w_full()
        .center_y()
        .gap(6.)
        .child(icon(&FOLDER_ICON, 16.).color(k.c.text_muted))
        .child(
            control(k, folder, &[], Panel::Folder)
                .grow(1.)
                .key("smart-parent"),
        );
    if let Some(q) = &e.entry.query {
        line = line
            .child(
                text(l.tr("Sort by", "Trier par", "Ordenar por"))
                    .font(k.ty.body)
                    .color(k.c.text_muted),
            )
            .child(
                control(k, q.sort.label(l), &[], Panel::Sort)
                    .grow(1.)
                    .key("smart-sort"),
            )
            .child(
                Button::new(if q.desc { "↓" } else { "↑" })
                    .variant(ButtonVariant::Outline)
                    .disabled(q.sort == Random)
                    .help(l.tr("Reverse order", "Inverser le tri", "Invertir orden"))
                    .on_press(|a: &mut App| {
                        let e = current(a);
                        let q = e.entry.query.as_mut().unwrap();
                        q.desc = !q.desc;
                        e.dirty = true
                    })
                    .build(k),
            );
        let divider = || el().w_full().h(1.).fill(k.c.text_base.alpha(0.16));
        let conditions = rules(a, k, col().w_full().gap(6.), &q.root, vec![]);
        body = body.child(line).child(divider()).child(conditions);
        if q.root.valid() {
            body = body.child(divider()).child(preview(a, k, e));
        } else {
            body = body.child(ui::copy(
                l.tr(
                    "Complete each condition to see results.",
                    "Complétez chaque condition pour afficher les résultats.",
                    "Completa cada condición para ver los resultados.",
                ),
                k,
            ))
        }
    } else {
        body = body.child(line)
    }
    body
}
pub(crate) fn dialog(a: &App, layers: &mut Vec<El>, size: Option<[f32; 2]>) {
    let Some(e) = &a.music.smart.edit else { return };
    let l = a.language();
    let k = &a.dialog_kit();
    let [w, h] = size.unwrap_or([800., 650.]);
    let small = matches!(e.panel, Panel::Add | Panel::Actions | Panel::Delete);
    let folder = e.entry.query.is_none();
    let width = (w - 32.).min(match e.panel {
        Panel::Actions if !folder => 640.,
        Panel::Add | Panel::Actions | Panel::Delete => 460.,
        _ => 710.,
    });
    let heading = match e.panel {
        Panel::Add => title(l, a.active_tab).into(),
        Panel::Actions if !folder => format!(
            "{} — {}",
            if a.active_tab == Tab::Tandas {
                l.tr("Smart folder", "Dossier intelligent", "Carpeta inteligente")
            } else {
                l.tr("Smart playlist", "Playlist intelligente", "Lista inteligente")
            },
            e.entry.label(l, &a.music.smart.data)
        ),
        Panel::Actions | Panel::Delete => e.entry.label(l, &a.music.smart.data),
        Panel::Form if e.entry.id == 0 => if folder { add_folder(l) } else { new_label(l, a.active_tab) }.into(),
        Panel::Form if folder => l
            .tr("Edit folder", "Modifier le dossier", "Editar carpeta")
            .into(),
        Panel::Form if a.active_tab == Tab::Tandas => l
            .tr(
                "Edit smart folder",
                "Modifier le dossier intelligent",
                "Editar carpeta inteligente",
            )
            .into(),
        Panel::Form => l
            .tr(
                "Edit smart playlist",
                "Modifier la playlist intelligente",
                "Editar lista inteligente",
            )
            .into(),
        Panel::Fields => l
            .tr(
                "Choose a condition",
                "Choisir une condition",
                "Elegir una condición",
            )
            .into(),
        Panel::Folder => l.tr("Folder", "Dossier", "Carpeta").into(),
        Panel::Sort => l.tr("Sort by", "Trier par", "Ordenar por").into(),
        _ => e.rule().field.label(l).into(),
    };
    let explain = !folder && matches!(e.panel, Panel::Actions | Panel::Form);
    let available = if explain { h - 40. } else { h };
    let body = if small {
        actions(a, k, e, width, available)
    } else {
        let is_form = e.panel == Panel::Form;
        let compact = h < 590.;
        let content = if e.panel == Panel::Fields {
            condition_picker(a, k, e, width, compact)
        } else if is_form {
            form(a, k, e)
        } else {
            choices(a, k, e)
        };
        let height = if e.panel == Panel::Fields {
            let limit = match (a.active_tab == Tab::Tandas, compact) {
                (true, true) => 324.,
                (true, false) => 434.,
                (false, true) => 274.,
                (false, false) => 364.,
            };
            (h - 148.).clamp(150., limit)
        } else if is_form && folder {
            90.
        } else {
            let limit = if is_form {
                (120. + e.query().root.rows() as f32 * 32. + e.preview.len().min(10) as f32 * 26.)
                    .min(500.)
            } else {
                420.
            };
            (available - 195.).clamp(150., limit)
        };
        let viewport = col()
            .w_full()
            .h(height)
            .key(format!("smart-scroll-{}", e.panel as u8))
            .scroll(ScrollSpec::default())
            .child(if is_form && !folder {
                // Leave room inside the scroll clip for the name field's focus ring.
                content.pl(4.).pr(10.).py(3.)
            } else {
                content.pr(9.)
            });
        let mut footer = row()
            .key(format!("smart-footer-{}", e.panel as u8))
            .w_full()
            .center_y()
            .justify_end()
            .gap(8.);
        if is_form {
            let valid = e
                .entry
                .query
                .as_ref()
                .map_or(!e.name.text.trim().is_empty(), |q| q.root.valid());
            footer = footer
                .child(
                    ui::action(l.tr("Cancel", "Annuler", "Cancelar"))
                        .variant(ButtonVariant::Outline)
                        .on_press(close)
                        .build(k),
                )
                .child(
                    ui::action(if e.entry.id == 0 {
                        l.tr("Create", "Créer", "Crear")
                    } else {
                        save_label(l)
                    })
                    .variant(ButtonVariant::Submit)
                    .disabled(!valid)
                    .on_press_tx(persist)
                    .build(k)
                    .default_button()
                    .key("smart-save"),
                );
        } else {
            let multi = e.panel == Panel::Values && e.rule().field.choices();
            if multi && e.query().root.valid() {
                let summary = e.entry.label(l, &a.music.smart.data);
                let n = e.preview.len();
                let label = if a.active_tab == Tab::Tandas {
                    "tandas"
                } else {
                    l.tr("tracks", "morceaux", "temas")
                };
                footer = footer
                    .child(
                        text(summary)
                            .key("smart-summary")
                            .font(k.ty.body)
                            .color(k.c.text_base)
                            .grow(1.)
                            .min_w(0.)
                            .shrink()
                            .truncate(),
                    )
                    .child(
                        text(format!("{n} {label}"))
                            .key("smart-count")
                            .font(k.ty.body_medium)
                            .color(k.c.text_muted),
                    );
            }
            footer = footer.child(
                ui::action(if multi {
                    l.tr("Done", "Terminé", "Listo")
                } else {
                    l.tr("Back", "Retour", "Volver")
                })
                .on_press(|a: &mut App| current(a).panel = Panel::Form)
                .build(k)
                .key("smart-back"),
            );
        }
        let panel = if is_form && !folder {
            col().px(12.).pb(12.)
        } else {
            col().padding(12.)
        };
        panel
            .w_full()
            .gap(10.)
            .fill(k.c.layer_01)
            .child(k.scroll_bar(viewport))
            .child(footer)
            .key("smart-content")
    };
    let mut dialog = Dialog::new("smart-dialog", &heading);
    if explain && a.active_tab == Tab::Tandas {
        dialog = dialog.description(l.tr(
            "This folder updates automatically as your tandas change.",
            "Ce dossier se met à jour automatiquement lorsque vos tandas changent.",
            "Esta carpeta se actualiza automáticamente cuando cambian tus tandas.",
        ));
    } else if explain {
        dialog = dialog.description(l.tr(
            "This playlist updates automatically as your music library changes.",
            "Cette playlist se met à jour automatiquement lorsque votre bibliothèque musicale évolue.",
            "Esta lista se actualiza automáticamente cuando cambia tu biblioteca musical.",
        ));
    }
    dialog
        .open(true)
        .fit()
        .width(width)
        .close_label(l.close())
        .on_close(|a: &mut App| {
            if matches!(
                current(a).panel,
                Panel::Fields | Panel::Folder | Panel::Sort | Panel::Operators | Panel::Values
            ) {
                current(a).panel = Panel::Form
            } else {
                close(a)
            }
        })
        .child(body)
        .build(k, layers);
}
