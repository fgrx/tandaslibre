use super::{App, El, Kit, Role, RuneSelect, SelectAppearance};
use rune_kit::{Combobox, ComboboxOption, ComboboxState};

pub(crate) struct SearchSelect<'a> {
    app: &'a App,
    inner: Combobox<App>,
    trigger: RuneSelect,
    disabled: bool,
}

impl SearchSelect<'_> {
    pub fn width(mut self, width: f32) -> Self {
        self.trigger = self.trigger.width(width);
        self
    }

    pub fn fill(mut self) -> Self {
        self.trigger = self.trigger.fill();
        self
    }

    pub fn menu_width(mut self, width: f32) -> Self {
        self.inner = self.inner.width(width);
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn build(self, kit: &Kit, layers: &mut Vec<El>) -> El {
        let palette = self.app.palette();
        let background = palette.color(Role::Form).unwrap_or(kit.c.bg_base);
        let mut field = palette.on_field(kit, background);
        field.c.layer_01 = background;
        let mut trigger_kit = field.clone();
        trigger_kit.glyph.chevron_down = field.glyph.search;
        trigger_kit.glyph.chevron_up = field.glyph.search;
        let trigger = self.trigger.disabled(self.disabled).trigger(&trigger_kit);
        self.inner
            .disabled(self.disabled)
            .surface_fill(background)
            .trigger(trigger)
            .build(&field, layers)
    }
}

pub(crate) fn search_select<'a>(
    app: &'a App,
    key: &'static str,
    label: &str,
    options: Vec<String>,
    selected: Option<usize>,
    placeholder: &str,
    choose: impl Fn(&mut App, usize) + 'static,
) -> SearchSelect<'a> {
    let closed = ComboboxState::default();
    let state = if app.open_select == Some(key) {
        &app.search_select
    } else {
        &closed
    };
    search_select_with_state(
        app,
        key,
        label,
        options,
        selected,
        placeholder,
        state,
        move |app| {
            if app.open_select != Some(key) {
                app.search_select = ComboboxState::default();
                app.open_select = Some(key);
            }
            &mut app.search_select
        },
        move |app, index| {
            app.open_select = None;
            choose(app, index);
        },
    )
}

pub(crate) fn search_select_with_state<'a>(
    app: &'a App,
    key: impl Into<String>,
    label: &str,
    options: impl IntoIterator<Item = String>,
    selected: Option<usize>,
    placeholder: &str,
    state: &ComboboxState,
    access: impl Fn(&mut App) -> &mut ComboboxState + 'static,
    choose: impl Fn(&mut App, usize) + 'static,
) -> SearchSelect<'a> {
    let key = key.into();
    let lang = app.language();
    let search = lang.tr("Search by name", "Rechercher par nom", "Buscar por nombre");
    let search_label = format!("{search} — {label}");
    let empty = lang.tr("No results", "Aucun résultat", "Sin resultados");
    let mut names = options.into_iter();
    let options: Vec<_> = if state.is_open() {
        names
            .enumerate()
            .map(|(index, name)| ComboboxOption::new(index.to_string(), name))
            .collect()
    } else {
        // Inline forms can have many closed pickers; only their selected labels are rendered.
        selected
            .and_then(|index| {
                names
                    .nth(index)
                    .map(|name| ComboboxOption::new(index.to_string(), name))
            })
            .into_iter()
            .collect()
    };
    let current_id = selected.map(|index| index.to_string());
    let current = options
        .iter()
        .find(|option| Some(option.id.as_str()) == current_id.as_deref());
    let inner = Combobox::new(&key, state, &options, access)
        .label(label)
        .current(current.map(|option| option.id.as_str()))
        .search_placeholder(search)
        .search_label(search_label)
        .empty_message(empty)
        .on_choose(move |app, id, _| {
            if let Ok(index) = id.parse() {
                choose(app, index);
            }
        });
    let trigger = RuneSelect::new::<&str>(format!("{key}-value"), &[])
        .label(label)
        .placeholder(placeholder)
        .current(current.map(|option| option.label.as_str()))
        .appearance(SelectAppearance::Field)
        .open(state.is_open());
    SearchSelect {
        app,
        inner,
        trigger,
        disabled: false,
    }
}

pub(crate) fn search_name_select<'a>(
    app: &'a App,
    key: &'static str,
    (label, all): (&str, &str),
    names: impl IntoIterator<Item = String>,
    current: Option<&str>,
    change: impl Fn(&mut App, Option<String>) + 'static,
) -> SearchSelect<'a> {
    let mut options = vec![all.to_owned()];
    options.extend(names);
    let mut selected = 0;
    if let Some(name) = current {
        selected = options
            .iter()
            .enumerate()
            .skip(1)
            .find_map(|(index, option)| (option == name).then_some(index))
            .unwrap_or(options.len());
        if selected == options.len() {
            options.push(name.to_owned());
        }
    }
    search_select(
        app,
        key,
        label,
        options.clone(),
        Some(selected),
        all,
        move |app, index| {
            change(app, (index != 0).then(|| options[index].clone()));
        },
    )
}
