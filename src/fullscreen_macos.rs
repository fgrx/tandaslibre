use objc2::MainThreadMarker;
use objc2_app_kit::{NSApplication, NSApplicationPresentationOptions, NSWindowStyleMask};
use objc2_foundation::NSRect;

pub(crate) struct WindowedState {
    window_number: isize,
    frame: NSRect,
    style: NSWindowStyleMask,
    movable: bool,
    presentation: NSApplicationPresentationOptions,
}

pub(crate) fn toggle(windowed: &mut Option<WindowedState>) {
    let Some(main_thread) = MainThreadMarker::new() else {
        return;
    };
    let app = NSApplication::sharedApplication(main_thread);
    if let Some(state) = windowed.take() {
        app.setPresentationOptions(state.presentation);
        if let Some(window) = app.windowWithWindowNumber(state.window_number) {
            window.setStyleMask(state.style);
            window.setMovable(state.movable);
            window.setFrame_display(state.frame, true);
        }
        return;
    }

    let Some(window) = app.keyWindow() else {
        return;
    };
    let Some(screen) = window.screen() else {
        return;
    };
    let style = window.styleMask();
    if style.contains(NSWindowStyleMask::FullScreen) {
        return;
    }
    *windowed = Some(WindowedState {
        window_number: window.windowNumber(),
        frame: window.frame(),
        style,
        movable: window.isMovable(),
        presentation: app.presentationOptions(),
    });

    // A borderless window on the current desktop lets macOS keep both bars hidden.
    app.setPresentationOptions(
        NSApplicationPresentationOptions::HideDock | NSApplicationPresentationOptions::HideMenuBar,
    );
    window.setStyleMask(
        style
            - (NSWindowStyleMask::Titled
                | NSWindowStyleMask::Resizable
                | NSWindowStyleMask::Miniaturizable),
    );
    window.setMovable(false);
    window.setFrame_display(screen.frame(), true);
}
