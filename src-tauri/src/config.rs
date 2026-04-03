use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

#[derive(Deserialize, Serialize, Clone)]
pub struct AppConfig {
    pub api_key: String,
    pub target_lang: String,
    #[serde(default = "default_hotkey")]
    pub hotkey: String,
    #[serde(default)]
    pub hotkey_linux_selection: Option<String>,
    #[serde(default = "default_auto_dismiss")]
    pub auto_dismiss_seconds: u64,
}

fn default_hotkey() -> String {
    "Super+U".to_string()
}

fn default_auto_dismiss() -> u64 {
    5
}

pub fn config_path() -> PathBuf {
    let config_dir = dirs::config_dir()
        .expect("Could not determine config directory")
        .join("clip-translate");
    config_dir.join("config.toml")
}

pub fn load_config() -> Result<AppConfig, String> {
    let path = config_path();
    if !path.exists() {
        // Create default config
        let dir = path.parent().unwrap();
        fs::create_dir_all(dir).map_err(|e| format!("Failed to create config dir: {e}"))?;
        let default = r#"api_key = ""
target_lang = "EN"
hotkey = "Super+U"
# Linux only: hotkey to translate the primary selection (middle-click clipboard)
# Requires xclip installed. Uncomment to enable.
# hotkey_linux_selection = "Super+Y"
auto_dismiss_seconds = 5
"#;
        fs::write(&path, default).map_err(|e| format!("Failed to write default config: {e}"))?;
        return Err(format!(
            "Created default config at {}. Please set your DeepL API key.",
            path.display()
        ));
    }
    let content = fs::read_to_string(&path)
        .map_err(|e| format!("Failed to read config at {}: {e}", path.display()))?;
    let config: AppConfig =
        toml::from_str(&content).map_err(|e| format!("Failed to parse config: {e}"))?;
    if config.api_key.is_empty() {
        return Err(format!(
            "API key not set in {}. Please add your DeepL API key.",
            path.display()
        ));
    }
    Ok(config)
}

pub fn save_config(config: &AppConfig) -> Result<(), String> {
    let path = config_path();
    let dir = path.parent().unwrap();
    fs::create_dir_all(dir).map_err(|e| format!("Failed to create config dir: {e}"))?;
    let content =
        toml::to_string_pretty(config).map_err(|e| format!("Failed to serialize config: {e}"))?;
    fs::write(&path, content).map_err(|e| format!("Failed to write config: {e}"))?;
    Ok(())
}
