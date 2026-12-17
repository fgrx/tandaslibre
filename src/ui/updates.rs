use crate::catalog::distribution;
use crate::{
    appearance::Button,
    broadcast::Transport,
    diagnostics,
    i18n::Language,
    ui::App,
    update::{self, Package, Platform, Update},
};
use rune::{col, row, text, El, Tx, Waker};
use rune_kit::{ButtonVariant, Kit, Switch};
use rusqlite::OptionalExtension;
use semver::Version;
use std::{
    sync::mpsc::{self, Receiver, Sender, TryRecvError},
    thread,
    time::{Duration, Instant},
};

const INTERVAL: Duration = Duration::from_secs(86400);

enum State {
    Idle,
    Checking,
    Checked,
    Downloading(u8),
    Ready(Package),
    Preparing,
    Failed,
}

enum Event {
    Checked(Option<Update>),
    Progress(u8),
    Ready(Package),
    Prepared(Package),
    Failed,
}

enum CatalogueState {
    Idle,
    Checking(Receiver<anyhow::Result<Option<distribution::Offer>>>),
    Current,
    Available(distribution::Offer),
    Downloading(Receiver<anyhow::Result<()>>),
    Pending,
    Failed,
}

struct Catalogue {
    version: Option<Version>,
    state: CatalogueState,
    dismissed: bool,
    previous_failure: bool,
}

impl Catalogue {
    fn check(&mut self, wake: Waker) {
        if matches!(
            self.state,
            CatalogueState::Downloading(_) | CatalogueState::Pending | CatalogueState::Checking(_)
        ) {
            return;
        }
        let current = self.version.clone();
        let (send, recv) = mpsc::channel();
        thread::spawn(move || {
            let _ = send.send(distribution::discover(current.as_ref()));
            wake();
        });
        self.state = CatalogueState::Checking(recv);
    }

    fn poll(&mut self) -> bool {
        self.state = match &self.state {
            CatalogueState::Checking(receiver) => match receiver.try_recv() {
                Ok(Ok(Some(offer))) => CatalogueState::Available(offer),
                Ok(Ok(None)) => CatalogueState::Current,
                Err(TryRecvError::Empty) => return false,
                _ => CatalogueState::Failed,
            },
            CatalogueState::Downloading(receiver) => match receiver.try_recv() {
                Ok(Ok(())) => CatalogueState::Pending,
                Err(TryRecvError::Empty) => return false,
                _ => CatalogueState::Failed,
            },
            _ => return false,
        };
        true
    }
}

pub(super) struct Updates {
    platform: Platform,
    automatic: bool,
    beta: bool,
    ignored: String,
    next: Instant,
    events: Option<Receiver<Event>>,
    state: State,
    available: Option<Update>,
    catalogue: Option<Catalogue>,
    dismissed: bool,
}

impl App {
    pub(crate) fn with_updates(mut self) -> Self {
        if let (Some(platform), Ok((_, settings))) = (Platform::installed(), &self.catalog) {
            let read = |key: &str| -> Option<String> {
                settings
                    .db
                    .query_row("SELECT value FROM settings WHERE key=?1", [key], |row| {
                        row.get(0)
                    })
                    .optional()
                    .unwrap_or_default()
            };
            self.updates = Some(Updates {
                catalogue: std::env::args_os()
                    .nth(1)
                    .is_none_or(|a| a.to_string_lossy().starts_with("--"))
                    .then(|| Catalogue {
                        version: distribution::installed(&settings.db).unwrap_or_default(),
                        state: CatalogueState::Idle,
                        previous_failure: read("catalogue_failed").as_deref() == Some("true"),
                        dismissed: false,
                    }),
                platform,
                automatic: read("updates_auto").as_deref() != Some("false"),
                beta: read("updates_beta").as_deref() == Some("true"),
                ignored: read("updates_ignore").unwrap_or_default(),
                next: Instant::now(),
                state: State::Idle,
                events: None,
                available: None,
                dismissed: false,
            });
        }
        self
    }
}

impl Updates {
    fn run(
        &mut self,
        waker: Waker,
        work: impl FnOnce(&Sender<Event>, &Waker) -> anyhow::Result<Event> + Send + 'static,
    ) {
        let (sender, receiver) = mpsc::channel();
        let worker = thread::Builder::new()
            .name("app-update".into())
            .spawn(move || {
                let result = work(&sender, &waker);
                let event = result.unwrap_or_else(|error| {
                    diagnostics::failure("updates", "Update operation failed", error.as_ref());
                    Event::Failed
                });
                let _ = sender.send(event);
                waker();
            });
        match worker {
            Ok(_) => self.events = Some(receiver),
            Err(error) => {
                diagnostics::failure("updates", "Could not start worker", &error);
                self.state = State::Failed;
            }
        }
    }

