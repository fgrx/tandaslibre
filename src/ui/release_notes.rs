use super::*;
use semver::Version;
use std::sync::OnceLock;

const CURRENT: &str = env!("CARGO_PKG_VERSION");
const FILES: &[(&str, &str)] = include!(concat!(env!("OUT_DIR"), "/release-notes.rs"));

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Page {
    Current,
    History,
}

struct Release {
    version: Version,
    notes: HashMap<String, Vec<String>>,
}

fn releases() -> &'static [Release] {
    static RELEASES: OnceLock<Vec<Release>> = OnceLock::new();
    RELEASES.get_or_init(|| {
        let installed = Version::parse(CURRENT).unwrap();
        let mut releases: Vec<_> = FILES
            .iter()
            .filter_map(|(name, json)| {
                let version = Version::parse(name).ok()?;
                if version > installed {
                    return None;
                }
                Some(Release {
                    version,
                    notes: serde_json::from_str(json).ok()?,
                })
            })
            .collect();
        releases.sort_by(|a, b| b.version.cmp(&a.version));
        releases
    })
}

pub(super) fn has_current() -> bool {
    releases()
        .first()
        .is_some_and(|r| r.version.to_string() == CURRENT)
}

pub(super) fn title(lang: Language) -> &'static str {
    lang.tr("Release notes", "Notes de version", "Notas de la versión")
}

pub(super) fn open(app: &mut App) {
    app.about_open = false;
    app.release_notes = Some(if has_current() {
        Page::Current
    } else {
        Page::History
    });
}

fn notes(release: &Release, lang: Language, kit: &Kit) -> El {
    let lines = release
        .notes
        .get(lang.code())
        .or_else(|| release.notes.get("en"));
    col()
        .gap(14.0)
        .children(lines.into_iter().flatten().map(|line| {
            row()
                .w_full()
                .gap(10.0)
                .child(
                    text("•")
                        .font(kit.ty.body_medium)
                        .color(kit.c.text_accent)
                        .a11y_hidden(),
                )
                .child(
                    text(line.replace('`', ""))
                        .font(kit.ty.body)
                        .color(kit.c.text_base)
                        .grow(1.0)
                        .wrap(),
                )
        }))
        .into()
}

pub(super) fn dialog(app: &App, page: Page, layers: &mut Vec<El>) {
    let kit = &app.dialog_kit();
    let lang = app.language();
    let history = lang.tr(
        "Previous versions",
        "Versions précédentes",
        "Versiones anteriores",
    );
    let current = lang.tr("What’s new", "Nouveautés", "Novedades");
    let latest = page == Page::Current;
    let heading = if latest { current } else { history };
    let mut header = col().w_full().items_center().gap(6.0).pt(6.0);
    if latest {
        // Keep the 2× thumbnail ready for the first frame, before asynchronous images load.
        static LOGO: OnceLock<rune::Pixels> = OnceLock::new();
        let logo = LOGO.get_or_init(|| {
            rune::Pixels::from_rgba(
                128,
                128,
                include_bytes!("../../assets/tandas-libre-128.rgba").to_vec(),
            )
        });
        header = header.child(
            el().size(64.0, 64.0)
                .key("release-logo")
                .pixels_fit(logo, SurfaceFit::Fill)
                .a11y_hidden(),
        );
    }
    header = header.child(
        text(heading)
            .key("release-heading")
            .w_full()
            .align(Align::Center)
            .font(TextStyle::new(24.0, 650.0))
            .color(kit.c.text_base)
            .wrap(),
    );
    if latest {
        header = header.child(
            text(format!("{} {CURRENT}", crate::APP_NAME))
                .key("release-version")
                .w_full()
                .align(Align::Center)
                .font(kit.ty.body_medium)
                .color(kit.c.text_muted),
        );
    }
    let mut body = col().px(24.0).pb(18.0).gap(20.0).child(header);
    let list = col()
        .gap(24.0)
        .pr(10.0)
        .pb(4.0)
        .max_h(if latest { 206.0 } else { 310.0 })
        .scroll(ScrollSpec::default())
        .key(if latest {
            "current-notes"
        } else {
            "previous-notes"
        });
    body = body.child(if latest {
        list.child(notes(&releases()[0], lang, kit))
    } else {
        list.children(
            releases()
                .iter()
                .skip(usize::from(has_current()))
                .map(|release| {
                    col()
                        .gap(10.0)
                        .child(
                            text(format!(
                                "{} {}",
                                lang.tr("Version", "Version", "Versión"),
                                release.version
                            ))
                            .font(TextStyle::new(17.0, 650.0))
                            .color(kit.c.text_accent),
                        )
                        .child(notes(release, lang, kit))
                }),
        )
    });
    let mut actions = row().center_y().gap(8.0);
    if has_current() && releases().len() > 1 {
        actions = actions.child(
            Button::new(if latest { history } else { current })
                .variant(ButtonVariant::Ghost)
                .on_press(move |app: &mut App| {
                    app.release_notes = Some(if latest { Page::History } else { Page::Current });
                })
                .build(kit)
                .key("release-notes-toggle"),
        );
    }
    actions = actions.child(el().grow(1.0)).child(
        Button::new(lang.close())
            .on_press(close)
            .build(kit)
            .key("release-notes-close"),
    );
    Dialog::new("release-notes", heading)
        .header(false)
        .open(true)
        .width(536.0)
        .fit()
        .close_label(lang.close())
        .child(
            body.child(app.divider(kit, Divider::horizontal()))
                .child(actions),
        )
        .on_close(close)
        .build(kit, layers);
}

fn close(app: &mut App) {
    app.release_notes = None;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_notes_cover_all_languages() {
        assert!(has_current());
        for release in releases() {
            for lang in Language::ALL {
                assert!(!release.notes[lang.code()].is_empty());
            }
        }
    }

    #[test]
    fn upgraded_library_opens_notes_and_history_is_reachable() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("notes.sqlite");
        std::fs::write(&path, catalog::SHIPPED_DATABASE).unwrap();
        for lang in Language::ALL {
            let (catalog, mut settings) = catalog::open(&path).unwrap();
            settings.set_language(lang).unwrap();
            settings.upgraded = true;
            let mut rt = rune::App::new(spec())
                .init(move || App::new(Ok((catalog, settings))).with_support_reminder())
                .headless_runtime((640.0, 480.0), rune::Env::default());
            rt.frame(0.0);
            assert!(!rt.state.support.open);
            assert_eq!(rt.state.release_notes, Some(Page::Current));
            for key in ["release-logo", "release-heading", "release-version"] {
                let (x, _) = rt.find(key).unwrap();
                assert!((x - 320.0).abs() < 1.0, "{key}: {x}");
            }
            let click = |rt: &mut rune::Runtime<App>, key: &str| {
                let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
                assert!(y < 480.0, "{key}: {y}");
                rt.pointer_down(x, y);
                rt.pointer_up(x, y);
                rt.frame(0.3);
            };
            click(&mut rt, "release-notes-toggle");
            assert_eq!(rt.state.release_notes, Some(Page::History));
            click(&mut rt, "release-notes-close");
            assert_eq!(rt.state.release_notes, None);
            click(&mut rt, "about");
            click(&mut rt, "about-release-notes");
            assert_eq!(rt.state.release_notes, Some(Page::Current));
            rt.key(KeyEvent {
                key: Key::Escape,
                mods: Mods::default(),
            });
            rt.frame(0.3);
            assert_eq!(rt.state.release_notes, None);
            assert!(!rt.state.about_open);
            assert!(App::new(catalog::open(&path)).release_notes.is_none());
        }
    }
}
