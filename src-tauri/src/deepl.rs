use reqwest::Client;
use serde::{Deserialize, Serialize};

/// DeepL accepts at most 50 `text` entries per request.
const MAX_TEXTS_PER_REQUEST: usize = 50;

pub struct TranslateResult {
    pub text: String,
    pub detected_source_language: String,
}

#[derive(Serialize)]
struct TranslateRequest<'a> {
    text: &'a [String],
    target_lang: &'a str,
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

pub async fn translate(
    api_key: &str,
    text: &str,
    target_lang: &str,
) -> Result<TranslateResult, String> {
    translate_batch(api_key, &[text.to_string()], target_lang)
        .await?
        .into_iter()
        .next()
        .ok_or_else(|| "No translation returned".to_string())
}

/// Translate several texts, preserving order (one result per input).
pub async fn translate_batch(
    api_key: &str,
    texts: &[String],
    target_lang: &str,
) -> Result<Vec<TranslateResult>, String> {
    let base_url = if api_key.ends_with(":fx") {
        "https://api-free.deepl.com"
    } else {
        "https://api.deepl.com"
    };

    let client = Client::new();
    let mut results = Vec::with_capacity(texts.len());
    for chunk in texts.chunks(MAX_TEXTS_PER_REQUEST) {
        let body = TranslateRequest {
            text: chunk,
            target_lang,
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
        if result.translations.len() != chunk.len() {
            return Err("DeepL returned an unexpected number of translations".to_string());
        }

        results.extend(result.translations.into_iter().map(|t| TranslateResult {
            text: t.text,
            detected_source_language: t.detected_source_language,
        }));
    }
    Ok(results)
}
