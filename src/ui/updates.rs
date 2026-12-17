use crate::{appearance::Button, broadcast::Transport, diagnostics, i18n::Language, ui::App};
use anyhow::{bail, Context, Result};
use rune::{col, row, text, El, Tx, Waker};
use rune_kit::{ButtonVariant, Kit};
use semver::Version;
use serde::Deserialize;
use std::{
    ffi::OsStr,
    process::Command,
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
    time::{Duration, Instant},
};

const REPOSITORY: &str = "fgrx/tandaslibre";
const CHECK_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);
const MAC_ARCH: &str = if cfg!(target_arch = "aarch64") {
    "arm64"
} else {
    "x86_64"
};

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    state: String,
}

struct Update {
    version: Version,
    url: String,
}

enum Check {
    NotStarted,
    Running(Receiver<Result<Option<Update>>>),
    Complete,
    Failed,
}

pub(super) struct Updates {
    next_check: Instant,
    check: Check,
    available: Option<Update>,
    dismissed: Option<Version>,
}

impl App {
    pub(crate) fn with_macos_updates(mut self) -> Self {
        let bundled = std::env::current_exe().is_ok_and(|path| {
            path.ends_with("Contents/MacOS/TangoDB")
                && path.ancestors().nth(3).and_then(|path| path.extension())
                    == Some(OsStr::new("app"))
        });
        if bundled {
            self.updates = Some(Updates {
                next_check: Instant::now(),
                check: Check::NotStarted,
                available: None,
                dismissed: None,
            });
        }
        self
    }
}

fn check_release() -> Result<Option<Update>> {
    let response = Command::new("/usr/bin/curl")
        .args([
            "--disable",
            "--silent",
            "--show-error",
            "--max-time",
            "15",
            "--max-filesize",
            "1048576",
            "--header",
            "Accept: application/vnd.github+json",
            "--user-agent",
            "Tandas-Libre",
            "--write-out",
            "\n%{http_code}",
        ])
        .arg(format!(
            "https://api.github.com/repos/{REPOSITORY}/releases/latest"
        ))
        .output()?;
    if !response.status.success() {
        bail!("GitHub request failed");
    }
    let response = std::str::from_utf8(&response.stdout)?;
    let (body, status) = response.rsplit_once('\n').context("Missing HTTP status")?;
    match status {
        "404" => Ok(None), // No published stable release yet.
        "200" => matching_update(
            serde_json::from_str(body)?,
            &Version::parse(env!("CARGO_PKG_VERSION"))?,
            MAC_ARCH,
        ),
        _ => bail!("Unexpected HTTP status"),
    }
}

fn matching_update(release: Release, current: &Version, arch: &str) -> Result<Option<Update>> {
    let tag = release.tag_name;
    let version = Version::parse(tag.strip_prefix('v').unwrap_or(&tag))?;
    if !version.pre.is_empty() || !version.cmp_precedence(current).is_gt() {
        return Ok(None);
    }
    let filename = format!("Tandas-Libre-{version}-macos-{arch}.dmg");
    Ok(release
        .assets
        .iter()
        .any(|asset| asset.name == filename && asset.state == "uploaded")
        .then(|| Update {
            version,
            url: format!("https://github.com/{REPOSITORY}/releases/download/{tag}/{filename}"),
        }))
}

impl Updates {
    fn start(&mut self, waker: Waker) {
        if matches!(self.check, Check::Running(_)) {
            return;
        }
        self.next_check = Instant::now() + CHECK_INTERVAL;
        let (sender, receiver) = mpsc::channel();
        let worker = thread::Builder::new()
            .name("macos-updates".into())
            .spawn(move || {
                let _ = sender.send(check_release());
                waker();
            });
        self.check = match worker {
            Ok(_) => Check::Running(receiver),
            Err(error) => {
                diagnostics::failure("updates", "Could not start version check", &error);
                Check::Failed
            }
        };
    }

