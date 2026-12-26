//! RattleCraft: the desktop application.
//!
//! `app` holds the state. `shell` builds the window from it. `commands` runs what a person asks for. The engine in
//! `rust-engine` does all work on documents.

use rune::{App, AppSpec, ColorScheme, Ime};

mod app;
#[cfg(target_os = "android")]
mod android_files;
mod commands;
#[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
mod control;
mod dialogs;
mod display;
#[cfg(test)]
mod e2e;
mod geometry;
mod jobs;
mod keymap;
mod layers;
mod panels;
mod platform;
mod prefs;
mod preview;
mod render;
mod scenes;
mod shell;
mod tools;
mod transfer;
mod variant;
mod ui;
mod widgets;

use app::AppState;

fn init() -> AppState {
    let headless = rune::is_headless();
    let mut s = AppState::new(headless);
    if !headless {
        prefs::load(&mut s);
        display::apply(&mut s);
        // Files on the command line open as documents. The tools of the framework use other arguments.
        for a in std::env::args_os().skip(1).filter(|a| std::path::Path::new(a).is_file()) {
            s.open_file(a);
        }
    }
    s
}

/// Opens the files that the system gives to the running program, for example after a double click in the Finder of macOS.
/// Linux uses this function for `file://` addresses only. For paths, see `init`.
fn open_files(s: &mut AppState, files: &[std::path::PathBuf], _: &mut rune::Tx) {
    transfer::drop_files(s, files, transfer::Target::Tabs);
}

/// Starts the application. On the desktop the function returns when the last window closes. In a web page the browser
/// calls it when the page is ready.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen::prelude::wasm_bindgen(start))]
pub fn start() {
    rune::set_app_id(variant::APP_ID);
    platform::prepare();
    // The same desktop workspace on every platform. Android gives the app the whole
    // screen, so only the window floor differs there: a phone is smaller than the
    // desktop minimum, and the layout must fit the real surface instead.
    #[cfg(target_os = "android")]
    let (min_size, size) = (Some((320.0, 320.0)), (960.0, 540.0));
    #[cfg(not(target_os = "android"))]
    let (min_size, size) = (Some((1080.0, 680.0)), (1440.0, 900.0));
    let spec = AppSpec::<AppState> {
        min_size,
        on_key: Some(keymap::on_key),
        poll: Some(AppState::poll),
        scenes: scenes::all(),
        ..AppSpec::new(variant::APP_NAME, size, init, shell::view)
    };
    let app = App::new(spec).on_ime(|st: &mut AppState, ime: &Ime, _| tools::type_::ime(st, ime)).color_scheme(ColorScheme::Dark).on_quit_request(dialogs::close::on_quit_request).on_open_files(open_files);
    // Without a window, `rattlecraft-cli control` does the same work.
    #[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
    match control::options(std::env::args_os().skip(1)) {
        Some(Err(e)) => {
            eprintln!("RattleCraft: {e}");
            std::process::exit(2);
        }
        Some(Ok(io)) if !rune::is_headless() => control::connect(app.handle(), io),
        _ => {}
    }
    #[cfg(target_arch = "wasm32")]
    platform::connect(app.handle());
    app.run();
}

/// Native Android entry point. Rune's Kotlin host (`dev.rune.RuneActivity`) loads this
/// library and calls the exported `android_main`, which runs the same `start` as the
/// desktop program: same state, same shell, same engine. No WebView, no HTML.
#[cfg(target_os = "android")]
rune::android_main!(start);