    fn check(&mut self, waker: Waker) {
        if let Some(catalogue) = &mut self.catalogue {
            catalogue.check(waker.clone());
        }
        self.next = Instant::now() + INTERVAL;
        self.available = None;
        self.state = State::Checking;
        let platform = self.platform.clone();
        let beta = self.beta;
        self.run(waker, move |_, _| {
            Ok(Event::Checked(update::check(&platform, beta)?))
        });
    }

    fn status(&self, lang: Language) -> String {
        match self.state {
            State::Idle => "",
            State::Checking => lang.tr(
                "Checking for updates",
                "Recherche en cours",
                "Buscando actualizaciones",
            ),
            State::Checked if self.available.is_none() => lang.tr(
                "No compatible update available.",
                "Aucune mise à jour compatible.",
                "No hay actualizaciones compatibles.",
            ),
            State::Checked => "",
            State::Downloading(percent) => {
                return format!(
                    "{} {percent} %",
                    lang.tr("Downloading", "Téléchargement", "Descarga")
                )
            }
            State::Ready(_) => lang.tr(
                "Download verified. Restart to install.",
                "Téléchargement vérifié. Redémarrez pour installer.",
                "Descarga verificada. Reinicia para instalar.",
            ),
            State::Preparing => lang.tr(
                "Backing up your library",
                "Sauvegarde de la bibliothèque",
                "Guardando la biblioteca",
            ),
            State::Failed => lang.tr(
                "Update failed. Try again.",
                "Échec de la mise à jour. Réessayez.",
                "Error de actualización. Inténtalo de nuevo.",
            ),
        }
        .into()
    }
}

pub(super) fn poll(app: &mut App, tx: &mut Tx) -> bool {
    let (Some(u), Some(waker)) = (&mut app.updates, &app.audio.waker) else {
        return false;
    };
    let mut changed = u.catalogue.as_mut().is_some_and(Catalogue::poll);
    while let Some(receiver) = &u.events {
        let event = match receiver.try_recv() {
            Ok(event) => event,
            Err(TryRecvError::Disconnected) => Event::Failed,
            Err(TryRecvError::Empty) => return changed,
        };
        changed = true;
        if let Event::Progress(percent) = event {
            u.state = State::Downloading(percent);
            continue;
        }
        u.events = None;
        u.state = match event {
            Event::Checked(update) => {
                u.dismissed = update
                    .as_ref()
                    .is_some_and(|new| new.version.to_string() == u.ignored);
                u.available = update;
                State::Checked
            }
            Event::Ready(package) => State::Ready(package),
            Event::Prepared(package) => {
                if !matches!(app.audio.broadcast.transport, Transport::Idle) {
                    State::Ready(package)
                } else {
                    match update::launch(package, &u.platform) {
                        Ok(()) => {
                            tx.quit();
                            State::Preparing
                        }
                        Err(error) => {
                            diagnostics::failure(
                                "updates",
                                "Installer launch failed",
                                error.as_ref(),
                            );
                            State::Failed
                        }
                    }
                }
            }
            Event::Failed => State::Failed,
            Event::Progress(_) => unreachable!(),
        };
    }
    if u.automatic && !matches!(u.state, State::Ready(_) | State::Preparing) {
        if Instant::now() >= u.next {
            u.check(waker.clone());
            changed = true;
        }
        tx.wake_after(u.next.saturating_duration_since(Instant::now()));
    }
    changed
}

fn action(app: &mut App) {
    let (Some(u), Some(waker), Ok((_, settings))) =
        (&mut app.updates, &app.audio.waker, &app.catalog)
    else {
        return;
    };
    let Some(update) = u.available.clone() else {
        return;
    };
    match u.state {
        State::Downloading(_) => {
            // Disconnecting this receiver also cancels the writer on its next chunk.
            u.events = None;
            u.state = State::Checked;
        }
        State::Ready(_) if matches!(app.audio.broadcast.transport, Transport::Idle) => {
            let State::Ready(package) = std::mem::replace(&mut u.state, State::Preparing) else {
                unreachable!()
            };
            let database = settings.database_path().to_owned();
            u.run(waker.clone(), move |_, _| {
                package.prepare(&database)?;
                Ok(Event::Prepared(package))
            });
        }
        State::Checked | State::Failed => {
            u.state = State::Downloading(0);
            u.run(waker.clone(), move |sender, wake| {
                let percent = std::cell::Cell::new(0);
                let package = update::download(update, |value| {
                    if percent.replace(value) != value {
                        if sender.send(Event::Progress(value)).is_err() {
                            return false;
                        }
                        wake();
                    }
                    true
                })?;
                Ok(Event::Ready(package))
            });
        }
        _ => {}
    }
}

