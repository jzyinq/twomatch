//! PP-OCR text recognition through ONNX Runtime (`oar-ocr`), used on Linux.
//!
//! The PP-OCRv6 detector finds text lines; every line is then read by two
//! PP-OCRv5 recognizers, because no single PP-OCR model covers both of our
//! scripts: the Latin one reads Polish but no Cyrillic, the Eastern Slavic one
//! reads Ukrainian but no Polish letters. `pick_reading` chooses per line.
//! (PP-OCRv6 recognition has no Cyrillic either, and on screenshots it read
//! Latin text no better than v5 while dropping separators like `›` and `°`.)
//!
//! Models are downloaded on first use into `<config dir>/twomatch/models`
//! (SHA-256 pinned by `oar-ocr`) and reused afterwards.

use crate::screen_translate::{is_cyrillic, latin_lookalike, OcrLine};
use image::{imageops::FilterType, RgbImage, RgbaImage};
use log::info;
use oar_ocr::domain::tasks::text_detection::TextDetectionConfig;
use oar_ocr::predictors::{TextDetectionPredictor, TextRecognitionPredictor};
use std::sync::Mutex;
use std::time::Instant;

const DETECTION_MODEL: &str = "pp-ocrv6_small_det.onnx";
/// `(tag, recognition model, dictionary)`
const RECOGNIZERS: &[(&str, &str, &str)] = &[
    (
        "latin",
        "latin_pp-ocrv5_mobile_rec.onnx",
        "ppocrv5_latin_dict.txt",
    ),
    (
        "eslav",
        "eslav_pp-ocrv5_mobile_rec.onnx",
        "ppocrv5_eslav_dict.txt",
    ),
];

/// UI text is often 10–12 px tall; the models read it far better enlarged.
const UPSCALE: f32 = 2.0;
/// Keep the enlarged image within a size the detector handles quickly.
const MAX_SIDE: f32 = 4000.0;
/// Readings below this confidence are noise (icons, borders).
const MIN_CONFIDENCE: f32 = 0.5;

