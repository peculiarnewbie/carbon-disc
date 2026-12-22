//! The window, built on Rune. [`App`] holds the state; `view` draws it; `actions` and
//! `events` change it. Background work (probing, previews, encodes) happens on the queue
//! coordinator's threads and arrives in `poll`; file system checks run on Rune's worker pool.

use std::{
    path::PathBuf,
    sync::{Arc, OnceLock},
};

use rune::{Key, KeyEvent, Tx};

use crate::{
    MediaEngine,
    engine::ffmpeg::FfmpegEngine,
    persistence::Store,
    queue::{Command, Coordinator},
};

mod actions;
mod events;
mod format;
mod handbrake;
mod notice;
mod preview;
mod scenes;
mod state;
#[cfg(test)]
mod tests;
mod view;

pub use state::App;

/// Opens the window and runs until it closes. `rune_args` are Rune's own flags.
pub fn run(initial_path: Option<PathBuf>, rune_args: Vec<String>) {
    // Rune's flags render headless (`--snap`, `--tree`, `--script`…): those runs read and
    // write no saved data unless `$CARBON_DISC_DATA_DIR` asks for some.
    let store = if rune_args.is_empty() || std::env::var_os("CARBON_DISC_DATA_DIR").is_some() {
        Store::default_location().unwrap_or_else(|error| {
            eprintln!("carbon-disc: nothing will be saved: {error}");
            Store::ephemeral()
        })
    } else {
        Store::ephemeral()
    };
    // The brake-disc logo in title bars, the taskbar and window switchers (X11, KWin,
    // Windows, macOS; other Wayland compositors take it from the desktop entry). Before
    // `run`, so the window opens with it.
    if let Err(error) = rune::set_app_icon(include_bytes!("../../assets/logo-256.png").as_slice()) {
        eprintln!("carbon-disc: no window icon: {error}");
    }
    app(Arc::new(FfmpegEngine::default()), store, initial_path)
        .args(rune_args)
        .run();
}

/// The app around any engine and store, so tests can run it headless on a fake engine.
pub fn app(
    engine: Arc<dyn MediaEngine>,
    store: Store,
    initial_path: Option<PathBuf>,
) -> rune::App<App> {
    let spec = rune::AppSpec {
        min_size: Some((960.0, 600.0)),
        setup: Some(App::setup),
        poll: Some(App::poll),
        on_key: Some(on_key),
        scenes: scenes::SCENES,
        ..rune::AppSpec::new(
            "Carbon Disc",
            (1360.0, 900.0),
            || unreachable!("App::init supplies the state"),
            view::view,
        )
    };
    rune::App::new(spec)
        .app_id("carbon-disc")
        .on_key_capture(capture_key)
        .on_close_request(App::close_request)
        .on_close(App::closed)
        .init(move || {
            let waker = Arc::new(OnceLock::new());
            let coordinator = Coordinator::spawn_with_notify(
                engine,
                store.clone(),
                events::notifier(waker.clone()),
            );
            if let Some(path) = initial_path {
                coordinator.send(Command::Probe(path));
            }
            App::new(coordinator, store, waker)
        })
}

/// Window-wide shortcuts that work wherever focus is.
fn capture_key(app: &mut App, event: &KeyEvent, tx: &mut Tx) -> bool {
    if event.is_command('o') {
        app.open_dialog(tx);
        return true;
    }
    false
}

/// Keys no focused control took: step the playhead and mark the clip's ends.
fn on_key(app: &mut App, event: &KeyEvent, tx: &mut Tx) -> bool {
    if app.source.is_none() || tx.text_focused() {
        return false;
    }
    if let Some(delta) = view::arrow_step(event) {
        let at = app.playhead() + delta;
        app.seek(at, false, tx);
        return true;
    }
    let plain = !(event.mods.cmd || event.mods.ctrl || event.mods.alt || event.mods.logo);
    match &event.key {
        Key::Text(text) if plain && text.eq_ignore_ascii_case("i") => app.mark_in(),
        Key::Text(text) if plain && text.eq_ignore_ascii_case("o") => app.mark_out(),
        _ => return false,
    }
    true
}
