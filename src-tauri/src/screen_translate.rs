//! Screen region translation (prototype).
//!
//! Flow: hotkey → capture the monitor under the cursor (before the overlay
//! exists, so it never shows up in the capture) → show a transparent fullscreen
//! overlay → user drags a rectangle → crop the stored capture → OCR → group
//! lines into blocks → DeepL (one batched request) → overlay paints translated
//! blocks over the original text.
//!
//! All coordinates exchanged with the overlay are physical pixels relative to
//! the monitor (selection request) or to the selection (returned blocks).

use crate::config::AppConfig;
use crate::deepl;
use image::RgbaImage;
use log::{error, info, warn};
use serde::Serialize;
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Instant;
use tauri::{webview::WebviewWindowBuilder, AppHandle, Manager, PhysicalPosition, PhysicalSize};

pub const OVERLAY_LABEL: &str = "screen-overlay";

/// Monitor snapshot taken when the selection tool was opened.
pub struct ScreenSession {
    image: RgbaImage,
    position: PhysicalPosition<i32>,
    size: PhysicalSize<u32>,
}

#[derive(Default)]
pub struct ScreenSessionState(pub Mutex<Option<ScreenSession>>);

#[derive(Clone, Debug)]
pub(crate) struct OcrLine {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub text: String,
}

#[derive(Serialize, Clone, Debug)]
pub struct TextBlock {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub line_height: f32,
    pub line_count: usize,
    pub source: String,
    pub text: String,
    pub background: String,
    pub color: String,
}

#[derive(Serialize)]
pub struct RegionTranslation {
    pub blocks: Vec<TextBlock>,
    pub detected_source_language: Option<String>,
    pub target_lang: String,
    pub ocr_language: String,
    pub ocr_ms: u128,
    pub translate_ms: u128,
}

/// Capture the monitor under the cursor and open the selection overlay on it.
pub fn start_selection(app: &AppHandle) {
    if let Some(w) = app.get_webview_window(OVERLAY_LABEL) {
        let _ = w.set_focus();
        return;
    }
    if let Err(e) = try_start_selection(app) {
        error!("Screen translate: {e}");
    }
}

fn try_start_selection(app: &AppHandle) -> Result<(), String> {
    let cursor = app
        .cursor_position()
        .map_err(|e| format!("Failed to get cursor position: {e}"))?;
    let monitor = app
        .monitor_from_point(cursor.x, cursor.y)
        .map_err(|e| format!("Failed to query monitor: {e}"))?
        .or_else(|| app.primary_monitor().ok().flatten())
        .ok_or("No monitor found under cursor")?;

    let started = Instant::now();
    let image = capture_monitor(cursor.x as i32, cursor.y as i32)?;
    info!(
        "Captured monitor {:?} at {:?} ({}x{} image, scale {}) in {} ms",
        monitor.name(),
        monitor.position(),
        image.width(),
        image.height(),
        monitor.scale_factor(),
        started.elapsed().as_millis()
    );

    let position = *monitor.position();
    let size = *monitor.size();
    app.state::<ScreenSessionState>()
        .0
        .lock()
        .unwrap()
        .replace(ScreenSession {
            image,
            position,
            size,
        });
    #[cfg(target_os = "linux")]
    crate::paddle_ocr::warm_up();

    let builder = WebviewWindowBuilder::new(
        app,
        OVERLAY_LABEL,
        tauri::WebviewUrl::App("screen.html".into()),
    )
    .title("twomatch — screen translate")
    .decorations(false);
    // macOS needs Tauri's `macos-private-api` feature for transparent windows;
    // screen translation isn't supported there yet, so just keep it compiling.
    #[cfg(not(target_os = "macos"))]
    let builder = builder.transparent(true);
    let window = builder
        .shadow(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .resizable(false)
        .focused(true)
        .visible(false)
        .build()
        .map_err(|e| format!("Failed to create overlay window: {e}"))?;
    #[cfg(windows)]
    make_tool_window(&window);
    let _ = window.set_position(position);
    let _ = window.set_size(size);
    info!(
        "Overlay created at {:?} {:?}",
        window.outer_position(),
        window.outer_size()
    );

    let handle = app.clone();
    let overlay = window.clone();
    window.on_window_event(move |event| match event {
        tauri::WindowEvent::Destroyed => {
            handle
                .state::<ScreenSessionState>()
                .0
                .lock()
                .unwrap()
                .take();
        }
        // Window managers (e.g. PowerToys FancyZones) may snap new windows into
        // a zone; the overlay must keep covering the whole monitor.
        tauri::WindowEvent::Moved(moved) if *moved != position => {
            warn!("Overlay moved to {moved:?} by another app, restoring {position:?}");
            let _ = overlay.set_position(position);
        }
        tauri::WindowEvent::Resized(resized) if *resized != size => {
            warn!("Overlay resized to {resized:?} by another app, restoring {size:?}");
            let _ = overlay.set_size(size);
        }
        _ => {}
    });
    Ok(())
}

/// Window managers like PowerToys FancyZones skip tool windows; otherwise
/// FancyZones moves the overlay into the zone it remembers for twomatch.exe.
/// FancyZones checks the style when the window first appears, which is what
/// matters here (tao may restore its own extended style later).
#[cfg(windows)]
fn make_tool_window(window: &tauri::WebviewWindow) {
    use windows::Win32::UI::WindowsAndMessaging::{
        GetWindowLongPtrW, SetWindowLongPtrW, GWL_EXSTYLE, WS_EX_APPWINDOW, WS_EX_TOOLWINDOW,
    };
    let Ok(hwnd) = window.hwnd() else {
        return;
    };
    unsafe {
        let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let style = (style | WS_EX_TOOLWINDOW.0 as isize) & !(WS_EX_APPWINDOW.0 as isize);
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, style);
    }
}

