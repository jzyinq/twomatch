use serde::{Deserialize, Serialize};

pub const SUPPORTED_TARGET_LANGUAGES: [&str; 3] = ["PL", "EN", "UK"];

#[derive(Deserialize)]
pub struct ManualTranslateRequest {
    pub text: String,
    pub target_lang: String,
}

#[derive(Deserialize)]
pub struct SaveManualTranslationRequest {
    pub source_text: String,
    pub translated_text: String,
    pub target_lang: String,
    pub detected_source_language: String,
}

#[derive(Serialize)]
pub struct ManualTranslateResponse {
    pub text: String,
    pub detected_source_language: String,
}

pub fn normalize_source_text(input: &str) -> Option<String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

pub fn validate_target_lang(input: &str) -> Result<String, String> {
    let normalized = input.trim().to_ascii_uppercase();

    if SUPPORTED_TARGET_LANGUAGES.contains(&normalized.as_str()) {
        Ok(normalized)
    } else {
        Err(format!("Unsupported target language: {normalized}"))
    }
}

#[cfg(test)]
mod tests {
    use super::{normalize_source_text, validate_target_lang};

    #[test]
    fn trims_manual_input_and_rejects_blank_values() {
        assert_eq!(
            normalize_source_text("  hello world  "),
            Some("hello world".to_string())
        );
        assert_eq!(normalize_source_text("\n\t  \r"), None);
    }

    #[test]
    fn accepts_only_supported_target_languages() {
        assert_eq!(validate_target_lang("pl"), Ok("PL".to_string()));
        assert_eq!(validate_target_lang(" En "), Ok("EN".to_string()));
        assert_eq!(validate_target_lang("uk"), Ok("UK".to_string()));
        assert_eq!(
            validate_target_lang("de"),
            Err("Unsupported target language: DE".to_string())
        );
    }
}
