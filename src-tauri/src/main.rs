// Prevents additional console window on Windows in release
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod config;
mod deepl;
mod history;

use config::AppConfig;
use history::TranslationEntry;
use log::{error, info, warn};
use rusqlite::Connection;
use std::sync::Mutex;
use tauri::{
    menu::{MenuBuilder, MenuItemBuilder},
    tray::TrayIconBuilder,
    webview::WebviewWindowBuilder,
    AppHandle, Emitter, Listener, Manager,
};
use tauri_plugin_clipboard_manager::ClipboardExt;
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut};

#[derive(Clone, Copy, PartialEq)]
enum ClipboardSource {
    Standard,
    Primary,
}

fn show_tooltip(app: &AppHandle, translation: &str, target_lang: Option<&str>) {
    info!("show_tooltip called with target_lang={:?}", target_lang);
    // Get cursor position
    let position = match app.cursor_position() {
        Ok(pos) => {
            info!("Cursor position: {:?}", pos);
            pos
        }
        Err(e) => {
            error!("Failed to get cursor position: {e}");
            return;
        }
    };

    let is_loading = translation == "__loading__";
    let mut payload = serde_json::json!({
        "loading": is_loading,
    });
    if let Some(tl) = target_lang {
        payload["target_lang"] = serde_json::Value::String(tl.to_string());
    }

    // Reuse existing tooltip window if still open
    if let Some(w) = app.get_webview_window("tooltip") {
        info!("Reusing existing tooltip window");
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
                info!("Tooltip ready, sending translation");
                let _ = handle.emit("show-translation", &payload_clone);
                let _ = handle.show();
            });
        }
        Err(e) => error!("Failed to create tooltip window: {e}"),
    }
}

fn emit_to_tooltip(app: &AppHandle, payload: &serde_json::Value) {
    if let Some(w) = app.get_webview_window("tooltip") {
        let _ = w.emit("show-translation", payload);
    }
}

fn read_primary_selection() -> Result<String, String> {
    let output = std::process::Command::new("xclip")
        .args(["-selection", "primary", "-o"])
        .output()
        .map_err(|e| format!("Failed to run xclip (is it installed?): {e}"))?;
    if !output.status.success() {
        return Err("xclip returned no content from linux selection".to_string());
    }
    String::from_utf8(output.stdout)
        .map_err(|e| format!("Primary selection is not valid UTF-8: {e}"))
}

