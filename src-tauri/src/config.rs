use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Deserialize, Serialize, Clone)]
pub struct AppConfig {
    pub api_key: String,
    pub target_lang: String,
    #[serde(default = "default_hotkey")]
    pub hotkey: String,
    #[serde(default = "default_hotkey_manual_translate")]
    pub hotkey_manual_translate: String,
    #[serde(default = "default_hotkey_screen_translate")]
    pub hotkey_screen_translate: String,
    #[serde(default)]
    pub hotkey_linux_selection: Option<String>,
    #[serde(default = "default_auto_dismiss")]
    pub auto_dismiss_seconds: u64,
}

fn default_hotkey() -> String {
    "Alt+Shift+Y".to_string()
}

fn default_hotkey_manual_translate() -> String {
    "Alt+Shift+T".to_string()
}

pub fn normalize_hotkey_manual_translate(value: &str) -> String {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return default_hotkey_manual_translate();
    }
    trimmed.to_string()
}

pub fn default_hotkey_screen_translate() -> String {
    "Alt+Shift+S".to_string()
}

fn default_auto_dismiss() -> u64 {
    5
}

fn default_config_contents() -> &'static str {
    r#"api_key = ""
target_lang = "EN"
hotkey = "Alt+Shift+Y"
hotkey_manual_translate = "Alt+Shift+T"
# Select a screen area to translate the text inside it (Windows and Linux X11)
hotkey_screen_translate = "Alt+Shift+S"
# Linux only: hotkey to translate the primary selection (middle-click clipboard)
# Requires xclip installed. Uncomment to enable.
# hotkey_linux_selection = "Super+T"
auto_dismiss_seconds = 5
"#
}

pub fn config_path() -> PathBuf {
    let config_dir = dirs::config_dir()
        .expect("Could not determine config directory")
        .join("twomatch");
    config_dir.join("config.toml")
}

pub fn load_config() -> Result<AppConfig, String> {
    load_config_from(&config_path())
}

fn load_config_from(path: &Path) -> Result<AppConfig, String> {
    if !path.exists() {
        // Create default config
        let dir = path.parent().unwrap();
        fs::create_dir_all(dir).map_err(|e| format!("Failed to create config dir: {e}"))?;
        fs::write(path, default_config_contents())
            .map_err(|e| format!("Failed to write default config: {e}"))?;
        return Err(format!(
            "Created default config at {}. Please set your DeepL API key.",
            path.display()
        ));
    }
    let content = fs::read_to_string(path)
        .map_err(|e| format!("Failed to read config at {}: {e}", path.display()))?;
    let mut config: AppConfig =
        toml::from_str(&content).map_err(|e| format!("Failed to parse config: {e}"))?;
    config.hotkey_manual_translate =
        normalize_hotkey_manual_translate(&config.hotkey_manual_translate);
    Ok(config)
}

pub fn save_config(config: &AppConfig) -> Result<(), String> {
    let path = config_path();
    let dir = path.parent().unwrap();
    fs::create_dir_all(dir).map_err(|e| format!("Failed to create config dir: {e}"))?;
    let mut config = config.clone();
    config.hotkey_manual_translate =
        normalize_hotkey_manual_translate(&config.hotkey_manual_translate);
    let content =
        toml::to_string_pretty(&config).map_err(|e| format!("Failed to serialize config: {e}"))?;
    fs::write(&path, content).map_err(|e| format!("Failed to write config: {e}"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{
        default_config_contents, default_hotkey_manual_translate, load_config_from,
        normalize_hotkey_manual_translate,
    };
    use std::time::{SystemTime, UNIX_EPOCH};
    use std::{env, fs};

    #[test]
    fn default_manual_hotkey_is_defined() {
        assert_eq!(default_hotkey_manual_translate(), "Alt+Shift+T");
    }

    #[test]
    fn default_config_template_mentions_manual_hotkey() {
        assert!(
            default_config_contents().contains("hotkey_manual_translate = \"Alt+Shift+T\""),
            "default config template should include the manual translation hotkey"
        );
    }

    #[test]
    fn empty_manual_hotkey_uses_default_value() {
        assert_eq!(normalize_hotkey_manual_translate("   "), "Alt+Shift+T");
    }

    #[test]
    fn load_config_normalizes_blank_manual_hotkey_values() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let test_root = env::temp_dir().join(format!("twomatch-config-test-{unique}"));
        fs::create_dir_all(&test_root).unwrap();
        let path = test_root.join("config.toml");
        fs::write(
            &path,
            "api_key = \"key\"\ntarget_lang = \"EN\"\nhotkey = \"Alt+Shift+Y\"\nhotkey_manual_translate = \"   \"\nauto_dismiss_seconds = 5\n",
        )
        .unwrap();

        let result = load_config_from(&path);
        let _ = fs::remove_dir_all(&test_root);

        assert_eq!(result.unwrap().hotkey_manual_translate, "Alt+Shift+T");
    }
}
