use reqwest::Client;
use serde::{Deserialize, Serialize};

pub struct TranslateResult {
    pub text: String,
    pub detected_source_language: String,
}

#[derive(Serialize)]
struct TranslateRequest {
    text: Vec<String>,
    target_lang: String,
}

#[derive(Deserialize)]
struct TranslateResponse {
    translations: Vec<Translation>,
}

#[derive(Deserialize)]
struct Translation {
    text: String,
    detected_source_language: String,
}

pub async fn translate(api_key: &str, text: &str, target_lang: &str) -> Result<TranslateResult, String> {
    let base_url = if api_key.ends_with(":fx") {
        "https://api-free.deepl.com"
    } else {
        "https://api.deepl.com"
    };

    let client = Client::new();
    let body = TranslateRequest {
        text: vec![text.to_string()],
        target_lang: target_lang.to_string(),
    };

    let resp = client
        .post(format!("{base_url}/v2/translate"))
        .header("Authorization", format!("DeepL-Auth-Key {api_key}"))
        .json(&body)
        .send()
        .await
        .map_err(|e| format!("HTTP request failed: {e}"))?;

    if !resp.status().is_success() {
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        return Err(format!("DeepL API error {status}: {body}"));
    }

    let result: TranslateResponse = resp
        .json()
        .await
        .map_err(|e| format!("Failed to parse response: {e}"))?;

    result
        .translations
        .into_iter()
        .next()
        .map(|t| TranslateResult {
            text: t.text,
            detected_source_language: t.detected_source_language,
        })
        .ok_or_else(|| "No translation returned".to_string())
}
