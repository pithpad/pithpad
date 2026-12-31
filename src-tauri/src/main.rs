// No console window next to the app on Windows release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod ai;
mod capture;
mod commands;
mod dictation;
mod downloads;
mod idle;
mod images;
mod settings;
mod writer;

use std::sync::Mutex;

use pithpad_core::Store;
use tauri::Manager;

/// Shared app state: the one database connection, behind a mutex.
pub struct AppState {
    pub store: Mutex<Store>,
}

const WELCOME_BODY: &str = "\
Pithpad keeps every note in one SQLite file on this computer.

## Try it
- Write anything. It saves as you type.
- Add tags in the bar above, like #ideas or #work.
- Press Ctrl+K and search: words match as you type.
- Pin a note to keep it at the top.

Search also understands meaning: \"laptop speed\" finds a note about
a ThinkPad benchmark. The small model behind it runs on your CPU.

Open Ask to ask a question about your notes, and Settings to pick
models. Nothing you write leaves this computer.
";

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or_default()
}

fn main() {
    settings::move_old_data();
    // Before any thread starts: candle reads this once, so a changed thread
    // count applies at the next start.
    let saved = settings::data_dir().map(|d| settings::read(&d.join("settings.json")));
    pithpad_ai::configure_threads(saved.and_then(|s| s.threads));
    let start_with_capture = capture::wants_capture(std::env::args());
    tauri::Builder::default()
        // First: a second launch hands its arguments to this one and exits.
        .plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
            if capture::wants_capture(&args) {
                capture::open(app);
            } else {
                capture::show_main(app);
            }
        }))
        .plugin(capture::shortcut_plugin())
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                // Never leave the microphone on behind a hidden window.
                if let Some(d) = window.try_state::<std::sync::Arc<dictation::Dictation>>() {
                    d.stop(None);
                }
                match window.label() {
                    // The capture window is kept, hidden, for next time.
                    capture::WINDOW => {
                        api.prevent_close();
                        capture::close(window.app_handle());
                    }
                    "main" if capture::hide_on_close() => {
                        api.prevent_close();
                        let _ = window.hide();
                    }
                    _ => {}
                }
            }
        })
        .register_uri_scheme_protocol(images::SCHEME, |ctx, request| {
            match ctx.app_handle().path().app_data_dir() {
                Ok(dir) => images::serve(&dir, &request),
                Err(_) => tauri::http::Response::builder()
                    .status(500)
                    .body(std::borrow::Cow::Borrowed(&[][..]))
                    .unwrap(),
            }
        })
        .setup(move |app| {
            let dir = app.path().app_data_dir()?;
            std::fs::create_dir_all(&dir)?;
            let mut store = Store::open(dir.join("notes.db"))?;
            // Notes past their days in the trash go for good.
            store.purge_trash(now_ms())?;
            // Images no note or saved version names any more go too.
            // Skipped if the notes can't be read: never delete on a guess.
            if let Ok(used) = store.referenced_images() {
                images::remove_unused(&dir, &used);
            }
            if store.count_notes()? == 0 && store.count_trash()? == 0 {
                store.create_note("Welcome to Pithpad", WELCOME_BODY, &["start".to_string()])?;
            }
            app.manage(AppState {
                store: Mutex::new(store),
            });
            let settings = settings::SettingsStore::open(&dir);
            let zoom = settings::clamp_zoom(settings.get().zoom);
            if zoom != 1.0 {
                if let Some(window) = app.get_webview_window("main") {
                    let _ = window.set_zoom(zoom);
                }
            }
            let saved = settings.get();
            app.manage(settings);
            capture::set_tray(app.handle(), saved.keep_running);
            if let Err(e) = capture::set_shortcut(app.handle(), &saved.capture_shortcut) {
                eprintln!("pithpad: quick capture shortcut: {e}");
            }
            // The main window starts hidden (tauri.conf.json) so that
            // `pithpad --capture` shows only the capture window.
            if start_with_capture {
                capture::open(app.handle());
            } else {
                capture::show_main(app.handle());
            }
            // After the store and settings are managed: the workers read them.
            let models = dir.join("models");
            app.manage(ai::Ai::start(app.handle().clone(), models.clone()));
            app.manage(writer::Writer::start(app.handle().clone(), models.clone()));
            app.manage(dictation::Dictation::new(
                app.handle().clone(),
                models.clone(),
            ));
            app.manage(downloads::Downloads::start(app.handle().clone(), models));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::list_notes,
            commands::get_note,
            commands::create_note,
            commands::update_note,
            commands::delete_note,
            commands::list_trash,
            commands::restore_note,
            commands::delete_forever,
            commands::empty_trash,
            commands::list_versions,
            commands::get_version,
            commands::save_version,
            commands::restore_version,
            commands::search_notes,
            commands::list_tags,
            commands::capture_save,
            commands::capture_close,
            commands::capture_open_note,
            commands::capture_info,
            commands::save_image,
            commands::related_notes,
            commands::ai_status,
            commands::ai_retry,
            commands::writer_status,
            commands::ask_notes,
            commands::settings_overview,
            commands::settings_update,
            commands::dictation_status,
            commands::dictation_start,
            commands::dictation_stop,
            commands::model_download,
            commands::model_cancel,
            commands::reindex_notes,
            commands::delete_models,
            commands::open_folder,
            commands::open_link,
            commands::set_zoom,
            commands::zoom_level,
            commands::writer_run,
            commands::writer_rewrite,
            commands::writer_stop,
        ])
        .run(tauri::generate_context!())
        .expect("Pithpad failed to start");
}