#[cfg(any(windows, target_os = "linux"))]
fn capture_monitor(x: i32, y: i32) -> Result<RgbaImage, String> {
    #[cfg(target_os = "linux")]
    if std::env::var("XDG_SESSION_TYPE").is_ok_and(|s| s == "wayland") {
        return Err("Screen translation on Linux needs an X11 session for now".to_string());
    }
    let monitor =
        xcap::Monitor::from_point(x, y).map_err(|e| format!("Failed to find monitor: {e}"))?;
    monitor
        .capture_image()
        .map_err(|e| format!("Screen capture failed: {e}"))
}

#[cfg(not(any(windows, target_os = "linux")))]
fn capture_monitor(_x: i32, _y: i32) -> Result<RgbaImage, String> {
    Err("Screen translation is only supported on Windows and Linux (X11) for now".to_string())
}

/// Called by the overlay once its page has loaded; shows it over the monitor.
#[tauri::command]
pub fn screen_overlay_ready(app: AppHandle) -> Result<(), String> {
    let window = app
        .get_webview_window(OVERLAY_LABEL)
        .ok_or("Overlay window not found")?;
    let geometry = app
        .state::<ScreenSessionState>()
        .0
        .lock()
        .unwrap()
        .as_ref()
        .map(|s| (s.position, s.size));
    let _ = window.show();
    if let Some((position, size)) = geometry {
        // Re-apply once shown: the installed build was placed off by ~2000 px
        // when only positioned while hidden, and moving to a monitor with a
        // different scale factor can resize the window.
        let _ = window.set_position(position);
        let _ = window.set_size(size);
        info!(
            "Overlay shown at {:?} {:?} (wanted {:?} {:?})",
            window.outer_position(),
            window.outer_size(),
            position,
            size
        );
    }
    let _ = window.set_focus();
    Ok(())
}

#[tauri::command]
pub fn close_screen_overlay(app: AppHandle) {
    app.state::<ScreenSessionState>().0.lock().unwrap().take();
    if let Some(w) = app.get_webview_window(OVERLAY_LABEL) {
        let _ = w.destroy();
    }
}