fn handle_translate(app: AppHandle, source: ClipboardSource) {
    info!("handle_translate called");
    // Read target_lang from config early so we can show it in loading state
    let target_lang_for_loading = app
        .try_state::<Mutex<AppConfig>>()
        .map(|c| c.lock().unwrap().target_lang.clone());
    info!("target_lang_for_loading: {:?}", target_lang_for_loading);

    // Show loading state immediately at cursor position
    show_tooltip(&app, "__loading__", target_lang_for_loading.as_deref());
    info!("show_tooltip returned");

    let source_label = match source {
        ClipboardSource::Standard => "clipboard",
        ClipboardSource::Primary => "linux selection",
    };

    let app_clone = app.clone();
    tauri::async_runtime::spawn(async move {
        let config: AppConfig = match app_clone.try_state::<Mutex<AppConfig>>() {
            Some(c) => c.lock().unwrap().clone(),
            None => {
                error!("Config not available");
                return;
            }
        };

        if config.api_key.is_empty() {
            emit_to_tooltip(&app_clone, &serde_json::json!({
                "text": "API key not set — open Settings from the tray icon",
                "auto_dismiss_seconds": config.auto_dismiss_seconds,
                "error": true,
            }));
            return;
        }

        // Read text from the appropriate source
        let text = match source {
            ClipboardSource::Standard => {
                match app_clone.clipboard().read_text() {
                    Ok(t) => t,
                    Err(e) => {
                        warn!("Failed to read {source_label} (non-text content?): {e}");
                        emit_to_tooltip(&app_clone, &serde_json::json!({
                            "text": "Clipboard does not contain text",
                            "auto_dismiss_seconds": config.auto_dismiss_seconds,
                            "error": true,
                        }));
                        return;
                    }
                }
            }
            ClipboardSource::Primary => {
                match read_primary_selection() {
                    Ok(t) => t,
                    Err(e) => {
                        warn!("Failed to read {source_label}: {e}");
                        emit_to_tooltip(&app_clone, &serde_json::json!({
                            "text": format!("Failed to read selection: {e}"),
                            "auto_dismiss_seconds": config.auto_dismiss_seconds,
                            "error": true,
                        }));
                        return;
                    }
                }
            }
        };

        let text = text.trim().to_string();
        if text.is_empty() {
            info!("{source_label} is empty");
            emit_to_tooltip(&app_clone, &serde_json::json!({
                "text": format!("No text in {source_label}"),
                "auto_dismiss_seconds": config.auto_dismiss_seconds,
                "error": true,
            }));
            return;
        }

        info!("{source_label} text: {:?}", &text[..text.len().min(80)]);
        info!("Translating to {}...", config.target_lang);

        // Translate
        match deepl::translate(&config.api_key, &text, &config.target_lang).await {
            Ok(result) => {
                info!("Translation received: {:?}", &result.text[..result.text.len().min(80)]);
                emit_to_tooltip(&app_clone, &serde_json::json!({
                    "text": &result.text,
                    "auto_dismiss_seconds": config.auto_dismiss_seconds,
                    "detected_source_language": &result.detected_source_language,
                    "target_lang": &config.target_lang,
                }));

                // Save to history
                if let Some(db) = app_clone.try_state::<Mutex<Connection>>() {
                    let conn = db.lock().unwrap();
                    if let Err(e) = history::save_translation(
                        &conn,
                        &text,
                        &result.text,
                        &config.target_lang,
                        &result.detected_source_language,
                    ) {
                        error!("Failed to save translation to history: {e}");
                    } else {
                        // Notify history window if open
                        let _ = app_clone.emit("history-updated", ());
                    }
                }
            }
            Err(e) => {
                error!("Translation failed: {e}");
                emit_to_tooltip(&app_clone, &serde_json::json!({
                    "text": format!("Error: {e}"),
                    "auto_dismiss_seconds": config.auto_dismiss_seconds,
                    "error": true,
                }));
            }
        }
    });
}

#[tauri::command]
fn get_config(state: tauri::State<'_, Mutex<AppConfig>>) -> Result<AppConfig, String> {
    Ok(state.lock().unwrap().clone())
}

#[tauri::command]
fn get_history(db: tauri::State<'_, Mutex<Connection>>) -> Result<Vec<TranslationEntry>, String> {
    let conn = db.lock().unwrap();
    history::get_translations(&conn)
}

#[tauri::command]
fn clear_history(db: tauri::State<'_, Mutex<Connection>>) -> Result<(), String> {
    let conn = db.lock().unwrap();
    history::clear_translations(&conn)
}

#[tauri::command]
fn open_history(app: AppHandle) {
    if let Some(w) = app.get_webview_window("history") {
        let _ = w.set_focus();
        return;
    }
    let _ = WebviewWindowBuilder::new(
        &app,
        "history",
        tauri::WebviewUrl::App("history.html".into()),
    )
    .title("Translation History")
    .inner_size(560.0, 600.0)
    .resizable(true)
    .build();
}