fn preference(app: &mut App, key: &'static str) {
    let (Some(u), Ok((_, settings))) = (&mut app.updates, &app.catalog) else {
        return;
    };
    let value = match key {
        "updates_auto" => (!u.automatic).to_string(),
        "updates_beta" => (!u.beta).to_string(),
        _ => u
            .available
            .as_ref()
            .map(|a| a.version.to_string())
            .unwrap_or_default(),
    };
    if let Err(error) = settings.write(key, &value) {
        app.error = Some((app.language().settings(), error.to_string()));
        return;
    }
    match key {
        "updates_auto" => {
            u.automatic = !u.automatic;
            if u.automatic {
                u.next = Instant::now();
            }
        }
        "updates_beta" => {
            u.beta = !u.beta;
            u.available = None;
            u.events = None;
            u.state = State::Idle;
            u.next = Instant::now();
        }
        _ => {
            u.ignored = value;
            u.dismissed = true;
        }
    }
    if let Some(wake) = &app.audio.waker {
        wake();
    }
}

fn controls(app: &App, u: &Updates, kit: &Kit, toast: bool) -> El {
    let lang = app.language();
    let busy = !matches!(app.audio.broadcast.transport, Transport::Idle);
    let label = match u.state {
        State::Downloading(_) => lang.cancel(),
        State::Ready(_) | State::Preparing => lang.tr(
            "Install and restart",
            "Installer et redémarrer",
            "Instalar y reiniciar",
        ),
        State::Failed => lang.tr("Retry", "Réessayer", "Reintentar"),
        _ => lang.tr(
            "Download update",
            "Télécharger la mise à jour",
            "Descargar actualización",
        ),
    };
    let mut buttons = row().gap(8.0).flex_wrap().child(
        Button::new(label)
            .disabled(
                matches!(u.state, State::Preparing) || (busy && matches!(u.state, State::Ready(_))),
            )
            .on_press(action)
            .build(kit)
            .key(if toast {
                "download-update"
            } else {
                "settings-download-update"
            }),
    );
    if toast && !matches!(u.state, State::Preparing) {
        buttons = buttons.child(
            Button::new(lang.tr("Later", "Plus tard", "Más tarde"))
                .variant(ButtonVariant::Outline)
                .on_press(|app: &mut App| {
                    if let Some(u) = &mut app.updates {
                        u.dismissed = true
                    }
                })
                .build(kit)
                .key("dismiss-update"),
        );
        if matches!(u.state, State::Checked | State::Failed) {
            buttons = buttons.child(
                Button::new(lang.tr(
                    "Skip this version",
                    "Ignorer cette version",
                    "Omitir esta versión",
                ))
                .variant(ButtonVariant::Outline)
                .on_press(|app| preference(app, "updates_ignore"))
                .build(kit),
            );
        }
    }
    buttons.into()
}

fn content(app: &App, u: &Updates, kit: &Kit, toast: bool) -> El {
    let lang = app.language();
    let mut body = col().gap(8.0).w_full();
    if let Some(update) = &u.available {
        let label = lang.tr(
            "Version available:",
            "Version disponible :",
            "Versión disponible:",
        );
        body = body.child(
            text(format!("{label} {}", update.version))
                .role("status")
                .font(kit.ty.body_medium)
                .color(kit.c.text_base)
                .wrap(),
        );
        if let Some(notes) = update
            .notes
            .get(lang.code())
            .or_else(|| update.notes.get("en"))
        {
            let copy = text(format!("• {}", notes.join("\n• ")))
                .font(kit.ty.body)
                .color(kit.c.text_muted)
                .wrap();
            body = body.child(if toast { copy.max_lines(5) } else { copy });
        }
    }
    let status = u.status(lang);
    if !status.is_empty() {
        body = body.child(text(status).role("status").color(kit.c.text_muted).wrap());
    }
    if u.available.is_some() {
        body = body.child(controls(app, u, kit, toast));
    }
    body.into()
}