#[tauri::command]
pub async fn translate_screen_region(
    app: AppHandle,
    x: u32,
    y: u32,
    width: u32,
    height: u32,
) -> Result<RegionTranslation, String> {
    let config: AppConfig = app.state::<Mutex<AppConfig>>().lock().unwrap().clone();
    if config.api_key.is_empty() {
        return Err("API key not set — open Settings from the tray icon".to_string());
    }

    let region = {
        let state = app.state::<ScreenSessionState>();
        let guard = state.0.lock().unwrap();
        let session = guard.as_ref().ok_or("No screen capture available")?;
        let (iw, ih) = session.image.dimensions();
        let x = x.min(iw.saturating_sub(1));
        let y = y.min(ih.saturating_sub(1));
        let width = width.min(iw - x);
        let height = height.min(ih - y);
        if width < 4 || height < 4 {
            return Err("Selected area is too small".to_string());
        }
        image::imageops::crop_imm(&session.image, x, y, width, height).to_image()
    };

    let ocr_started = Instant::now();
    let (region, lines, ocr_language) = tauri::async_runtime::spawn_blocking(move || {
        recognize(&region).map(|(lines, lang)| (region, lines, lang))
    })
    .await
    .map_err(|e| format!("OCR task failed: {e}"))??;
    let ocr_ms = ocr_started.elapsed().as_millis();
    info!(
        "OCR ({ocr_language}) found {} lines in {ocr_ms} ms",
        lines.len()
    );

    let groups = group_lines(lines);
    if groups.is_empty() {
        return Err("No text found in the selected area".to_string());
    }
    let sources: Vec<String> = groups.iter().map(|g| join_lines(g)).collect();

    let translate_started = Instant::now();
    let translations =
        deepl::translate_batch(&config.api_key, &sources, &config.target_lang).await?;
    let translate_ms = translate_started.elapsed().as_millis();

    let mut lang_counts: HashMap<String, usize> = HashMap::new();
    for t in &translations {
        *lang_counts
            .entry(t.detected_source_language.clone())
            .or_default() += 1;
    }
    let detected_source_language = lang_counts
        .into_iter()
        .max_by_key(|(_, n)| *n)
        .map(|(lang, _)| lang);

    let blocks = groups
        .iter()
        .zip(sources)
        .zip(translations)
        .map(|((lines, source), translation)| {
            let x0 = lines.iter().map(|l| l.x).fold(f32::MAX, f32::min);
            let y0 = lines.iter().map(|l| l.y).fold(f32::MAX, f32::min);
            let x1 = lines.iter().map(|l| l.x + l.w).fold(f32::MIN, f32::max);
            let y1 = lines.iter().map(|l| l.y + l.h).fold(f32::MIN, f32::max);
            let line_height = lines.iter().map(|l| l.h).sum::<f32>() / lines.len() as f32;
            let (background, color) = sample_colors(&region, x0, y0, x1 - x0, y1 - y0);
            TextBlock {
                x: x0,
                y: y0,
                w: x1 - x0,
                h: y1 - y0,
                line_height,
                line_count: lines.len(),
                source,
                text: translation.text,
                background,
                color,
            }
        })
        .collect();

    Ok(RegionTranslation {
        blocks,
        detected_source_language,
        target_lang: config.target_lang,
        ocr_language,
        ocr_ms,
        translate_ms,
    })
}

#[cfg(windows)]
fn recognize(image: &RgbaImage) -> Result<(Vec<OcrLine>, String), String> {
    let runs = win_ocr::recognize_all(image).map_err(|e| format!("OCR failed: {e}"))?;
    if runs.is_empty() {
        return Err("No OCR languages installed (Windows Settings → Language)".to_string());
    }
    Ok(pick_best_reading(runs))
}

#[cfg(target_os = "linux")]
fn recognize(image: &RgbaImage) -> Result<(Vec<OcrLine>, String), String> {
    let (mut lines, recognizers) = crate::paddle_ocr::recognize(image)?;
    for line in &mut lines {
        line.text = normalize_script(&line.text);
    }
    Ok((lines, recognizers))
}

#[cfg(not(any(windows, target_os = "linux")))]
fn recognize(_image: &RgbaImage) -> Result<(Vec<OcrLine>, String), String> {
    Err("OCR is only supported on Windows and Linux for now".to_string())
}

