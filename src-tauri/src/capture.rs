//! Quick capture: a small window that opens over any app, from a global
//! shortcut, the tray menu or `pithpad --capture`, and saves what you type
//! as a new note. With "keep running" on, closing the main window hides it
//! and Pithpad stays in the tray so the shortcut keeps working.

use std::sync::atomic::{AtomicBool, Ordering};

use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};

use crate::settings::SettingsStore;

/// The command-line flag that opens the capture window.
pub const ARG: &str = "--capture";
pub const WINDOW: &str = "capture";
const MAIN: &str = "main";
const TRAY: &str = "main";

/// Whether the tray icon is showing. Without it, closing the main window
/// quits as usual: there would be no way back to a hidden window.
static TRAY_ON: AtomicBool = AtomicBool::new(false);

pub fn wants_capture<I: IntoIterator<Item = S>, S: AsRef<str>>(args: I) -> bool {
    args.into_iter().any(|a| a.as_ref() == ARG)
}

/// Wayland doesn't let an app see keys pressed in other apps' windows, so
/// there the shortcut is set in the desktop's own settings instead.
pub fn is_wayland() -> bool {
    cfg!(target_os = "linux")
        && (std::env::var_os("WAYLAND_DISPLAY").is_some()
            || std::env::var("XDG_SESSION_TYPE").is_ok_and(|v| v == "wayland"))
}

/// The command to bind to a desktop shortcut: the AppImage's own path when
/// running from one, the installed command otherwise.
pub fn command_line() -> String {
    let exe = std::env::var_os("APPIMAGE")
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::current_exe().ok());
    let installed = std::path::Path::new("/usr/bin/pithpad");
    match exe {
        Some(p) if p != installed && !p.starts_with("/usr/bin") => {
            let s = p.display().to_string();
            if s.contains(' ') {
                format!("\"{s}\" {ARG}")
            } else {
                format!("{s} {ARG}")
            }
        }
        _ => format!("pithpad {ARG}"),
    }
}

/// Opens the capture window, making it the first time.
pub fn open(app: &AppHandle) {
    let window = match app.get_webview_window(WINDOW) {
        Some(w) => w,
        None => {
            let built =
                WebviewWindowBuilder::new(app, WINDOW, WebviewUrl::App("capture.html".into()))
                    .title("Quick capture")
                    .inner_size(560.0, 232.0)
                    .resizable(false)
                    .decorations(false)
                    .always_on_top(true)
                    .skip_taskbar(true)
                    .center()
                    .background_color(tauri::window::Color(0x18, 0x17, 0x16, 0xff))
                    .visible(false)
                    .build();
            match built {
                Ok(w) => w,
                Err(e) => {
                    eprintln!("pithpad: couldn't open the capture window: {e}");
                    return;
                }
            }
        }
    };
    if let Some(settings) = app.try_state::<SettingsStore>() {
        let zoom = crate::settings::clamp_zoom(settings.get().zoom);
        let _ = window.set_zoom(zoom);
    }
    let _ = window.center();
    let _ = window.show();
    let _ = window.unminimize();
    let _ = window.set_focus();
    let _ = window.emit("capture-open", ());
}

/// Hides the capture window. If it was all that was open (started with
/// `--capture`) and there is no tray to come back from, Pithpad quits.
pub fn close(app: &AppHandle) {
    if let Some(w) = app.get_webview_window(WINDOW) {
        let _ = w.hide();
    }
    let main_visible = app
        .get_webview_window(MAIN)
        .and_then(|w| w.is_visible().ok())
        .unwrap_or(false);
    if !main_visible && !TRAY_ON.load(Ordering::SeqCst) {
        app.exit(0);
    }
}