fn catalogue_panel(c: &Catalogue, lang: Language, kit: &Kit, toast: bool) -> El {
    let label = lang.tr(
        "Discover catalogue",
        "Catalogue Découverte",
        "Catálogo Descubrir",
    );
    let current = c
        .version
        .as_ref()
        .map(ToString::to_string)
        .unwrap_or_else(|| lang.tr("included", "intégré", "incluido").into());
    let mut body = col().gap(8.0).w_full().child(
        text(format!("{label} · {current}"))
            .font(kit.ty.body_medium)
            .color(kit.c.text_base)
            .wrap(),
    );
    if c.previous_failure && !matches!(c.state, CatalogueState::Pending) {
        body=body.child(text(lang.tr("The previous catalogue could not be applied. Your library was preserved.",
            "Le catalogue précédent n’a pas pu être appliqué. Votre bibliothèque a été conservée.",
            "No se pudo aplicar el catálogo anterior. Se conservó tu biblioteca.")).color(kit.c.text_base).wrap());
    }
    let status = match &c.state {
        CatalogueState::Available(offer) => format!(
            "{} {}",
            lang.tr("New catalogue:", "Nouveau catalogue :", "Nuevo catálogo:"),
            offer.version
        ),
        CatalogueState::Downloading(_) => lang
            .tr(
                "Downloading catalogue",
                "Téléchargement du catalogue",
                "Descargando catálogo",
            )
            .into(),
        CatalogueState::Pending => lang
            .tr(
                "Verified. Changes apply at next launch.",
                "Catalogue vérifié. Les changements seront appliqués au prochain lancement.",
                "Catálogo verificado. Se aplicará al volver a abrir la aplicación.",
            )
            .into(),
        CatalogueState::Checking(_) => lang
            .tr(
                "Checking catalogue",
                "Vérification du catalogue",
                "Comprobando catálogo",
            )
            .into(),
        CatalogueState::Current => lang
            .tr(
                "No newer compatible catalogue.",
                "Aucun catalogue compatible plus récent.",
                "No hay un catálogo compatible más reciente.",
            )
            .into(),
        CatalogueState::Failed => lang
            .tr(
                "Catalogue update failed. Check again.",
                "Échec de la mise à jour du catalogue. Relancez la recherche.",
                "Error al actualizar el catálogo. Vuelve a buscar.",
            )
            .into(),
        CatalogueState::Idle => String::new(),
    };
    if !status.is_empty() {
        body = body.child(text(status).color(kit.c.text_muted).wrap());
    }
    let mut buttons = row().gap(8.0).flex_wrap();
    if matches!(c.state, CatalogueState::Available(_)) {
        buttons = buttons.child(
            Button::new(lang.tr(
                "Download catalogue",
                "Télécharger le catalogue",
                "Descargar catálogo",
            ))
            .on_press(|app: &mut App| {
                let (Some(c), Some(wake), Ok((_, settings))) = (
                    app.updates.as_mut().and_then(|u| u.catalogue.as_mut()),
                    app.audio.waker.clone(),
                    &app.catalog,
                ) else {
                    return;
                };
                let CatalogueState::Available(offer) = &c.state else {
                    return;
                };
                let offer = offer.clone();
                let path = settings.database_path().to_owned();
                let (send, recv) = mpsc::channel();
                thread::spawn(move || {
                    let _ = send.send(distribution::stage(path, offer));
                    wake();
                });
                c.state = CatalogueState::Downloading(recv);
            })
            .build(kit),
        );
    }
    if toast {
        buttons = buttons.child(
            Button::new(lang.tr("Later", "Plus tard", "Más tarde"))
                .variant(ButtonVariant::Outline)
                .on_press(|app: &mut App| {
                    if let Some(c) = app.updates.as_mut().and_then(|u| u.catalogue.as_mut()) {
                        c.dismissed = true
                    }
                })
                .build(kit),
        );
    } else {
        buttons = buttons.child(
            Button::new(lang.tr(
                "Check catalogue",
                "Vérifier le catalogue",
                "Comprobar catálogo",
            ))
            .variant(ButtonVariant::Outline)
            .disabled(matches!(
                c.state,
                CatalogueState::Pending
                    | CatalogueState::Checking(_)
                    | CatalogueState::Downloading(_)
            ))
            .on_press(|app: &mut App| {
                if let (Some(c), Some(wake)) = (
                    app.updates.as_mut().and_then(|u| u.catalogue.as_mut()),
                    app.audio.waker.clone(),
                ) {
                    c.check(wake)
                }
            })
            .build(kit),
        );
    }
    body.child(buttons).into()
}