#[tauri::command]
fn save_config_cmd(
    app: AppHandle,
    state: tauri::State<'_, Mutex<AppConfig>>,
    new_config: AppConfig,
) -> Result<(), String> {
    // Validate hotkey strings parse correctly before changing anything
    let new_shortcut: Shortcut = new_config
        .hotkey
        .parse()
        .map_err(|e| format!("Invalid hotkey '{}': {e}", new_config.hotkey))?;
    let new_linux_shortcut = match &new_config.hotkey_linux_selection {
        Some(s) if !s.is_empty() => Some(
            s.parse::<Shortcut>()
                .map_err(|e| format!("Invalid linux selection hotkey '{}': {e}", s))?,
        ),
        _ => None,
    };

    // Clone old config for rollback
    let old_config = state.lock().unwrap().clone();

    // Unregister all old shortcuts
    let gs = app.global_shortcut();
    let _ = gs.unregister_all();

    // Register new shortcuts
    if let Err(e) = gs.register(new_shortcut) {
        // Rollback: re-register old shortcuts
        let _ = gs.register(old_config.hotkey.parse::<Shortcut>().unwrap());
        if let Some(ref s) = old_config.hotkey_linux_selection {
            let _ = gs.register(s.parse::<Shortcut>().unwrap());
        }
        return Err(format!("Failed to register hotkey: {e}"));
    }
    if let Some(linux_shortcut) = new_linux_shortcut {
        if let Err(e) = gs.register(linux_shortcut) {
            // Rollback: unregister the new main shortcut, re-register old ones
            let _ = gs.unregister_all();
            let _ = gs.register(old_config.hotkey.parse::<Shortcut>().unwrap());
            if let Some(ref s) = old_config.hotkey_linux_selection {
                let _ = gs.register(s.parse::<Shortcut>().unwrap());
            }
            return Err(format!("Failed to register linux selection hotkey: {e}"));
        }
    }

    // Update state and persist
    *state.lock().unwrap() = new_config.clone();
    config::save_config(&new_config)?;

    info!("Config saved and shortcuts re-registered");
    Ok(())
}