#[cfg(windows)]
mod win_ocr {
    use super::OcrLine;
    use image::{imageops::FilterType, RgbaImage};
    use windows::{
        core::Result,
        Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap},
        Media::Ocr::OcrEngine,
        Storage::Streams::DataWriter,
    };

    /// Run Windows.Media.Ocr once per installed recognizer language (each one
    /// only reads its own script well, e.g. `pl` turns Cyrillic into garbage).
    /// Returns `(language tag, lines)` per run, in Windows' preference order.
    pub fn recognize_all(image: &RgbaImage) -> Result<Vec<(String, Vec<OcrLine>)>> {
        // Windows OCR misses small UI text; upscale (up to 2x) within the
        // engine's dimension limit, and downscale if the selection exceeds it.
        let max_dim = OcrEngine::MaxImageDimension().unwrap_or(2600) as f32;
        let (w, h) = image.dimensions();
        let scale = (max_dim / w.max(h) as f32).min(2.0);
        let scaled;
        let source = if (scale - 1.0).abs() > 0.05 {
            scaled = image::imageops::resize(
                image,
                ((w as f32 * scale) as u32).max(1),
                ((h as f32 * scale) as u32).max(1),
                FilterType::CatmullRom,
            );
            &scaled
        } else {
            image
        };

        let mut bgra = source.as_raw().clone();
        for px in bgra.chunks_exact_mut(4) {
            px.swap(0, 2);
        }
        let writer = DataWriter::new()?;
        writer.WriteBytes(&bgra)?;
        let buffer = writer.DetachBuffer()?;
        let bitmap = SoftwareBitmap::CreateCopyFromBuffer(
            &buffer,
            BitmapPixelFormat::Bgra8,
            source.width() as i32,
            source.height() as i32,
        )?;

        let scale = source.width() as f32 / w as f32;
        let mut runs = Vec::new();
        for language in OcrEngine::AvailableRecognizerLanguages()? {
            let tag = language.LanguageTag()?.to_string();
            let engine = OcrEngine::TryCreateFromLanguage(&language)?;
            runs.push((tag, read_lines(&engine, &bitmap, scale)?));
        }
        Ok(runs)
    }

    fn read_lines(engine: &OcrEngine, bitmap: &SoftwareBitmap, scale: f32) -> Result<Vec<OcrLine>> {
        let result = engine.RecognizeAsync(bitmap)?.get()?;
        let mut lines = Vec::new();
        for line in result.Lines()? {
            let text = line.Text()?.to_string();
            let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
            for word in line.Words()? {
                let r = word.BoundingRect()?;
                x0 = x0.min(r.X);
                y0 = y0.min(r.Y);
                x1 = x1.max(r.X + r.Width);
                y1 = y1.max(r.Y + r.Height);
            }
            if text.trim().is_empty() || x0 > x1 {
                continue;
            }
            lines.push(OcrLine {
                x: x0 / scale,
                y: y0 / scale,
                w: (x1 - x0) / scale,
                h: (y1 - y0) / scale,
                text,
            });
        }
        Ok(lines)
    }
}

const CYRILLIC_LOOKALIKES: &[(char, char)] = &[
    ('a', 'а'),
    ('c', 'с'),
    ('e', 'е'),
    ('i', 'і'),
    ('ï', 'ї'),
    ('o', 'о'),
    ('p', 'р'),
    ('x', 'х'),
    ('y', 'у'),
    ('A', 'А'),
    ('B', 'В'),
    ('C', 'С'),
    ('E', 'Е'),
    ('H', 'Н'),
    ('I', 'І'),
    ('K', 'К'),
    ('M', 'М'),
    ('O', 'О'),
    ('P', 'Р'),
    ('T', 'Т'),
    ('X', 'Х'),
];

pub(crate) fn is_cyrillic(c: char) -> bool {
    ('\u{0400}'..='\u{04FF}').contains(&c)
}

fn cyrillic_lookalike(c: char) -> Option<char> {
    CYRILLIC_LOOKALIKES
        .iter()
        .find(|(latin, _)| *latin == c)
        .map(|(_, cyr)| *cyr)
}

pub(crate) fn latin_lookalike(c: char) -> Option<char> {
    CYRILLIC_LOOKALIKES
        .iter()
        .find(|(_, cyr)| *cyr == c)
        .map(|(latin, _)| *latin)
}

