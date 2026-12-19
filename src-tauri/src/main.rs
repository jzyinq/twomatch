// Prevents additional console window on Windows in release
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod config;
mod deepl;
mod history;
mod manual_translate;
#[cfg(target_os = "linux")]
mod paddle_ocr;
mod screen_translate;

use config::AppConfig;
use history::TranslationEntry;
use log::{error, info, warn};
use manual_translate::{
    normalize_source_text, validate_target_lang, ManualTranslateRequest, ManualTranslateResponse,
    SaveManualTranslationRequest,
};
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

fn validate_manual_translate_hotkey(hotkey: &str) -> Result<(), String> {
    hotkey
        .parse::<Shortcut>()
        .map(|_| ())
        .map_err(|e| format!("Invalid manual translation hotkey '{}': {e}", hotkey))
}

fn show_tooltip(app: &AppHandle, translation: &str, target_lang: Option<&str>) {
    // Get cursor position
    let position = match app.cursor_position() {
        Ok(pos) => pos,
        Err(e) => {
            error!("Failed to get cursor position: {e}");
            return;
        }
    };

    // cursor_position() is in physical pixels; keep the window position physical too
    // so the tooltip lands next to the cursor on scaled (HiDPI) displays.
    let tooltip_position = tauri::Position::Physical(tauri::PhysicalPosition {
        x: (position.x + 10.0) as i32,
        y: (position.y + 10.0) as i32,
    });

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
        let _ = w.set_position(tooltip_position);
        let _ = w.emit("show-translation", &payload);
        let _ = w.show();
        let _ = w.set_focus();
        return;
    }

    // Create new tooltip window
    let window =
        WebviewWindowBuilder::new(app, "tooltip", tauri::WebviewUrl::App("index.html".into()))
            .title("Translation")
            .inner_size(350.0, 180.0)
            .decorations(false)
            .always_on_top(true)
            .skip_taskbar(true)
            .resizable(false)
            .focused(true)
            .visible(false)
            .build();

    match window {
        Ok(w) => {
            let _ = w.set_position(tooltip_position);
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

/// First 80 characters of `text` for logging. Slicing by bytes would panic
/// mid-character on non-ASCII text (Polish, Cyrillic, CJK).
fn log_preview(text: &str) -> &str {
    text.char_indices()
        .nth(80)
        .map_or(text, |(end, _)| &text[..end])
}

fn handle_translate(app: AppHandle, source: ClipboardSource) {
    // Read target_lang from config early so we can show it in loading state
    let target_lang_for_loading = app
        .try_state::<Mutex<AppConfig>>()
        .map(|c| c.lock().unwrap().target_lang.clone());

    // Show loading state immediately at cursor position
    show_tooltip(&app, "__loading__", target_lang_for_loading.as_deref());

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
            emit_to_tooltip(
                &app_clone,
                &serde_json::json!({
                    "text": "API key not set — open Settings from the tray icon",
                    "auto_dismiss_seconds": config.auto_dismiss_seconds,
                    "error": true,
                }),
            );
            return;
        }

        // Read text from the appropriate source
        let text = match source {
            ClipboardSource::Standard => match app_clone.clipboard().read_text() {
                Ok(t) => t,
                Err(e) => {
                    warn!("Failed to read {source_label} (non-text content?): {e}");
                    emit_to_tooltip(
                        &app_clone,
                        &serde_json::json!({
                            "text": "Clipboard does not contain text",
                            "auto_dismiss_seconds": config.auto_dismiss_seconds,
                            "error": true,
                        }),
                    );
                    return;
                }
            },
            ClipboardSource::Primary => match read_primary_selection() {
                Ok(t) => t,
                Err(e) => {
                    warn!("Failed to read {source_label}: {e}");
                    emit_to_tooltip(
                        &app_clone,
                        &serde_json::json!({
                            "text": format!("Failed to read selection: {e}"),
                            "auto_dismiss_seconds": config.auto_dismiss_seconds,
                            "error": true,
                        }),
                    );
                    return;
                }
            },
        };

        let text = text.trim().to_string();
        if text.is_empty() {
            info!("{source_label} is empty");
            emit_to_tooltip(
                &app_clone,
                &serde_json::json!({
                    "text": format!("No text in {source_label}"),
                    "auto_dismiss_seconds": config.auto_dismiss_seconds,
                    "error": true,
                }),
            );
            return;
        }

        info!("{source_label} text: {:?}", log_preview(&text));
        info!("Translating to {}...", config.target_lang);

        // Translate
        match deepl::translate(&config.api_key, &text, &config.target_lang).await {
            Ok(result) => {
                info!("Translation received: {:?}", log_preview(&result.text));
                emit_to_tooltip(
                    &app_clone,
                    &serde_json::json!({
                        "text": &result.text,
                        "auto_dismiss_seconds": config.auto_dismiss_seconds,
                        "detected_source_language": &result.detected_source_language,
                        "target_lang": &config.target_lang,
                    }),
                );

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
                emit_to_tooltip(
                    &app_clone,
                    &serde_json::json!({
                        "text": format!("Error: {e}"),
                        "auto_dismiss_seconds": config.auto_dismiss_seconds,
                        "error": true,
                    }),
                );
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

fn open_composer_window(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("composer") {
        let _ = w.show();
        let _ = w.set_focus();
        return;
    }

    if let Ok(window) = WebviewWindowBuilder::new(
        app,
        "composer",
        tauri::WebviewUrl::App("composer.html".into()),
    )
    .title("Manual Translation")
    .inner_size(960.0, 620.0)
    .resizable(true)
    .build()
    {
        let window_to_hide = window.clone();
        window.on_window_event(move |event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window_to_hide.hide();
            }
        });
        let _ = window.set_focus();
    }
}

#[tauri::command]
async fn translate_manual_text(
    state: tauri::State<'_, Mutex<AppConfig>>,
    request: ManualTranslateRequest,
) -> Result<ManualTranslateResponse, String> {
    let source_text =
        normalize_source_text(&request.text).ok_or_else(|| "Source text is empty".to_string())?;
    let target_lang = validate_target_lang(&request.target_lang)?;

    let api_key = {
        let config = state.lock().unwrap();
        if config.api_key.is_empty() {
            return Err("API key not set — open Settings from the tray icon".to_string());
        }
        config.api_key.clone()
    };

    let result = deepl::translate(&api_key, &source_text, &target_lang).await?;

    Ok(ManualTranslateResponse {
        text: result.text,
        detected_source_language: result.detected_source_language,
    })
}

#[tauri::command]
fn save_manual_translation(
    app: AppHandle,
    db: tauri::State<'_, Mutex<Connection>>,
    request: SaveManualTranslationRequest,
) -> Result<(), String> {
    let conn = db.lock().unwrap();
    history::save_translation(
        &conn,
        &request.source_text,
        &request.translated_text,
        &request.target_lang,
        &request.detected_source_language,
    )
    .map_err(|e| {
        error!("Failed to save manual translation to history: {e}");
        format!("Failed to save manual translation to history: {e}")
    })?;

    let _ = app.emit("history-updated", ());
    Ok(())
}

fn register_screen_shortcut(app: &AppHandle, config: &AppConfig) {
    match config.hotkey_screen_translate.parse::<Shortcut>() {
        Ok(shortcut) => match app.global_shortcut().register(shortcut) {
            Ok(()) => info!(
                "Registered screen translation hotkey: {}",
                config.hotkey_screen_translate
            ),
            Err(e) => warn!("Failed to register screen translation hotkey: {e}"),
        },
        Err(e) => warn!(
            "Invalid hotkey_screen_translate '{}': {e}",
            config.hotkey_screen_translate
        ),
    }
}

/// Run the screen capture and overlay creation on a background thread. Building
/// a WebView2 window on the main thread (e.g. inside the global-shortcut
/// callback) deadlocks on Windows: `build()` waits for the event loop that the
/// caller is blocking. From another thread Tauri dispatches it safely.
fn start_screen_translate(app: &AppHandle, delay: std::time::Duration) {
    use std::sync::atomic::{AtomicBool, Ordering};
    // Off the main thread, repeated hotkey presses no longer serialize; skip
    // them while a capture is in flight instead of capturing twice.
    static STARTING: AtomicBool = AtomicBool::new(false);
    if STARTING.swap(true, Ordering::SeqCst) {
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(delay);
        screen_translate::start_selection(&app);
        STARTING.store(false, Ordering::SeqCst);
    });
}

fn start_screen_translate_from_tray(app: &AppHandle) {
    // Let the tray menu fade out so it isn't part of the screen capture.
    start_screen_translate(app, std::time::Duration::from_millis(250));
}

#[tauri::command]
fn save_config_cmd(
    app: AppHandle,
    state: tauri::State<'_, Mutex<AppConfig>>,
    new_config: AppConfig,
) -> Result<(), String> {
    let mut new_config = new_config;
    new_config.hotkey_manual_translate =
        config::normalize_hotkey_manual_translate(&new_config.hotkey_manual_translate);

    // Validate hotkey strings parse correctly before changing anything
    let new_shortcut: Shortcut = new_config
        .hotkey
        .parse()
        .map_err(|e| format!("Invalid hotkey '{}': {e}", new_config.hotkey))?;
    validate_manual_translate_hotkey(&new_config.hotkey_manual_translate)?;
    let new_manual_shortcut: Shortcut =
        new_config.hotkey_manual_translate.parse().map_err(|e| {
            format!(
                "Invalid manual translation hotkey '{}': {e}",
                new_config.hotkey_manual_translate
            )
        })?;
    let new_linux_shortcut = match &new_config.hotkey_linux_selection {
        Some(s) if !s.is_empty() => Some(
            s.parse::<Shortcut>()
                .map_err(|e| format!("Invalid linux selection hotkey '{}': {e}", s))?,
        ),
        _ => None,
    };
    let new_screen_shortcut: Shortcut =
        new_config.hotkey_screen_translate.parse().map_err(|e| {
            format!(
                "Invalid screen translation hotkey '{}': {e}",
                new_config.hotkey_screen_translate
            )
        })?;

    // Clone old config for rollback
    let old_config = state.lock().unwrap().clone();

    // Unregister all old shortcuts
    let gs = app.global_shortcut();
    let _ = gs.unregister_all();

    // Register new shortcuts
    if let Err(e) = gs.register(new_shortcut) {
        // Rollback: re-register old shortcuts
        let _ = gs.register(old_config.hotkey.parse::<Shortcut>().unwrap());
        let _ = gs.register(
            old_config
                .hotkey_manual_translate
                .parse::<Shortcut>()
                .unwrap(),
        );
        if let Some(ref s) = old_config.hotkey_linux_selection {
            let _ = gs.register(s.parse::<Shortcut>().unwrap());
        }
        register_screen_shortcut(&app, &old_config);
        return Err(format!("Failed to register hotkey: {e}"));
    }
    // Screen translation is a prototype: a conflicting hotkey shouldn't block saving.
    if let Err(e) = gs.register(new_screen_shortcut) {
        warn!("Failed to register screen translation hotkey: {e}");
    }
    if let Err(e) = gs.register(new_manual_shortcut) {
        // Rollback: unregister the new main shortcut, re-register old ones
        let _ = gs.unregister_all();
        let _ = gs.register(old_config.hotkey.parse::<Shortcut>().unwrap());
        let _ = gs.register(
            old_config
                .hotkey_manual_translate
                .parse::<Shortcut>()
                .unwrap(),
        );
        if let Some(ref s) = old_config.hotkey_linux_selection {
            let _ = gs.register(s.parse::<Shortcut>().unwrap());
        }
        register_screen_shortcut(&app, &old_config);
        return Err(format!("Failed to register manual translation hotkey: {e}"));
    }
    if let Some(linux_shortcut) = new_linux_shortcut {
        if let Err(e) = gs.register(linux_shortcut) {
            // Rollback: unregister the new main shortcut, re-register old ones
            let _ = gs.unregister_all();
            let _ = gs.register(old_config.hotkey.parse::<Shortcut>().unwrap());
            let _ = gs.register(
                old_config
                    .hotkey_manual_translate
                    .parse::<Shortcut>()
                    .unwrap(),
            );
            if let Some(ref s) = old_config.hotkey_linux_selection {
                let _ = gs.register(s.parse::<Shortcut>().unwrap());
            }
            register_screen_shortcut(&app, &old_config);
            return Err(format!("Failed to register linux selection hotkey: {e}"));
        }
    }

    // Update state and persist
    *state.lock().unwrap() = new_config.clone();
    if let Err(e) = config::save_config(&new_config) {
        // Rollback runtime state and shortcuts if persistence fails.
        *state.lock().unwrap() = old_config.clone();
        let _ = gs.unregister_all();
        let _ = gs.register(old_config.hotkey.parse::<Shortcut>().unwrap());
        let _ = gs.register(
            old_config
                .hotkey_manual_translate
                .parse::<Shortcut>()
                .unwrap(),
        );
        if let Some(ref s) = old_config.hotkey_linux_selection {
            let _ = gs.register(s.parse::<Shortcut>().unwrap());
        }
        register_screen_shortcut(&app, &old_config);
        return Err(e);
    }

    info!("Config saved and shortcuts re-registered");
    Ok(())
}

fn main() {
    #[cfg(target_os = "linux")]
    paddle_ocr::init_model_dir();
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
                hotkey_manual_translate: config::normalize_hotkey_manual_translate(""),
                hotkey_screen_translate: config::default_hotkey_screen_translate(),
                hotkey_linux_selection: None,
                auto_dismiss_seconds: 5,
            }
        }
    };
    let needs_api_key = config.api_key.is_empty();

    let hotkey_str = config.hotkey.clone();
    let hotkey_manual_translate_str = config.hotkey_manual_translate.clone();
    let hotkey_linux_selection_str = config.hotkey_linux_selection.clone();

    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![
            get_config,
            save_config_cmd,
            get_history,
            clear_history,
            open_history,
            save_manual_translation,
            translate_manual_text,
            screen_translate::screen_overlay_ready,
            screen_translate::close_screen_overlay,
            screen_translate::translate_screen_region
        ])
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
                        let manual_translate_shortcut: Shortcut =
                            config.hotkey_manual_translate.parse().unwrap();
                        let linux_sel_shortcut = config
                            .hotkey_linux_selection
                            .as_ref()
                            .and_then(|s| s.parse::<Shortcut>().ok());
                        let screen_shortcut =
                            config.hotkey_screen_translate.parse::<Shortcut>().ok();
                        drop(config); // Release lock before calling handle_translate

                        if screen_shortcut.as_ref() == Some(shortcut) {
                            info!("Screen translation hotkey matched");
                            start_screen_translate(app, std::time::Duration::ZERO);
                            return;
                        }
                        if shortcut == &manual_translate_shortcut {
                            info!("Manual translation hotkey matched");
                            open_composer_window(app);
                            return;
                        }
                        if shortcut == &clipboard_shortcut {
                            info!("Clipboard hotkey matched");
                            handle_translate(app.clone(), ClipboardSource::Standard);
                            return;
                        }
                        if let Some(ref lss) = linux_sel_shortcut {
                            if shortcut == lss {
                                info!("Linux selection hotkey matched");
                                handle_translate(app.clone(), ClipboardSource::Primary);
                                return;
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

            let manual_shortcut: Shortcut = hotkey_manual_translate_str.parse().map_err(|e| {
                format!(
                    "Invalid hotkey_manual_translate '{}': {e}",
                    hotkey_manual_translate_str
                )
            })?;
            app.global_shortcut().register(manual_shortcut)?;
            info!("Registered manual translation hotkey: {hotkey_manual_translate_str}");

            // Register linux selection hotkey (Linux only, optional)
            if let Some(ref linux_sel_str) = hotkey_linux_selection_str {
                let linux_sel_shortcut: Shortcut = linux_sel_str.parse().map_err(|e| {
                    format!("Invalid hotkey_linux_selection '{}': {e}", linux_sel_str)
                })?;
                app.global_shortcut().register(linux_sel_shortcut)?;
                info!("Registered linux selection hotkey: {linux_sel_str}");
            }

            app.manage(screen_translate::ScreenSessionState::default());
            register_screen_shortcut(app.handle(), &config);

            // System tray
            let manual_translation =
                MenuItemBuilder::with_id("manual-translation", "Manual Translation").build(app)?;
            let screen_translation =
                MenuItemBuilder::with_id("screen-translation", "Translate Screen Area")
                    .build(app)?;
            let history_item = MenuItemBuilder::with_id("history", "History").build(app)?;
            let settings = MenuItemBuilder::with_id("settings", "Settings").build(app)?;
            let quit = MenuItemBuilder::with_id("quit", "Quit").build(app)?;
            let menu = MenuBuilder::new(app)
                .items(&[
                    &manual_translation,
                    &screen_translation,
                    &history_item,
                    &settings,
                    &quit,
                ])
                .build()?;

            TrayIconBuilder::new()
                .icon(app.default_window_icon().unwrap().clone())
                .menu(&menu)
                .tooltip("twomatch")
                .on_menu_event(|app, event| match event.id().as_ref() {
                    "manual-translation" => {
                        open_composer_window(app);
                    }
                    "screen-translation" => {
                        start_screen_translate_from_tray(app);
                    }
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
                        .inner_size(480.0, 620.0)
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
                .inner_size(480.0, 620.0)
                .resizable(true)
                .build();
            }

            Ok(())
        })
        .build(tauri::generate_context!())
        .map(|app| {
            app.run(|_app, event| {
                // Tray daemon: closing the last window (overlay, settings, history)
                // must not quit. Explicit exits (tray "Quit") carry a code.
                if let tauri::RunEvent::ExitRequested {
                    code: None, api, ..
                } = event
                {
                    api.prevent_exit();
                }
            })
        })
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

        let title: Vec<u16> = OsStr::new("twomatch")
            .encode_wide()
            .chain(Some(0))
            .collect();
        let body: Vec<u16> = OsStr::new(message).encode_wide().chain(Some(0)).collect();
        unsafe {
            MessageBoxW(ptr::null_mut(), body.as_ptr(), title.as_ptr(), 0x10);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{log_preview, validate_manual_translate_hotkey};

    #[test]
    fn rejects_invalid_manual_translate_hotkey() {
        assert!(validate_manual_translate_hotkey("not a shortcut").is_err());
    }

    #[test]
    fn log_preview_truncates_on_char_boundary() {
        let text = "ж".repeat(100); // 2-byte chars
        assert_eq!(log_preview(&text).chars().count(), 80);
        let mixed = format!("a{}", "ż".repeat(100)); // byte 80 falls mid-character
        assert_eq!(log_preview(&mixed).chars().count(), 80);
        assert_eq!(log_preview("short"), "short");
    }
}