struct Engine {
    detector: TextDetectionPredictor,
    recognizers: Vec<(&'static str, TextRecognitionPredictor)>,
}

static ENGINE: Mutex<Option<Engine>> = Mutex::new(None);

/// Point the model cache at twomatch's config directory. Must run at startup,
/// before other threads exist, because it sets an environment variable.
pub fn init_model_dir() {
    if let Some(dir) = dirs::config_dir() {
        std::env::set_var(oar_ocr::download::OAR_HOME_ENV, dir.join("twomatch/models"));
    }
}

/// Download (first run only) and load the models in the background so the
/// first selection doesn't wait for it.
pub fn warm_up() {
    std::thread::spawn(|| {
        let mut engine = ENGINE.lock().unwrap();
        if engine.is_none() {
            match Engine::load() {
                Ok(loaded) => *engine = Some(loaded),
                Err(e) => log::warn!("OCR warm-up failed: {e}"),
            }
        }
    });
}

impl Engine {
    fn load() -> Result<Self, String> {
        let started = Instant::now();
        let fetch = |name: &str| {
            oar_ocr::download::fetch(name)
                .map_err(|e| format!("Failed to get OCR model {name}: {e}"))
        };
        // PaddleOCR's published PP-OCRv6 small detection settings.
        let detector = TextDetectionPredictor::builder()
            .with_config(TextDetectionConfig {
                score_threshold: 0.2,
                box_threshold: 0.45,
                unclip_ratio: 1.4,
                max_candidates: 3000,
                ..Default::default()
            })
            .build(fetch(DETECTION_MODEL)?)
            .map_err(|e| format!("Failed to load OCR detection model: {e}"))?;
        let mut recognizers = Vec::new();
        for &(tag, model, dict) in RECOGNIZERS {
            let recognizer = TextRecognitionPredictor::builder()
                .dict_path(fetch(dict)?)
                .build(fetch(model)?)
                .map_err(|e| format!("Failed to load OCR model {model}: {e}"))?;
            recognizers.push((tag, recognizer));
        }
        info!("OCR models loaded in {} ms", started.elapsed().as_millis());
        Ok(Self {
            detector,
            recognizers,
        })
    }
}

/// Returns the text lines in selection coordinates and the recognizers used.
pub fn recognize(image: &RgbaImage) -> Result<(Vec<OcrLine>, String), String> {
    let mut guard = ENGINE.lock().unwrap();
    if guard.is_none() {
        *guard = Some(Engine::load()?);
    }
    let engine = guard.as_ref().unwrap();

    let (w, h) = image.dimensions();
    let scale = UPSCALE.min(MAX_SIDE / w.max(h) as f32);
    let rgb: RgbImage = image::DynamicImage::ImageRgba8(image.clone()).to_rgb8();
    let scaled = image::imageops::resize(
        &rgb,
        ((w as f32 * scale) as u32).max(1),
        ((h as f32 * scale) as u32).max(1),
        FilterType::CatmullRom,
    );

    let detections = engine
        .detector
        .predict(vec![scaled.clone()])
        .map_err(|e| format!("Text detection failed: {e}"))?
        .detections
        .pop()
        .unwrap_or_default();

    // Axis-aligned boxes: screen text is not rotated.
    let (sw, sh) = scaled.dimensions();
    let mut boxes = Vec::new();
    let mut crops = Vec::new();
    for detection in &detections {
        let points = &detection.bbox.points;
        let x0 = points.iter().map(|p| p.x).fold(f32::MAX, f32::min).max(0.0);
        let y0 = points.iter().map(|p| p.y).fold(f32::MAX, f32::min).max(0.0);
        let x1 = points
            .iter()
            .map(|p| p.x)
            .fold(f32::MIN, f32::max)
            .min(sw as f32);
        let y1 = points
            .iter()
            .map(|p| p.y)
            .fold(f32::MIN, f32::max)
            .min(sh as f32);
        if x1 - x0 < 2.0 || y1 - y0 < 2.0 {
            continue;
        }
        crops.push(
            image::imageops::crop_imm(
                &scaled,
                x0 as u32,
                y0 as u32,
                (x1 - x0) as u32,
                (y1 - y0) as u32,
            )
            .to_image(),
        );
        boxes.push((x0, y0, x1 - x0, y1 - y0));
    }

    let mut readings = Vec::new();
    for (tag, recognizer) in &engine.recognizers {
        let output = recognizer
            .predict(crops.clone())
            .map_err(|e| format!("Text recognition ({tag}) failed: {e}"))?;
        readings.push((*tag, output));
    }

    let mut used: Vec<&str> = Vec::new();
    let mut lines = Vec::new();
    for (i, &(x, y, w, h)) in boxes.iter().enumerate() {
        let candidates: Vec<(&str, &str, f32)> = readings
            .iter()
            .map(|(tag, out)| (*tag, out.texts[i].as_str(), out.scores[i]))
            .collect();
        if std::env::var_os("TWOMATCH_OCR_DEBUG").is_some() {
            for (tag, text, score) in &candidates {
                eprintln!("{tag:>6} {score:.3} {text}");
            }
        }
        let (tag, text, score) = candidates[pick_reading(&candidates)];
        if score < MIN_CONFIDENCE || text.trim().is_empty() {
            continue;
        }
        if !used.contains(&tag) {
            used.push(tag);
        }
        lines.push(OcrLine {
            x: x / scale,
            y: y / scale,
            w: w / scale,
            h: h / scale,
            text: text.to_string(),
        });
    }
    Ok((lines, used.join("+")))
}

/// Index of the reading to trust for one line, given `(tag, text, confidence)`
/// per recognizer. Confidence can't decide: each model is confident about
/// text in a script it can't read (the Latin model returns blanks for
/// Cyrillic, the Eastern Slavic one drops Polish diacritics). So the Eastern
/// Slavic reading wins only when it found letters that exist in Cyrillic
/// alone, or when the Latin model saw less than half as much text.
fn pick_reading(candidates: &[(&str, &str, f32)]) -> usize {
    let index = |wanted: &str| candidates.iter().position(|(tag, ..)| *tag == wanted);
    let (Some(latin), Some(eslav)) = (index("latin"), index("eslav")) else {
        return 0;
    };
    let letters = |text: &str| text.chars().filter(|c| c.is_alphabetic()).count();
    let eslav_text = candidates[eslav].1;
    let distinct_cyrillic = eslav_text
        .chars()
        .filter(|&c| is_cyrillic(c) && latin_lookalike(c).is_none())
        .count();
    let has_cyrillic = eslav_text.chars().any(is_cyrillic);
    if distinct_cyrillic >= 2
        || (has_cyrillic && letters(candidates[latin].1) * 2 < letters(eslav_text))
    {
        eslav
    } else {
        latin
    }
}

#[cfg(test)]
mod tests {
    use super::pick_reading;

    #[test]
    fn picks_recognizer_by_script() {
        let polish = [
            ("latin", "Wyślij wiadomość, żeby potwierdzić", 0.93),
            ("eslav", "Wyslij wiadomosé, zeby potwierdzié", 0.96),
        ];
        assert_eq!(pick_reading(&polish), 0);
        let ukrainian = [
            ("latin", "     ", 0.91),
            ("eslav", "Звук на різних глушниках", 0.98),
        ];
        assert_eq!(pick_reading(&ukrainian), 1);
        // Cyrillic look-alikes alone don't make a Latin line Cyrillic.
        let english = [("latin", "COPY", 0.99), ("eslav", "СОРY", 0.99)];
        assert_eq!(pick_reading(&english), 0);
    }
}