pub(super) fn notice(app: &App, kit: &Kit) -> Option<El> {
    let u = app.updates.as_ref()?;
    if !matches!(app.audio.broadcast.transport, Transport::Idle) {
        return None;
    }
    let panel = if u.available.is_some() && !u.dismissed {
        content(app, u, kit, true)
    } else {
        let c = u.catalogue.as_ref()?;
        if c.dismissed
            || !matches!(
                c.state,
                CatalogueState::Available(_)
                    | CatalogueState::Downloading(_)
                    | CatalogueState::Pending
            )
        {
            return None;
        }
        catalogue_panel(c, app.language(), kit, true)
    };
    let card = col()
        .key("update-notice")
        .w_full()
        .max_w(440.0)
        .padding(12.0)
        .radius(kit.radius.md)
        .fill(kit.c.layer_01)
        .border(1.0, kit.c.text_base.alpha(0.20))
        .child(panel);
    Some(kit.elevate(card, &kit.elevation.floating))
}

pub(crate) fn settings(app: &App, kit: &Kit) -> Option<El> {
    let u = app.updates.as_ref()?;
    let lang = app.language();
    let installed = lang.tr(
        "Installed version:",
        "Version installée :",
        "Versión instalada:",
    );
    Some(
        col()
            .key("updates-settings")
            .gap(8.0)
            .child(
                text(lang.tr(
                    "App updates",
                    "Mises à jour de l’application",
                    "Actualizaciones de la aplicación",
                ))
                .font(kit.ty.body_medium)
                .color(kit.c.text_base)
                .wrap(),
            )
            .child(
                text(format!("{installed} {}", env!("CARGO_PKG_VERSION")))
                    .color(kit.c.text_muted)
                    .wrap(),
            )
            .child(
                Switch::new(u.automatic)
                    .label(lang.tr(
                        "Check at startup and daily",
                        "Vérifier au démarrage puis chaque jour",
                        "Buscar al iniciar y cada día",
                    ))
                    .standard()
                    .on_toggle(|app| preference(app, "updates_auto"))
                    .build(kit),
            )
            .child(
                Switch::new(u.beta)
                    .label(lang.tr(
                        "Include beta versions",
                        "Inclure les versions bêta",
                        "Incluir versiones beta",
                    ))
                    .standard()
                    .disabled(matches!(
                        u.state,
                        State::Preparing | State::Downloading(_) | State::Ready(_)
                    ))
                    .on_toggle(|app| preference(app, "updates_beta"))
                    .build(kit),
            )
            .child(content(app, u, kit, false))
            .child(
                Button::new(lang.tr(
                    "Check for updates",
                    "Rechercher des mises à jour",
                    "Buscar actualizaciones",
                ))
                .variant(ButtonVariant::Outline)
                .disabled(
                    u.events.is_some() || matches!(u.state, State::Ready(_) | State::Preparing),
                )
                .on_press(|app: &mut App| {
                    if let (Some(u), Some(waker)) = (&mut app.updates, &app.audio.waker) {
                        u.check(waker.clone());
                    }
                })
                .build(kit),
            )
            .children(
                u.catalogue
                    .as_ref()
                    .map(|c| catalogue_panel(c, lang, kit, false)),
            )
            .into(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notice_waits_for_broadcast_and_later_keeps_settings_accessible() {
        let mut rt = rune::App::new(crate::ui::spec())
            .init(|| App::new(Err(std::io::Error::other("test catalog").into())))
            .headless_runtime((640.0, 480.0), rune::Env::default());
        rt.update(|app, _| {
            let (platform, update) = update::fixture();
            app.updates = Some(Updates {
                platform,
                automatic: false,
                beta: false,
                ignored: String::new(),
                next: Instant::now(),
                events: None,
                state: State::Checked,
                available: Some(update),
                catalogue: None,
                dismissed: false,
            });
            app.audio.broadcast.transport = Transport::Waiting(Instant::now());
        });
        rt.frame(0.3);
        assert!(rt.find("download-update").is_none());
        rt.update(|app, _| app.audio.broadcast.transport = Transport::Idle);
        rt.frame(0.3);
        assert!(rt.find("download-update").is_some());
        let title = rt
            .elements()
            .into_iter()
            .find(|el| el.text.as_deref() == Some("Version available: 1.0.0"))
            .unwrap();
        assert!(!title.text_cut);
        let (x, y) = rt.find("dismiss-update").unwrap();
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.3);
        assert!(rt.find("download-update").is_none());
        assert!(settings(&rt.state, &rt.state.kit).is_some());
    }
}