/// Brings the main window to the front.
pub fn show_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window(MAIN) {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

/// Whether closing the main window should hide it instead of quitting.
pub fn hide_on_close() -> bool {
    TRAY_ON.load(Ordering::SeqCst)
}

/// Registers `accelerator` as the global shortcut, replacing any other.
/// An empty string turns the shortcut off.
pub fn set_shortcut(app: &AppHandle, accelerator: &str) -> Result<(), String> {
    let gs = app.global_shortcut();
    let shortcut = if accelerator.is_empty() {
        None
    } else {
        Some(
            accelerator
                .parse::<Shortcut>()
                .map_err(|e| format!("{accelerator} isn't a shortcut Pithpad can use: {e}"))?,
        )
    };
    let _ = gs.unregister_all();
    if let Some(s) = shortcut {
        gs.register(s)
            .map_err(|e| format!("Couldn't use {accelerator}: another app may have it ({e})"))?;
    }
    Ok(())
}

/// The plugin, with its handler: any registered shortcut opens capture.
pub fn shortcut_plugin() -> tauri::plugin::TauriPlugin<tauri::Wry> {
    tauri_plugin_global_shortcut::Builder::new()
        .with_handler(|app, _shortcut, event| {
            if event.state() == ShortcutState::Pressed {
                open(app);
            }
        })
        .build()
}

/// Shows or removes the tray icon. Returns whether it is showing.
pub fn set_tray(app: &AppHandle, on: bool) -> bool {
    if !on {
        let _ = app.remove_tray_by_id(TRAY);
        TRAY_ON.store(false, Ordering::SeqCst);
        return false;
    }
    if app.tray_by_id(TRAY).is_some() {
        TRAY_ON.store(true, Ordering::SeqCst);
        return true;
    }
    // On Linux the tray needs the appindicator library, which panics when
    // it is missing. Then Pithpad simply runs without a tray.
    let app2 = app.clone();
    let built = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || build_tray(&app2)));
    let ok = matches!(built, Ok(Ok(())));
    if let Ok(Err(e)) = built {
        eprintln!("pithpad: no tray icon: {e}");
    } else if built.is_err() {
        eprintln!("pithpad: no tray icon: the system tray library is missing");
    }
    TRAY_ON.store(ok, Ordering::SeqCst);
    ok
}

fn build_tray(app: &AppHandle) -> tauri::Result<()> {
    let open_item = MenuItem::with_id(app, "open", "Open Pithpad", true, None::<&str>)?;
    let capture_item = MenuItem::with_id(app, "capture", "Quick capture", true, None::<&str>)?;
    let quit_item = MenuItem::with_id(app, "quit", "Quit Pithpad", true, None::<&str>)?;
    let menu = Menu::with_items(
        app,
        &[
            &open_item,
            &capture_item,
            &PredefinedMenuItem::separator(app)?,
            &quit_item,
        ],
    )?;
    let mut builder = TrayIconBuilder::with_id(TRAY)
        .tooltip("Pithpad")
        .menu(&menu)
        .show_menu_on_left_click(cfg!(target_os = "linux"))
        .on_menu_event(|app, event| match event.id().as_ref() {
            "open" => show_main(app),
            "capture" => open(app),
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let tauri::tray::TrayIconEvent::Click {
                button: tauri::tray::MouseButton::Left,
                button_state: tauri::tray::MouseButtonState::Up,
                ..
            } = event
            {
                show_main(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    builder.build(app)?;
    Ok(())
}

/// Tells the main window a note was captured, so its list updates.
pub fn announce(app: &AppHandle, id: i64) {
    let _ = app.emit_to(MAIN, "note-captured", id);
}

/// Opens a captured note in the main window.
pub fn open_note(app: &AppHandle, id: i64) {
    show_main(app);
    let _ = app.emit_to(MAIN, "open-note", id);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_flag_is_found_among_other_arguments() {
        assert!(wants_capture(["pithpad", "--capture"]));
        assert!(wants_capture([
            "/opt/Pithpad.AppImage",
            "--foo",
            "--capture"
        ]));
        assert!(!wants_capture(["pithpad"]));
        assert!(!wants_capture(["pithpad", "--captured"]));
    }

    #[test]
    fn default_shortcut_parses() {
        let s: Shortcut = crate::settings::Settings::default()
            .capture_shortcut
            .parse()
            .unwrap();
        assert!(s.matches(
            if cfg!(target_os = "macos") {
                tauri_plugin_global_shortcut::Modifiers::SUPER
            } else {
                tauri_plugin_global_shortcut::Modifiers::CONTROL
            } | tauri_plugin_global_shortcut::Modifiers::SHIFT,
            tauri_plugin_global_shortcut::Code::Space
        ));
    }
}