    fn poll(&mut self, waker: &Waker, tx: &mut Tx) -> bool {
        if let Check::Running(receiver) = &self.check {
            match receiver.try_recv() {
                Ok(Ok(update)) => {
                    self.available = update;
                    self.check = Check::Complete;
                }
                Ok(Err(_)) | Err(TryRecvError::Disconnected) => {
                    diagnostics::error("updates", "Could not check for a new version");
                    self.check = Check::Failed;
                }
                Err(TryRecvError::Empty) => return false,
            }
            tx.wake_after(self.next_check.saturating_duration_since(Instant::now()));
            return true;
        }
        let remaining = self.next_check.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            self.start(waker.clone());
            if matches!(self.check, Check::Failed) {
                tx.wake_after(CHECK_INTERVAL);
            }
            true
        } else {
            tx.wake_after(remaining);
            false
        }
    }
}

pub(super) fn poll(app: &mut App, tx: &mut Tx) -> bool {
    match (&mut app.updates, &app.audio.waker) {
        (Some(updates), Some(waker)) => updates.poll(waker, tx),
        _ => false,
    }
}

fn dismiss(app: &mut App) {
    if let Some(updates) = &mut app.updates {
        updates.dismissed = updates
            .available
            .as_ref()
            .map(|update| update.version.clone());
    }
}

fn download_button(lang: Language, kit: &Kit) -> El {
    Button::new(lang.tr(
        "Download update",
        "Télécharger la mise à jour",
        "Descargar actualización",
    ))
    .on_press(|app: &mut App| {
        let Some(update) = app
            .updates
            .as_ref()
            .and_then(|updates| updates.available.as_ref())
        else {
            return;
        };
        if webbrowser::open(&update.url).is_ok() {
            dismiss(app);
        } else {
            let lang = app.language();
            app.error = Some((
                lang.tr(
                    "Could not open the download",
                    "Impossible d’ouvrir le téléchargement",
                    "No se pudo abrir la descarga",
                ),
                format!("https://github.com/{REPOSITORY}/releases"),
            ));
        }
    })
    .build(kit)
    .key("download-update")
}

fn version_available(lang: Language, version: &Version) -> String {
    let message = lang.tr(
        "Version available:",
        "Version disponible :",
        "Versión disponible:",
    );
    format!("{message} {version}")
}

pub(super) fn notice(app: &App, kit: &Kit) -> Option<El> {
    if !matches!(app.audio.broadcast.transport, Transport::Idle) {
        return None;
    }
    let updates = app.updates.as_ref()?;
    let update = updates.available.as_ref()?;
    if updates.dismissed.as_ref() == Some(&update.version) {
        return None;
    }
    let lang = app.language();
    let title = version_available(lang, &update.version);
    let card = col()
        .key("macos-update-notice")
        .w_full()
        .max_w(420.0)
        .gap(8.0)
        .padding(12.0)
        .radius(kit.radius.md)
        .fill(kit.c.layer_01)
        .border(1.0, kit.c.text_base.alpha(0.20))
        .child(
            text(title)
                .role("status")
                .font(kit.ty.body_medium)
                .color(kit.c.text_base)
                .wrap(),
        )
        .child(
            text(lang.tr(
                "After downloading, quit Tandas Libre and replace it in Applications.",
                "Après le téléchargement, quittez Tandas Libre et remplacez l’app dans Applications.",
                "Tras descargarla, cierra Tandas Libre y reemplázala en Aplicaciones.",
            ))
            .font(kit.ty.body)
            .color(kit.c.text_muted)
            .wrap(),
        )
        .child(
            row()
                .gap(8.0)
                .flex_wrap()
                .child(download_button(lang, kit))
                .child(
                    Button::new(lang.tr("Later", "Plus tard", "Más tarde"))
                        .variant(ButtonVariant::Outline)
                        .on_press(dismiss)
                        .build(kit)
                        .key("dismiss-update"),
                ),
        );
    Some(kit.elevate(card, &kit.elevation.floating))
}

