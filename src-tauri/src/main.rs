// Prevents additional console window on Windows in release
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod config;
mod deepl;

use config::AppConfig;
use tauri::{
    menu::{MenuBuilder, MenuItemBuilder},
    tray::TrayIconBuilder,
    webview::WebviewWindowBuilder,
    AppHandle, Emitter, Listener, Manager,
};
use tauri_plugin_clipboard_manager::ClipboardExt;
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut};

fn show_tooltip(app: &AppHandle, translation: &str, auto_dismiss: u64) {
    // Get cursor position
    let position = match app.cursor_position() {
        Ok(pos) => pos,
        Err(e) => {
            eprintln!("Failed to get cursor position: {e}");
            return;
        }
    };

    let is_loading = translation == "__loading__";
    let payload = serde_json::json!({
        "loading": is_loading,
    });

    // Reuse existing tooltip window if still open
    if let Some(w) = app.get_webview_window("tooltip") {
        println!("[clip-translate] Reusing existing tooltip window");
        let _ = w.set_position(tauri::Position::Physical(tauri::PhysicalPosition {
            x: (position.x + 10.0) as i32,
            y: (position.y + 10.0) as i32,
        }));
        let _ = w.emit("show-translation", &payload);
        let _ = w.show();
        let _ = w.set_focus();
        return;
    }

    // Create new tooltip window
    let window = WebviewWindowBuilder::new(
        app,
        "tooltip",
        tauri::WebviewUrl::App("index.html".into()),
    )
    .title("Translation")
    .inner_size(350.0, 180.0)
    .position(position.x + 10.0, position.y + 10.0)
    .decorations(false)
    .always_on_top(true)
    .skip_taskbar(true)
    .resizable(false)
    .focused(true)
    .visible(false)
    .build();

    match window {
        Ok(w) => {
            let handle = w.clone();
            // Listen for the frontend signaling it's ready (use once to avoid repeated fires)
            let payload_clone = payload.clone();
            w.once("tooltip-ready", move |_| {
                println!("[clip-translate] Tooltip ready, sending translation");
                let _ = handle.emit("show-translation", &payload_clone);
                let _ = handle.show();
            });
        }
        Err(e) => eprintln!("Failed to create tooltip window: {e}"),
    }
}

fn emit_to_tooltip(app: &AppHandle, payload: &serde_json::Value) {
    if let Some(w) = app.get_webview_window("tooltip") {
        let _ = w.emit("show-translation", payload);
    }
}

fn handle_translate(app: AppHandle) {
    // Show loading state immediately at cursor position
    show_tooltip(&app, "__loading__", 0);

    let app_clone = app.clone();
    tauri::async_runtime::spawn(async move {
        let config: AppConfig = match app_clone.try_state::<AppConfig>() {
            Some(c) => c.inner().clone(),
            None => {
                eprintln!("Config not available");
                return;
            }
        };

        // Read clipboard
        let text = match app_clone.clipboard().read_text() {
            Ok(t) => t,
            Err(e) => {
                println!("[clip-translate] Failed to read clipboard (non-text content?): {e}");
                emit_to_tooltip(&app_clone, &serde_json::json!({
                    "text": "Clipboard does not contain text",
                    "auto_dismiss_seconds": config.auto_dismiss_seconds,
                    "error": true,
                }));
                return;
            }
        };

        let text = text.trim().to_string();
        if text.is_empty() {
            println!("[clip-translate] Clipboard is empty");
            emit_to_tooltip(&app_clone, &serde_json::json!({
                "text": "Clipboard is empty",
                "auto_dismiss_seconds": config.auto_dismiss_seconds,
                "error": true,
            }));
            return;
        }

        println!("[clip-translate] Clipboard text: {:?}", &text[..text.len().min(80)]);
        println!("[clip-translate] Translating to {}...", config.target_lang);

        // Translate
        match deepl::translate(&config.api_key, &text, &config.target_lang).await {
            Ok(translation) => {
                println!("[clip-translate] Translation received: {:?}", &translation[..translation.len().min(80)]);
                emit_to_tooltip(&app_clone, &serde_json::json!({
                    "text": translation,
                    "auto_dismiss_seconds": config.auto_dismiss_seconds,
                }));
            }
            Err(e) => {
                println!("[clip-translate] Translation failed: {e}");
                emit_to_tooltip(&app_clone, &serde_json::json!({
                    "text": format!("Error: {e}"),
                    "auto_dismiss_seconds": config.auto_dismiss_seconds,
                    "error": true,
                }));
            }
        }
    });
}

fn main() {
    let config = match config::load_config() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1);
        }
    };

    let hotkey_str = config.hotkey.clone();

    tauri::Builder::default()
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, shortcut, event| {
                    println!("[clip-translate] Shortcut event: {:?} state={:?}", shortcut, event.state());
                    if event.state() == tauri_plugin_global_shortcut::ShortcutState::Pressed {
                        let expected: Shortcut = app
                            .try_state::<AppConfig>()
                            .map(|c| c.hotkey.parse().unwrap())
                            .unwrap();
                        if shortcut == &expected {
                            println!("[clip-translate] Hotkey matched, starting translation...");
                            handle_translate(app.clone());
                        } else {
                            println!("[clip-translate] Shortcut mismatch: got {:?}, expected {:?}", shortcut, expected);
                        }
                    }
                })
                .build(),
        )
        .setup(move |app| {
            // Store config in app state
            app.manage(config.clone());

            // Register global shortcut
            let shortcut: Shortcut = hotkey_str
                .parse()
                .map_err(|e| format!("Invalid hotkey '{}': {e}", hotkey_str))?;
            app.global_shortcut().register(shortcut)?;
            println!("[clip-translate] Registered global shortcut: {hotkey_str}");

            // System tray
            let quit = MenuItemBuilder::with_id("quit", "Quit").build(app)?;
            let menu = MenuBuilder::new(app).items(&[&quit]).build()?;

            TrayIconBuilder::new()
                .icon(app.default_window_icon().unwrap().clone())
                .menu(&menu)
                .tooltip("Clip Translate")
                .on_menu_event(|app, event| {
                    if event.id().as_ref() == "quit" {
                        app.exit(0);
                    }
                })
                .build(app)?;

            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running clip-translate");
}
