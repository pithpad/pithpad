// No console window next to the app on Windows release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod ai;
mod commands;
mod writer;

use std::sync::Mutex;

use noteai_core::Store;
use tauri::Manager;

/// Shared app state: the one database connection, behind a mutex.
pub struct AppState {
    pub store: Mutex<Store>,
}

const WELCOME_BODY: &str = "\
NoteAI keeps every note in one SQLite file on this computer.

## Try it
- Write anything. It saves as you type.
- Add tags in the bar above, like #ideas or #work.
- Press Ctrl+K and search: words match as you type.
- Pin a note to keep it at the top.

Search also understands meaning: \"laptop speed\" finds a note about
a ThinkPad benchmark. The small model behind it runs on your CPU.
";

fn main() {
    // Before any thread starts: candle reads this once.
    noteai_ai::configure_threads();
    tauri::Builder::default()
        .setup(|app| {
            let dir = app.path().app_data_dir()?;
            std::fs::create_dir_all(&dir)?;
            let mut store = Store::open(dir.join("notes.db"))?;
            if store.count_notes()? == 0 {
                store.create_note("Welcome to NoteAI", WELCOME_BODY, &["start".to_string()])?;
            }
            app.manage(AppState {
                store: Mutex::new(store),
            });
            // After the store is managed: the AI worker reads it.
            app.manage(ai::Ai::start(app.handle().clone(), dir.join("models")));
            app.manage(writer::Writer::start(
                app.handle().clone(),
                dir.join("models"),
            ));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::list_notes,
            commands::get_note,
            commands::create_note,
            commands::update_note,
            commands::delete_note,
            commands::search_notes,
            commands::list_tags,
            commands::data_location,
            commands::related_notes,
            commands::ai_status,
            commands::ai_retry,
            commands::writer_status,
            commands::writer_download,
            commands::writer_run,
            commands::writer_stop,
        ])
        .run(tauri::generate_context!())
        .expect("NoteAI failed to start");
}