/// How much a line looks like real text: clean words add their length, words
/// that mix digits into letters, mix scripts or contain stray symbols (typical
/// of a recognizer reading a script it doesn't know) subtract it.
#[cfg_attr(not(windows), allow(dead_code))]
fn text_score(text: &str) -> i32 {
    let mut score = 0;
    for word in text.split_whitespace() {
        let word = word.trim_matches(|c: char| !c.is_alphanumeric());
        if word.is_empty() {
            continue;
        }
        let letters = word.chars().filter(|c| c.is_alphabetic()).count();
        let digits = word.chars().filter(char::is_ascii_digit).count();
        let cyrillic = word.chars().filter(|&c| is_cyrillic(c)).count();
        let foreign_latin = word
            .chars()
            .filter(|&c| c.is_alphabetic() && !is_cyrillic(c) && cyrillic_lookalike(c).is_none())
            .count();
        let symbols = word
            .chars()
            .filter(|&c| !c.is_alphanumeric() && !"'’-.,:/&@_".contains(c))
            .count();
        let clean =
            !(letters > 0 && digits > 0) && symbols == 0 && !(cyrillic > 0 && foreign_latin > 0);
        let len = word.chars().count() as i32;
        score += if clean { len } else { -len };
    }
    score
}

/// In mostly-Cyrillic lines, swap Latin look-alikes (often emitted for
/// Ukrainian і/ї/є, which the `ru` recognizer doesn't know) for Cyrillic.
/// Words that can't be all-Cyrillic but can be all-Latin go the other way.
fn normalize_script(text: &str) -> String {
    let cyrillic = text.chars().filter(|&c| is_cyrillic(c)).count();
    let latin = text
        .chars()
        .filter(|&c| c.is_alphabetic() && !is_cyrillic(c))
        .count();
    let cyrillic_line = cyrillic > latin;
    text.split(' ')
        .map(|word| {
            let letters = || word.chars().filter(|c| c.is_alphabetic());
            let convertible = letters().all(|c| is_cyrillic(c) || cyrillic_lookalike(c).is_some());
            if convertible && (word.chars().any(is_cyrillic) || cyrillic_line) {
                word.chars()
                    .map(|c| match c {
                        '€' => 'є',
                        _ => cyrillic_lookalike(c).unwrap_or(c),
                    })
                    .collect()
            } else if word
                .chars()
                .all(|c| !is_cyrillic(c) || latin_lookalike(c).is_some())
            {
                // A Latin word with stray Cyrillic look-alikes ("Сode").
                word.chars()
                    .map(|c| latin_lookalike(c).unwrap_or(c))
                    .collect()
            } else {
                word.to_string()
            }
        })
        .collect::<Vec<String>>()
        .join(" ")
}

#[cfg_attr(not(windows), allow(dead_code))]
fn overlap_ratio(a: &OcrLine, b: &OcrLine) -> f32 {
    let w = (a.x + a.w).min(b.x + b.w) - a.x.max(b.x);
    let h = (a.y + a.h).min(b.y + b.h) - a.y.max(b.y);
    if w <= 0.0 || h <= 0.0 {
        return 0.0;
    }
    // Relative to the smaller box: a reading with skipped words is shorter.
    (w * h) / (a.w * a.h).min(b.w * b.h).max(1.0)
}

/// Combine runs of several recognizers: start from the run with the best total
/// score, then replace each line with a better-scoring reading of the same area
/// from another run. Returns the lines and the languages that contributed.
#[cfg_attr(not(windows), allow(dead_code))]
fn pick_best_reading(runs: Vec<(String, Vec<OcrLine>)>) -> (Vec<OcrLine>, String) {
    let total = |lines: &[OcrLine]| lines.iter().map(|l| text_score(&l.text)).sum::<i32>();
    let Some(base) = (0..runs.len()).reduce(|best, i| {
        if total(&runs[i].1) > total(&runs[best].1) {
            i
        } else {
            best
        }
    }) else {
        return (Vec::new(), String::new());
    };

    let mut used = vec![runs[base].0.clone()];
    let mut lines = runs[base].1.clone();
    for line in &mut lines {
        let area = line.clone();
        let mut best = text_score(&line.text);
        for (tag, other) in runs
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != base)
            .map(|(_, r)| r)
        {
            for candidate in other.iter().filter(|c| overlap_ratio(&area, c) > 0.5) {
                // A recognizer may skip words it can't read; cover every
                // reading's extent so no original text shows through.
                let (x1, y1) = (line.x + line.w, line.y + line.h);
                line.x = line.x.min(candidate.x);
                line.y = line.y.min(candidate.y);
                line.w = x1.max(candidate.x + candidate.w) - line.x;
                line.h = y1.max(candidate.y + candidate.h) - line.y;
                let score = text_score(&candidate.text);
                if score > best {
                    best = score;
                    line.text = candidate.text.clone();
                    if !used.contains(tag) {
                        used.push(tag.clone());
                    }
                }
            }
        }
        line.text = normalize_script(&line.text);
    }
    (lines, used.join("+"))
}

