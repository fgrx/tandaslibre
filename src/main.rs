#[cfg(target_os = "macos")]
mod apple_music;
mod appearance;
mod appearance_ui;
mod audio;
mod audio_ui;
mod broadcast;
mod broadcast_ui;
mod ball;
mod monitoring;
mod catalog;
mod diagnostics;
mod equalizer;
#[cfg(target_os = "macos")]
mod fullscreen_macos;
mod i18n;
mod history;
mod karaoke;
mod library;
mod library_organize;
mod library_repair;
mod library_repair_ui;
#[cfg(any(target_os = "linux", test))]
mod linux_icon;
mod loading;
mod mixxx;
mod music_ui;
mod motion;
mod playlist_import;
mod playlists;
mod reference_data;
mod reference_ui;
mod restoration;
mod secondary_display;
mod tandas;
mod track_audio_ui;
mod track_color;
mod track_edit;
mod track_import;
mod traktor;
mod ui;
mod update;
mod video;
mod versions;

const APP_NAME: &str = "Tanda Libre";
const APP_LOGO: &[u8] = include_bytes!("../assets/tands-libre.png");

fn main() {
    diagnostics::install_panic_hook();
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--export-catalogue")) {
        if let Err(error) = catalog::distribution::export() {
            eprintln!("{error:#}");
            std::process::exit(1);
        }
        return;
    }
    diagnostics::info(
        "app",
        format_args!(
            "{APP_NAME} {} started on {}",
            env!("CARGO_PKG_VERSION"),
            std::env::consts::OS
        ),
    );
    let mut args = std::env::args_os().skip(1).peekable();
    let path = args
        .next_if(|arg| !arg.to_string_lossy().starts_with("--"))
        .map(std::path::PathBuf::from);
    #[cfg(target_os = "linux")]
    rune::set_app_id(linux_icon::desktop_id());
    let catalog = catalog::load(path);
    match &catalog {
        Ok(_) => diagnostics::info("catalog", "Catalog opened"),
        Err(error) => diagnostics::failure("catalog", "Catalog open failed", error.as_ref()),
    }
    let app = ui::App::new(catalog).with_libraries().with_support_reminder().with_updates();
    #[cfg(target_os = "macos")]
    let mut app = app;
    if rune::set_app_icon(APP_LOGO).is_err() {
        diagnostics::error("app", "Could not load the app icon");
    }
    let runtime = rune::App::new(ui::spec()).on_key_capture(ui::commands::capture);
    #[cfg(target_os = "macos")]
    let runtime = app.install_app_menu(runtime);
    runtime
        .color_scheme(app.color_scheme())
        .chrome(rune::Chrome {
            full_size_content: false,
            ..rune::Chrome::DEFAULT
        })
        .init(move || app)
        .args(args.map(|arg| arg.to_string_lossy().into_owned()))
        .run();
}