pub(crate) fn settings(app: &App, kit: &Kit) -> Option<El> {
    let updates = app.updates.as_ref()?;
    let lang = app.language();
    let status = match (&updates.check, &updates.available) {
        (Check::Running(_), _) => lang
            .tr(
                "Checking for updates",
                "Recherche en cours",
                "Buscando actualizaciones",
            )
            .into(),
        (Check::Failed, _) => lang
            .tr(
                "Could not check for updates. Try again.",
                "La recherche a échoué. Réessayez.",
                "No se pudo buscar. Inténtalo de nuevo.",
            )
            .into(),
        (_, Some(update)) => version_available(lang, &update.version),
        (Check::Complete, None) => lang
            .tr(
                "No compatible update is available.",
                "Aucune mise à jour compatible n’est disponible.",
                "No hay ninguna actualización compatible.",
            )
            .into(),
        (Check::NotStarted, None) => String::new(),
    };
    let installed = lang.tr(
        "Installed version:",
        "Version installée :",
        "Versión instalada:",
    );
    Some(
        col()
            .key("macos-updates-settings")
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
            .children(
                (!status.is_empty())
                    .then(|| text(status).role("status").color(kit.c.text_muted).wrap()),
            )
            .child(
                row()
                    .gap(8.0)
                    .flex_wrap()
                    .child(
                        Button::new(lang.tr(
                            "Check for updates",
                            "Rechercher des mises à jour",
                            "Buscar actualizaciones",
                        ))
                        .variant(ButtonVariant::Outline)
                        .disabled(matches!(updates.check, Check::Running(_)))
                        .on_press(|app: &mut App| {
                            if let (Some(updates), Some(waker)) =
                                (&mut app.updates, &app.audio.waker)
                            {
                                updates.start(waker.clone());
                            }
                        })
                        .build(kit),
                    )
                    .children(
                        updates
                            .available
                            .as_ref()
                            .map(|_| download_button(lang, kit)),
                    ),
            )
            .into(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(tag: &str, filename: &str, state: &str) -> Release {
        Release {
            tag_name: tag.into(),
            assets: vec![Asset {
                name: filename.into(),
                state: state.into(),
            }],
        }
    }

    #[test]
    fn only_a_newer_stable_release_with_an_uploaded_compatible_dmg_is_offered() {
        let current = Version::new(0, 9, 0);
        let arm = "Tandas-Libre-0.10.0-macos-arm64.dmg";
        let update = matching_update(release("v0.10.0", arm, "uploaded"), &current, "arm64")
            .unwrap()
            .unwrap();
        assert_eq!(update.version, Version::new(0, 10, 0));
        assert_eq!(
            update.url,
            "https://github.com/fgrx/tandaslibre/releases/download/v0.10.0/Tandas-Libre-0.10.0-macos-arm64.dmg"
        );
        for (tag, filename, state, arch) in [
            ("v0.10.0", arm, "uploaded", "x86_64"),
            ("v0.10.0", arm, "starter", "arm64"),
            (
                "v0.9.0",
                "Tandas-Libre-0.9.0-macos-arm64.dmg",
                "uploaded",
                "arm64",
            ),
            (
                "v1.0.0-rc.1",
                "Tandas-Libre-1.0.0-rc.1-macos-arm64.dmg",
                "uploaded",
                "arm64",
            ),
        ] {
            assert!(
                matching_update(release(tag, filename, state), &current, arch)
                    .unwrap()
                    .is_none()
            );
        }
    }

    #[test]
    fn update_notice_stays_hidden_during_a_broadcast_and_can_be_dismissed() {
        let mut rt = rune::App::new(crate::ui::spec())
            .init(|| App::new(Err(std::io::Error::other("test catalog").into())))
            .headless_runtime((640.0, 480.0), rune::Env::default());
        rt.update(|app, _| {
            app.updates = Some(Updates {
                next_check: Instant::now() + CHECK_INTERVAL,
                check: Check::Complete,
                available: Some(Update {
                    version: Version::new(1, 0, 0),
                    url: format!("https://github.com/{REPOSITORY}/releases"),
                }),
                dismissed: None,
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
            .find(|element| element.text.as_deref() == Some("Version available: 1.0.0"))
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
