mod audio;
mod audio_ui;
mod broadcast;
mod broadcast_ui;
mod catalog;
mod diagnostics;
mod equalizer;
#[cfg(target_os = "macos")]
mod fullscreen_macos;
mod i18n;
mod library;
mod mixxx;
mod music_ui;
mod playlist_import;
mod playlists;
mod reference_data;
mod reference_ui;
mod tandas;
mod track_audio_ui;
mod track_edit;
mod track_import;
mod ui;

fn main() {
    diagnostics::info(
        "app",
        format_args!(
            "TangoDB {} started on {}",
            env!("CARGO_PKG_VERSION"),
            std::env::consts::OS
        ),
    );
    let mut args = std::env::args_os().skip(1).peekable();
    let path = args
        .next_if(|arg| !arg.to_string_lossy().starts_with("--"))
        .map(std::path::PathBuf::from);
    let catalog = catalog::load(path);
    match &catalog {
        Ok(_) => diagnostics::info("catalog", "Catalog opened"),
        Err(error) => diagnostics::failure("catalog", "Catalog open failed", error.as_ref()),
    }
    let app = ui::App::new(catalog);
    rune::App::new(ui::spec())
        .color_scheme(app.color_scheme())
        .chrome(rune::Chrome {
            full_size_content: false,
            ..rune::Chrome::DEFAULT
        })
        .init(move || app)
        .args(args.map(|arg| arg.to_string_lossy().into_owned()))
        .run();
}