/// Merge OCR lines into paragraph-like blocks so DeepL gets sentence context:
/// a line joins a block when it sits right below the block's last line, has a
/// similar height and overlaps it horizontally.
fn group_lines(mut lines: Vec<OcrLine>) -> Vec<Vec<OcrLine>> {
    lines.sort_by(|a, b| a.y.total_cmp(&b.y));
    let mut blocks: Vec<Vec<OcrLine>> = Vec::new();
    for line in lines {
        let target = blocks.iter_mut().rev().find(|block| {
            let last = block.last().unwrap();
            let h = last.h.max(line.h);
            let gap = line.y - (last.y + last.h);
            let similar_height = last.h.max(line.h) / last.h.min(line.h).max(1.0) < 1.5;
            let overlaps = line.x < last.x + last.w && last.x < line.x + line.w;
            let aligned_left = (line.x - last.x).abs() < 1.5 * h;
            gap > -0.3 * h && gap < 0.8 * h && similar_height && (overlaps || aligned_left)
        });
        match target {
            Some(block) => block.push(line),
            None => blocks.push(vec![line]),
        }
    }
    blocks
}

fn join_lines(lines: &[OcrLine]) -> String {
    let mut out = String::new();
    for line in lines {
        let text = line.text.trim();
        if out.ends_with('-') && out.chars().rev().nth(1).is_some_and(char::is_alphabetic) {
            // Re-join a word hyphenated across lines.
            out.pop();
        } else if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(text);
    }
    out
}

/// Estimate the block's background (median of a ring just outside the text
/// box) and text colour (average of the pixels furthest from the background).
fn sample_colors(image: &RgbaImage, x: f32, y: f32, w: f32, h: f32) -> (String, String) {
    let (iw, ih) = (image.width() as i64, image.height() as i64);
    let pad = 3i64;
    let x0 = (x as i64 - pad).clamp(0, iw - 1);
    let y0 = (y as i64 - pad).clamp(0, ih - 1);
    let x1 = ((x + w) as i64 + pad).clamp(0, iw - 1);
    let y1 = ((y + h) as i64 + pad).clamp(0, ih - 1);

    let mut ring: Vec<[u8; 3]> = Vec::new();
    for px in x0..=x1 {
        for py in [y0, y1] {
            let p = image.get_pixel(px as u32, py as u32).0;
            ring.push([p[0], p[1], p[2]]);
        }
    }
    for py in y0..=y1 {
        for px in [x0, x1] {
            let p = image.get_pixel(px as u32, py as u32).0;
            ring.push([p[0], p[1], p[2]]);
        }
    }
    let median = |c: usize| {
        let mut v: Vec<u8> = ring.iter().map(|p| p[c]).collect();
        v.sort_unstable();
        v[v.len() / 2]
    };
    let bg = [median(0), median(1), median(2)];

    let dist = |p: &[u8]| -> u32 {
        (0..3)
            .map(|c| (p[c] as i32 - bg[c] as i32).unsigned_abs())
            .sum()
    };
    let mut max_dist = 0;
    for py in y0..=y1 {
        for px in x0..=x1 {
            max_dist = max_dist.max(dist(&image.get_pixel(px as u32, py as u32).0));
        }
    }
    let fg = if max_dist < 60 {
        // Low contrast — fall back to black/white by background luminance.
        let lum = 0.299 * bg[0] as f32 + 0.587 * bg[1] as f32 + 0.114 * bg[2] as f32;
        if lum > 128.0 {
            [0, 0, 0]
        } else {
            [255, 255, 255]
        }
    } else {
        let threshold = max_dist * 6 / 10;
        let (mut sum, mut n) = ([0u64; 3], 0u64);
        for py in y0..=y1 {
            for px in x0..=x1 {
                let p = image.get_pixel(px as u32, py as u32).0;
                if dist(&p) >= threshold {
                    for c in 0..3 {
                        sum[c] += p[c] as u64;
                    }
                    n += 1;
                }
            }
        }
        if n == 0 {
            warn!("Text colour sampling found no pixels");
        }
        let n = n.max(1);
        [(sum[0] / n) as u8, (sum[1] / n) as u8, (sum[2] / n) as u8]
    };

    let hex = |c: [u8; 3]| format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2]);
    (hex(bg), hex(fg))
}