fn main() {
    let config = match config::load_config() {
        Ok(c) => c,
        Err(_e) => {
            // Config error logged to stderr here (log plugin not yet initialized)
            eprintln!("[twomatch] {_e}");
            // Return a default config so the app can still boot and show settings
            AppConfig {
                api_key: String::new(),
                target_lang: "EN".to_string(),
                hotkey: "Alt+Shift+Y".to_string(),
                hotkey_linux_selection: None,
                auto_dismiss_seconds: 5,
            }
        }
    };
    let needs_api_key = config.api_key.is_empty();

    let hotkey_str = config.hotkey.clone();
    let hotkey_linux_selection_str = config.hotkey_linux_selection.clone();

    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![get_config, save_config_cmd, get_history, clear_history, open_history])
        .plugin(
            tauri_plugin_log::Builder::new()
                .targets([
                    tauri_plugin_log::Target::new(tauri_plugin_log::TargetKind::Stdout),
                    tauri_plugin_log::Target::new(tauri_plugin_log::TargetKind::Folder {
                        path: std::env::temp_dir(),
                        file_name: Some("twomatch".into()),
                    }),
                ])
                .rotation_strategy(tauri_plugin_log::RotationStrategy::KeepOne)
                .max_file_size(100_000) // ~100KB
                .level(log::LevelFilter::Info)
                .level_for("hyper", log::LevelFilter::Warn)
                .level_for("reqwest", log::LevelFilter::Warn)
                .build(),
        )
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, shortcut, event| {
                    info!("Shortcut event: {:?} state={:?}", shortcut, event.state());
                    if event.state() == tauri_plugin_global_shortcut::ShortcutState::Pressed {
                        let config_state = app.try_state::<Mutex<AppConfig>>().unwrap();
                        let config = config_state.lock().unwrap();
                        let clipboard_shortcut: Shortcut = config.hotkey.parse().unwrap();
                        if shortcut == &clipboard_shortcut {
                            info!("Clipboard hotkey matched");
                            handle_translate(app.clone(), ClipboardSource::Standard);
                            return;
                        }
                        if let Some(ref linux_sel_str) = config.hotkey_linux_selection {
                            if let Ok(linux_sel_shortcut) = linux_sel_str.parse::<Shortcut>() {
                                if shortcut == &linux_sel_shortcut {
                                    info!("Linux selection hotkey matched");
                                    handle_translate(app.clone(), ClipboardSource::Primary);
                                    return;
                                }
                            }
                        }
                        warn!("Unknown shortcut: {:?}", shortcut);
                    }
                })
                .build(),
        )
        .setup(move |app| {
            // Store config in app state (Mutex for runtime mutability)
            app.manage(Mutex::new(config.clone()));

            // Initialize history database
            match history::init_db() {
                Ok(conn) => {
                    app.manage(Mutex::new(conn));
                    info!("History database initialized");
                }
                Err(e) => {
                    error!("Failed to initialize history database: {e}");
                }
            }

            // Register clipboard hotkey
            let shortcut: Shortcut = hotkey_str
                .parse()
                .map_err(|e| format!("Invalid hotkey '{}': {e}", hotkey_str))?;
            app.global_shortcut().register(shortcut)?;
            info!("Registered clipboard hotkey: {hotkey_str}");

            // Register linux selection hotkey (Linux only, optional)
            if let Some(ref linux_sel_str) = hotkey_linux_selection_str {
                let linux_sel_shortcut: Shortcut = linux_sel_str
                    .parse()
                    .map_err(|e| format!("Invalid hotkey_linux_selection '{}': {e}", linux_sel_str))?;
                app.global_shortcut().register(linux_sel_shortcut)?;
                info!("Registered linux selection hotkey: {linux_sel_str}");
            }

            // System tray
            let history_item = MenuItemBuilder::with_id("history", "History").build(app)?;
            let settings = MenuItemBuilder::with_id("settings", "Settings").build(app)?;
            let quit = MenuItemBuilder::with_id("quit", "Quit").build(app)?;
            let menu = MenuBuilder::new(app).items(&[&history_item, &settings, &quit]).build()?;

            TrayIconBuilder::new()
                .icon(app.default_window_icon().unwrap().clone())
                .menu(&menu)
                .tooltip("twomatch")
                .on_menu_event(|app, event| match event.id().as_ref() {
                    "history" => {
                        if let Some(w) = app.get_webview_window("history") {
                            let _ = w.set_focus();
                            return;
                        }
                        let _ = WebviewWindowBuilder::new(
                            app,
                            "history",
                            tauri::WebviewUrl::App("history.html".into()),
                        )
                        .title("Translation History")
                        .inner_size(560.0, 600.0)
                        .resizable(true)
                        .build();
                    }
                    "settings" => {
                        if let Some(w) = app.get_webview_window("settings") {
                            let _ = w.set_focus();
                            return;
                        }
                        let _ = WebviewWindowBuilder::new(
                            app,
                            "settings",
                            tauri::WebviewUrl::App("settings.html".into()),
                        )
                        .title("twomatch Settings")
                        .inner_size(480.0, 520.0)
                        .resizable(true)
                        .build();
                    }
                    "quit" => {
                        app.exit(0);
                    }
                    _ => {}
                })
                .build(app)?;

            // If API key is missing, open settings window so user can enter it
            if needs_api_key {
                let _ = WebviewWindowBuilder::new(
                    app.handle(),
                    "settings",
                    tauri::WebviewUrl::App("settings.html".into()),
                )
                .title("twomatch Settings")
                .inner_size(480.0, 520.0)
                .resizable(true)
                .build();
            }

            Ok(())
        })
        .run(tauri::generate_context!())
        .unwrap_or_else(|e| show_fatal_error(&format!("twomatch failed to start:\n\n{e}")));
}

fn show_fatal_error(message: &str) {
    error!("{message}");

    #[cfg(target_os = "windows")]
    {
        use std::ffi::OsStr;
        use std::os::windows::ffi::OsStrExt;
        use std::ptr;

        extern "system" {
            fn MessageBoxW(
                hwnd: *mut std::ffi::c_void,
                text: *const u16,
                caption: *const u16,
                utype: u32,
            ) -> i32;
        }

        let title: Vec<u16> = OsStr::new("twomatch").encode_wide().chain(Some(0)).collect();
        let body: Vec<u16> = OsStr::new(message).encode_wide().chain(Some(0)).collect();
        unsafe {
            MessageBoxW(ptr::null_mut(), body.as_ptr(), title.as_ptr(), 0x10);
        }
    }
}