#[cfg(test)]
mod tests {
    use super::{group_lines, join_lines, OcrLine};

    fn line(x: f32, y: f32, w: f32, h: f32, text: &str) -> OcrLine {
        OcrLine {
            x,
            y,
            w,
            h,
            text: text.to_string(),
        }
    }

    #[test]
    fn groups_consecutive_lines_into_paragraph() {
        let blocks = group_lines(vec![
            line(10.0, 10.0, 200.0, 14.0, "Hello wor-"),
            line(10.0, 28.0, 180.0, 14.0, "ld again"),
            line(10.0, 90.0, 100.0, 14.0, "Separate"),
        ]);
        assert_eq!(blocks.len(), 2);
        assert_eq!(join_lines(&blocks[0]), "Hello world again");
    }

    /// `cargo test capture_smoke -- --ignored --nocapture`
    /// Saves a downscaled capture of the primary monitor to the temp dir.
    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    #[ignore = "captures the real primary screen"]
    fn capture_smoke() {
        let started = std::time::Instant::now();
        let image = super::capture_monitor(0, 0).unwrap();
        println!(
            "captured {:?} in {:?}",
            image.dimensions(),
            started.elapsed()
        );
        let (w, h) = image.dimensions();
        let small =
            image::imageops::resize(&image, w / 3, h / 3, image::imageops::FilterType::Triangle);
        let path = std::env::temp_dir().join("twomatch-capture-smoke.png");
        small.save(&path).unwrap();
        println!("saved {}", path.display());
    }

    /// `cargo test ocr_smoke -- --ignored --nocapture`
    /// OCRs the primary screen, or the PNG at `TWOMATCH_OCR_IMAGE` if set.
    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    #[ignore = "captures and OCRs the real primary screen"]
    fn ocr_smoke() {
        let crop = match std::env::var("TWOMATCH_OCR_IMAGE") {
            Ok(path) => image::open(path).unwrap().to_rgba8(),
            Err(_) => {
                let image = super::capture_monitor(0, 0).unwrap();
                let (w, h) = image.dimensions();
                image::imageops::crop_imm(&image, 0, 0, w.min(1600), h.min(900)).to_image()
            }
        };
        let started = std::time::Instant::now();
        let (lines, lang) = super::recognize(&crop).unwrap();
        println!(
            "OCR {lang}: {} lines in {:?}",
            lines.len(),
            started.elapsed()
        );
        for block in group_lines(lines) {
            let (x, y) = (block[0].x, block[0].y);
            let (bg, fg) = super::sample_colors(&crop, x, y, block[0].w, block[0].h);
            let lh = block.iter().map(|l| l.h).sum::<f32>() / block.len() as f32;
            println!(
                "[{x:.0},{y:.0} h {lh:.1} bg {bg} fg {fg}] {}",
                join_lines(&block)
            );
        }
    }

    #[test]
    fn prefers_recognizer_that_reads_the_script() {
        let pl = vec![line(0.0, 0.0, 300.0, 14.0, "3BYK Ha pi3Hux rilY'UJHVIKax")];
        let ru = vec![line(1.0, 0.0, 298.0, 14.0, "Звук на рiзних глушниках")];
        let (lines, langs) = super::pick_best_reading(vec![("pl".into(), pl), ("ru".into(), ru)]);
        assert_eq!(langs, "ru");
        // Latin "i" inside a Cyrillic word becomes Ukrainian "і".
        assert_eq!(lines[0].text, "Звук на різних глушниках");
    }

    #[test]
    fn repairs_words_that_mix_scripts() {
        assert_eq!(
            super::normalize_script("Файл збережено. Оpеn file in VS Сode?"),
            "Файл збережено. Open file in VS Code?"
        );
    }

    #[test]
    fn keeps_side_by_side_columns_apart() {
        let blocks = group_lines(vec![
            line(10.0, 10.0, 100.0, 14.0, "Left"),
            line(400.0, 10.0, 100.0, 14.0, "Right"),
            line(10.0, 28.0, 100.0, 14.0, "Left two"),
        ]);
        assert_eq!(blocks.len(), 2);
        assert_eq!(join_lines(&blocks[0]), "Left Left two");
    }
}
