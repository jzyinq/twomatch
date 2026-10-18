# Screen Region Translate ("Lens mode"): Requirements & Design

Status: research / design draft. Date: 2026-10-18. Scope: twomatch 1.4.0 (Tauri v2, vanilla JS frontend).

The feature: a global hotkey switches the cursor into a region-selection tool. The user drags a rectangle. twomatch captures the region, runs OCR, translates the text with DeepL and draws the translation on top of the original, in place, with fitted font sizes (like Google Lens "Translate").

Priorities: **Windows first**. Linux X11 next, then Linux Wayland. A prototype (transparent fullscreen Tauri overlay + `xcap` + `Windows.Media.Ocr` + DeepL) is being built in parallel. This document is meant to feed into it.

Facts marked **[verified]** were checked against a primary source, a crate's source, or this dev machine on the date above. Facts marked **[unverified]** or **[estimate]** must be measured in the prototype.

---

## 0. Summary of recommendations

| Area | Recommendation |
|---|---|
| Selection UI | No Tauri plugin exists. Build it yourself: **one borderless, always-on-top webview window per monitor**, pre-created and hidden, reused (the same pattern as the tooltip). |
| Capture timing | **Capture first.** Grab every monitor into memory when the hotkey fires, *before* any overlay is shown. Crop the selection from that frozen buffer. The overlay is then never in the capture, and menus or tooltips that close when focus changes are kept. |
| Display mode | Two modes, one code path: `transparent` (Windows, composited X11: overlay over the live desktop) and `frozen` (overlay paints the captured image; needed on Wayland and on X11 without a compositor; optional on Windows for translating menus/tooltips). |
| Capture crate | `xcap` 0.9.x on all platforms (GDI BitBlt by default on Windows; opt-in `wgc` feature). Wrap it behind a small `Capturer` trait so Wayland can switch to `ashpd` portal capture. |
| OCR | **Windows.Media.Ocr has no Ukrainian recognizer** (no `uk-UA` OCR pack is documented; the prototype's `ru` workaround drops and garbles Ukrainian words). Ukrainian is a target language and a likely source, so **a second engine is required for the MVP, not later.** Use a two-tier design. **Tier 1: `Windows.Media.Ocr`** for scripts with an installed recognizer (Latin, CJK; zero bundle cost). **Tier 2: a bundled or downloadable engine with Ukrainian support.** Either **Tesseract `ukr`+`eng`** (3.8 MB `ukr.traineddata`, Apache-2.0) or **PP-OCRv5 `eslav`/`cyrillic` via `oar-ocr`/ONNX** (~14 MB model + ONNX Runtime; better accuracy). Tier 2 is chosen automatically when Cyrillic is detected or the user picks a language Windows can't OCR. Cloud OCR is opt-in only (privacy). |
| Layout | Group OCR lines into blocks. Send one DeepL `text` item per block (order preserved). Reflow the translation into the block's box with a binary-search font fit. Sample the background and text colours from the frozen capture. |
| DeepL | Batch all blocks of one capture into one `/v2/translate` call (≤128 KiB request). Optionally pass the full region text as `context` (not billed). Reuse one `reqwest::Client`. |
| Linux Wayland | Global screen capture and window positioning are restricted. Use portal (or GNOME/wlroots) capture, then a *fullscreen frozen-image window per output*. Trigger the feature through the GlobalShortcuts portal or a CLI flag bound to a compositor shortcut. |
| Privacy | Screenshots stay in RAM and are never written to disk or history. Only OCR'd text goes to DeepL. Cloud OCR is off by default. |

---

## 1. Region selection in Tauri v2

### 1.1 Is there a ready-made plugin?

No. Neither the official Tauri v2 plugin set nor any community plugin found provides a screen-region selector or screenshot tool. Searches turned up only the generic pattern ("capture with xcap → show in a window → drag-select → crop in Rust", e.g. the sspai write-up) and unrelated projects (0Ky/screenclip, a DXGI recorder). **The selection overlay must be built in-app.** It is about 300 lines of JS/CSS plus window management in Rust.

### 1.2 Approach A: transparent fullscreen overlay (the prototype)

Window recipe (Rust, `WebviewWindowBuilder`, tauri 2.12.x **[verified docs.rs]**):

```rust
WebviewWindowBuilder::new(app, format!("lens-{idx}"), WebviewUrl::App("lens.html".into()))
    .transparent(true)          // wry sets WebView2 DefaultBackgroundColor = (0,0,0,0) [verified wry 0.54 source]
    .decorations(false)
    .shadow(false)              // Windows: shadow on undecorated windows adds a 1px white border [verified docs]
    .always_on_top(true)
    .skip_taskbar(true)
    .resizable(false)
    .focused(true)
    .visible(false)             // show after the page signals ready (avoids white flash)
    .build()?;
// then: set_position(PhysicalPosition(monitor.position())), set_size(PhysicalSize(monitor.size()))
```

Evaluation:

- **Multi-monitor and mixed DPI.** Use **one window per monitor**, not one window spanning the virtual desktop. A spanning window gets a single DPI (whichever monitor Windows assigns it), so WebView2 renders at the wrong scale on the other monitors, and `WM_DPICHANGED` fires as it moves. PowerToys Text Extractor does the same ("LaunchOCROverlayOnEveryScreen"). tao opts the process into **Per-Monitor-V2 DPI awareness** (`SetProcessDpiAwarenessContext(PER_MONITOR_AWARE_V2)`) **[verified tao 0.34.8 source]**. So `Monitor::position()/size()` and `cursor_position()` are physical pixels, and xcap's capture coordinates are physical too. Position and size overlays with `PhysicalPosition`/`PhysicalSize` (the existing tooltip already does this after the HiDPI fix in a47df4f). In JS, a selection in CSS px × `devicePixelRatio` gives physical px relative to that monitor's origin.
- **Taskbar coverage.** Bounds equal to the full monitor rect (not the work area) plus always-on-top cover the taskbar when the overlay is foreground. `set_fullscreen(true)` after positioning on the target monitor is an alternative; it is borderless fullscreen on the current monitor. Test both. Some users have the taskbar on a secondary monitor.
- **Focus and Esc.** The overlay must hold keyboard focus to receive `keydown: Escape`. Windows normally blocks background processes from stealing the foreground, but a process that just received a `RegisterHotKey` hotkey (which `global-hotkey` uses on Windows) is allowed to call `SetForegroundWindow`. Pre-created windows plus `set_focus()` in the hotkey handler should work. Safety net: temporarily register `Escape` as a global shortcut while the overlay is up, and **always unregister it** on close or error, otherwise twomatch steals Esc system-wide. Also cancel on `blur` of all overlay windows, a second hotkey press, or right-click.
- **WebView2 transparency quirks.**
  - White flash on creation: create hidden, show on a `lens-ready` event (the existing `tooltip-ready` pattern). Tauri docs mention `no_redirection_bitmap` for the same purpose.
  - `html, body { background: transparent }` is mandatory. Paint the dim layer yourself (e.g. `rgba(0,0,0,.35)`, with the selection "hole" made by `box-shadow: 0 0 0 100vmax rgba(0,0,0,.35)` on the selection div).
  - Hit-testing of fully transparent pixels can vary with the composition path. Keep the overlay at alpha ≥ 0.01 everywhere so every pixel receives mouse events **[unverified, defensive]**.
  - Creation cost: a fresh WebView2 window takes on the order of 100–400 ms **[estimate]**. **Pre-create one hidden window per monitor** at startup or first use and reuse it. Recreate on monitor-topology changes (compare `available_monitors()` on each activation).
  - Background color alpha: Tauri docs say alpha in `background_color` is ignored on Windows for the window layer. Use `transparent(true)`, not `background_color`.
- **Click-through (`set_ignore_cursor_events`).** Useful for the *result* overlay, not for selection. Once enabled, the window gets no mouse events at all, so hover-to-show-original and click-to-dismiss stop working (tauri issue #9250; #11461 reports problems with child webviews). Recommendation: the result overlay is **interactive by default** (click outside the blocks / Esc / hotkey dismisses; hover a block to peek at the original; Ctrl+C copies the full translation). Offer an optional "pin" mode that switches to click-through and is dismissed via hotkey or timer.
- **Live-content race.** If the capture happens *after* selection, the content may have changed (video, scrolling), and the overlay itself must be excluded from capture. You can exclude it with `content_protected(true)`, which tao maps to `SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE)` **[verified tao source]**, Win10 2004+, falling back to WDA_MONITOR, which shows black. Or you can hide the window and wait for a DWM frame. **Capture-first avoids both problems** (§1.4).

### 1.3 Approach B: frozen-screenshot overlay

Capture every monitor at hotkey time, then show the image in an opaque fullscreen window per monitor and select on top of it. ShareX, Snipping Tool's "freeze" mode and PowerToys Text Extractor (which uses `CopyFromScreen` as the overlay background) work this way.

Pros:
- What you select is exactly what gets OCR'd.
- Transient UI (context menus, tooltips) is preserved, although it would vanish visually in mode A when the overlay takes focus.
- No transparency or compositor needed (works on X11 without a compositor and on Wayland).
- The translation is drawn over a static image, so the sampled background colours match exactly.

Cons:
- The image must get into the webview: a 4K RGBA frame is 33 MB. Options: a custom URI scheme (`register_asynchronous_uri_scheme_protocol`) serving an uncompressed BMP or fast JPEG; or a `tauri::ipc::Response` raw `ArrayBuffer` → `ImageData` → `<canvas>`. PNG encoding a 4K frame is likely 100+ ms **[estimate]**.
- Videos and animations appear frozen.
- On HDR displays the SDR-converted capture can look visibly different from the live screen.

### 1.4 Recommended hybrid: capture-first, two display modes

1. Hotkey → `xcap::Monitor::all()` → `capture_image()` for each monitor, stored in `Mutex<Option<FrozenCapture>>` (RAM only).
2. Show the pre-created overlay windows. In `transparent` mode they show only the dim layer and selection. In `frozen` mode they paint the captured image first.
3. On mouse-up, send the selection (monitor index + physical rect) to Rust, crop it from the frozen buffer, and run OCR → layout → DeepL.
4. Render the result in the same window. Selection and result share one window, so nothing has to be positioned again (important on Wayland).

Default: `transparent` on Windows and composited X11. Offer `frozen` as a setting (best for menus) and force it on Wayland and on non-composited X11.

### 1.5 Approach C: native Win32 layered window

A `WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW` window with `UpdateLayeredWindow` per-pixel alpha, drawn with Direct2D/DirectWrite (DirectWrite also handles text wrapping for fitting).

Pros: creation in a few ms, exact DPI control, no WebView memory.

Cons: several hundred lines of `unsafe` Win32 code; the renderer and text fitting must be rewritten per platform; it duplicates the existing HTML/CSS skill set.

**Use it only if pre-warmed WebView windows still miss latency targets.**

### 1.6 Linux concerns

**X11**
- Global capture (xcb) and window positioning work. `always_on_top` maps to `_NET_WM_STATE_ABOVE`.
- Transparent windows need a running compositing manager; without one the overlay is black. Detect `_NET_WM_CM_S<n>` ownership and fall back to `frozen`.
- X11 has a single global scale (`Xft.dpi`/`GDK_SCALE`). Mixed DPI is approximate.
- Per the Tauri docs, `cursor_position()` on X11 is relative to the leftmost monitor's top-left, not the primary monitor's. Normalise coordinates.

**Wayland**
- Clients cannot capture the screen freely, position their own top-level windows, set always-on-top, or receive global key events.
  - xdg-shell has no client positioning.
  - GTK developers call always-on-top "inherently insecure" on Wayland.
  - layer-shell (wlroots, KDE) is not available on GNOME/Mutter.
- **Capture options:**
  - `org.freedesktop.portal.Screenshot`. `interactive` (v2) asks the compositor to show its own UI. v3 adds a `target` option and an `AvailableTargets` bitmask (1 screen, 2 window, 4 area, 8 active window) **[verified spec]**; which compositors implement `target` is **[unverified]**.
  - **Critical limitation:** the portal returns only a `uri` to an image, **not the selected rectangle's coordinates**. Interactive area selection via the portal therefore cannot support an *in-place* overlay; it is usable only for a "list/tooltip" fallback. For in-place rendering, take a **non-interactive full-screen screenshot** and run twomatch's own selection UI in a fullscreen `frozen` window per output. Fullscreen on a chosen output *is* allowed on Wayland (`gtk_window_fullscreen_on_monitor`; tao `Fullscreen::Borderless(Some(monitor))`).
  - xcap 0.9.8 Wayland path, in order: GNOME `org.gnome.Shell.Screenshot.ScreenshotArea` → portal `Screenshot` with `interactive(false)` via ashpd → wlroots `zwlr_screencopy_v1` via `libwayshot-xcap` **[verified xcap source]**. No KDE-specific path (KDE goes through the portal). xcap marks Wayland as "available but not fully supported in some scenarios".
  - Permission dialogs: GNOME may ask once per app for non-interactive portal screenshots and remember the answer. KDE behaviour differs. **[unverified, test per DE]**
  - Fractional scaling: the portal image covers the whole logical desktop. Mapping it to outputs needs the output layout and scales from GDK. Expect off-by-scale bugs.
- **Hotkey:** `tauri-plugin-global-shortcut` sits on `global-hotkey`, which supports "Linux (X11 Only)" **[verified README]**. On Wayland use:
  - (a) the **GlobalShortcuts portal** via `ashpd` (KDE for years; GNOME since 48; Hyprland), or
  - (b) a CLI trigger: `twomatch --screen-translate` forwarded to the running instance by `tauri-plugin-single-instance`, bound by the user in their compositor's shortcut settings. Option (b) works everywhere and should be implemented regardless.
- Focus: compositors can refuse focus for windows that lack an xdg-activation token. A portal-triggered shortcut may provide one **[unverified]**. Fullscreen windows usually get focus.

---

## 2. Screen capture

### 2.1 Crate landscape (crates.io, checked 2026-10-18)

| Crate | Latest | Updated | Platforms / mechanism | Verdict |
|---|---|---|---|---|
| **xcap** | 0.9.8 | 2026-08-01 | Win (GDI BitBlt default; `wgc` feature = Windows.Graphics.Capture), macOS, X11 (xcb), Wayland (GNOME D-Bus → portal → wlroots screencopy) | **Use.** Active, ~1.2 M recent downloads. docs.rs build of 0.9.8 failed, so read the source. |
| screenshots | 0.8.10 | 2024-03 | — | Superseded ("Move to XCap"). Don't use. |
| windows-capture | 2.0.1 | 2026-08-08 | Windows only. WGC + DXGI Desktop Duplication, MIT | Good if xcap's WGC path is insufficient (HDR, border control, streaming). Oriented to continuous capture. |
| win-screenshot | 4.0.14 | 2025-11 | Windows only. GDI/PrintWindow (window or screen) | Small, fine, no advantage over xcap. |
| DXGI Desktop Duplication (raw `windows` crate) | — | — | Win8+. Per-output, needs D3D11 device. `DuplicateOutput1` with `R16G16B16A16_FLOAT` for HDR scRGB | Only for HDR-correct capture. Overkill for a still. |
| scrap | 0.5.0 | 2018-04 | — | Unmaintained. Don't use. |
| libwayshot | 0.9.0 | 2026-08-04 | wlroots `zwlr_screencopy_v1` | Only for wlroots compositors (Sway, Hyprland). xcap already embeds a fork. |
| ashpd | 0.13.13 | 2026-07-17 | xdg-desktop-portal (zbus): Screenshot, ScreenCast, GlobalShortcuts | **Use on Linux** for portal capture and Wayland hotkeys. |

### 2.2 xcap details relevant to us **[verified in xcap 0.9.8 source]**

- API: `Monitor::all()`, `Monitor::from_point(x,y)`, `x()/y()/width()/height()/scale_factor()/rotation()/is_primary()`, `capture_image() -> RgbaImage`, `capture_region(x: u32, y: u32, w: u32, h: u32)`. Region coordinates are **relative to the monitor**. Out-of-bounds regions return `InvalidCaptureRegion`, so clamp.
- Windows default backend: `BitBlt(SRCCOPY)` from `GetWindowDC(GetDesktopWindow())`. Monitor geometry comes from `DEVMODE` (`dmPosition`, `dmPelsWidth/Height`), which are physical pixels. `scale_factor` uses `GetDpiForMonitor / 96`.
- `wgc` feature: WGC via `CreateForMonitor`, with `SetIsBorderRequired(false)` (Win11 only; fails silently on older builds) and `SetIsCursorCaptureEnabled(false)`. Frame format is `B8G8R8A8UIntNormalized`, so there is no HDR float path. Backend selection is **compile-time only**; there is no runtime fallback.
- Linux: xcap *unconditionally* depends on `pipewire`, `zbus`, `xcb`, `libwayshot-xcap`. Linux builds need `libpipewire-0.3-dev libwayland-dev libegl-dev libdbus-1-dev libxcb1-dev libxrandr-dev libclang-dev`, even for X11-only use. Add them to CLAUDE.md's Linux build deps.
- xcap uses `windows = "0.62"` and `image = "0.25"`. Pin the same versions in twomatch to avoid duplicate crates.

### 2.3 Cross-cutting concerns

- **Physical vs logical:** keep everything in **physical pixels** in Rust (capture, OCR boxes, crop). Convert to CSS px only when emitting to the overlay (`css = physical / scale_factor`, per monitor).
- **HDR (Windows):** GDI and 8-bit WGC captures of an HDR desktop are OS-converted to SDR. They can look washed out or clipped (GStreamer d3d11screencapture discussions). For OCR this is usually harmless. In `frozen` mode the displayed image may visibly differ from the live screen; in `transparent` mode the sampled background colours may not match the live HDR rendering. Accept for MVP. The proper fix is DXGI `DuplicateOutput1` + FP16 + tone-mapping (windows-capture/raw DXGI).
- **Protected content:** DRM video and windows using `WDA_EXCLUDEFROMCAPTURE`/`WDA_MONITOR` capture as black or missing. If OCR finds no text, show "No text found (content may be protected)".
- **Permissions:**
  - Windows: none for GDI/WGC monitor capture from a desktop app.
  - X11: none.
  - Wayland: portal consent (see §1.6).
  - macOS (out of scope): Screen Recording TCC permission.
- **Performance:** a full-monitor GDI capture is typically tens of ms at 1080p–4K **[estimate]**. Capture all monitors in parallel threads if more than one.

---

## 3. OCR engines

### 3.1 Windows.Media.Ocr (WinRT, built into Windows 10+)

- API: `OcrEngine::TryCreateFromUserProfileLanguages()` / `TryCreateFromLanguage(Language)`, `AvailableRecognizerLanguages`, `IsLanguageSupported`, `MaxImageDimension`, `RecognizeAsync(SoftwareBitmap) -> OcrResult { Text, TextAngle, Lines[] }`. `OcrLine { Text, Words[] }`, `OcrWord { Text, BoundingRect }` **[verified Microsoft Learn]**.
- **`OcrLine` has no bounding rect.** Compute it as the union of its words' rects. There are **no confidence scores** and **no paragraph/block structure**.
- `OcrWord.BoundingRect` is in image pixels when `TextAngle` is 0. When `TextAngle` is set, the coordinates refer to the *rotated* (deskewed) image and must be rotated back.
- **`MaxImageDimension` = 10000 on this dev machine** **[verified via PowerShell WinRT, Win11 26200]**. Downscale or tile above that. Relevant when upscaling.
- **One recognizer language per engine instance.** There is no automatic script detection. A `pl` or `en` engine reads Latin text in most languages, but CJK needs a `ja`, `zh-Hans/Hant` or `ko` engine, and Cyrillic needs `ru`/`sr-Cyrl` (etc.).
  - Installed here: `en-US, pl, ru` **[verified]**.
  - OCR packs are language Features-on-Demand (`Language.OCR~~~xx-XX~0.0.1.0`). They install through Settings → Time & Language → Language (Win11 lets standard users add language FODs) or `Add-WindowsCapability -Online -Name "Language.OCR~~~ja-JP~0.0.1.0"` (admin).
  - Windows OCR covers about 25 languages (2016 count).
- **No Ukrainian recognizer.** No Microsoft source lists a `Language.OCR~~~uk-UA` capability. Developer write-ups (e.g. ittrip.xyz) say `TryCreateFromLanguage("uk-UA")` returns null and there is no way to add one. Microsoft's PowerToys docs say languages missing from the OCR capability query are "not supported by OCR". One third-party PowerToys mirror (Mintlify) claims Ukrainian support. It is not backed by Microsoft and contradicts the rest, so it is discounted. **Treat Ukrainian as unsupported by Windows.Media.Ocr.**
  - Final confirmation needs an elevated `Get-WindowsCapability -Online -Name "Language.OCR*"` (or adding Ukrainian in Settings and checking for an "Optical character recognition" feature). Elevation was not available during this research.
- Rust: `windows` crate 0.62 (latest 0.62.2), features `Media_Ocr`, `Graphics_Imaging`, `Globalization`, `Foundation`, `Foundation_Collections`, `Storage_Streams` (build an `IBuffer` via `DataWriter`, then `SoftwareBitmap::CreateCopyFromBuffer(buf, BitmapPixelFormat::Bgra8, w, h)`).
  - Threading: the prototype (windows 0.61) calls `IAsyncOperation::get()` from a `spawn_blocking` thread **without explicit COM init, and it works**. That is consistent with the process-wide implicit MTA. Calling `RoInitialize(RO_INIT_MULTITHREADED)` (or `CoIncrementMTAUsage`) once per worker thread is a harmless safeguard. Never block the tao main (STA) thread.
  - **Align on `windows` 0.62.** xcap 0.9.8 already depends on 0.62, so the prototype's 0.61 compiles a second copy of the crate.
  - Cache `OcrEngine` instances per language. Instances are agile, so several recognizers can run **in parallel** on separate blocking threads.
- **Small UI text:** accuracy drops on 9–12 px UI fonts (Microsoft's own docs say "proof read the output"; the UiPath forum and others report it). **Upscale before OCR:** if the median word height is under ~20 px, resample ×2 (Lanczos3/CatmullRom from `image`). Optionally run the OCR twice (1× and 2×) and keep the result with more words. Divide boxes by the factor afterwards. **[estimate: tune in prototype]**
- Latency: typically ~50–300 ms per recognizer run for a screen region on a modern CPU **[estimate]**. Prototype measurement below.
- Prior art: PowerToys Text Extractor and Text Grab both use this engine.

#### 3.1.1 Prototype findings (coordinator, 2026-10-18)

- Installed recognizers on the dev machine: `en-US, pl, ru` (matches the PowerShell check above).
- `TryCreateFromUserProfileLanguages()` picked `pl`. On a Ukrainian Discord screenshot it produced garbage ("3BYK Ha pi3Hux rilY'UJHVIKax"): Cyrillic read as Latin look-alikes.
- **Multi-recognizer workaround.** The prototype runs every installed recognizer on the same `SoftwareBitmap`. For each area it picks the best line by a text-plausibility score (penalising digit/letter mixes, mixed scripts and stray symbols) and maps Latin look-alikes to Cyrillic. This fixed most lines by selecting `ru` output, **but**:
  - the `ru` recognizer **silently drops** Ukrainian words it cannot read (e.g. "різних"/"різний" vanished);
  - it **misreads Ukrainian-only letters**: є→€, ї→т, і→Latin i.

  Conclusion: script detection plus picking among Windows recognizers works for scripts Windows supports. **It cannot recover Ukrainian.** Words that are dropped can't be fixed by post-processing, so Ukrainian needs a real `uk` model.
- **Timing (debug build):** ~0.7–0.85 s for 3 recognizer runs on a ~1170×225 selection upscaled 2× (≈2340×450). Release builds and running the recognizers in parallel should bring this well under the budget, but measure it. Running all recognizers every time does not scale as more packs are installed. Prefer this order: detect the script first (one fast run plus a Unicode-script histogram, or a cheap Tier-2 detection pass), then run only the matching engine.
- Capture: `xcap 0.9.8` `Monitor::from_point` + `capture_image` works on Windows.
- Already implemented: grouping OCR lines into paragraphs and one batched DeepL request (`text` array, ≤50 per request), consistent with §4–§5.
- Not suitable as a baseline: the Windows App SDK `TextRecognizer` (Windows AI APIs). It is NPU-only (Copilot+ PCs), and its release status needs checking.

### 3.2 Tesseract

- Crates: `tesseract-rs` 0.4.0 (2026-07-31, MIT, optional built-in compilation of Tesseract and Leptonica). `leptess` 0.14.0 has been stale since 2023-02.
- Tesseract itself is Apache-2.0, as are its traineddata files. `tessdata_fast` models are a few MB per language (**`ukr.traineddata` = 3,825,102 bytes [verified GitHub API]**); `tessdata_best` is larger. Covers 100+ languages including `pol`, `ukr`, `rus`, `chi_sim`, `jpn`, `kor`, plus vertical variants. Multiple languages load in one pass (`ukr+eng+pol`), so mixed Cyrillic/Latin UI text works without choosing an engine per line.
- Weaknesses: screenshots with coloured or anti-aliased UI text need binarization and upscaling. Building the C++ libraries on Windows is painful. Generally the slowest to get good results on UI text.
- Best role: **Linux fallback via system packages** (`tesseract-ocr`, `tesseract-ocr-pol`, `-ukr`, …), linking dynamically. No bundling.

### 3.3 PaddleOCR / ONNX in Rust

- `oar-ocr` 0.10.0 (2026-10-03, Apache-2.0): a PP-OCR (v5/v6) detection + recognition pipeline on ONNX Runtime via `ort`. `ort` is still `2.0.0-rc.14` (no stable 2.x). Models are loaded from files or memory, with auto-download available.
- Coverage: PP-OCRv5 handles Chinese, English and Japanese in one model, and has language-family recognizers. **Ukrainian is covered by `eslav_PP-OCRv5_mobile_rec` (Russian, Belarusian, Ukrainian, English) and `cyrillic_PP-OCRv5_mobile_rec` (30+ Cyrillic languages + English)** **[verified paddleocr.ai]**. The eslav mobile model is ~14 MB (PaddleX docs) and the general mobile recognizer ~16 MB. Also Latin (incl. Polish), Korean, and others. It gives line polygons plus **confidence scores** (which Windows OCR lacks) and is robust on screenshots.
- Cost: ONNX Runtime shared library ~10–20 MB plus models ~5–20 MB (mobile) or ~100 MB (server) **[estimate]**. CPU latency is 100s of ms to seconds depending on model and region size.
- `ocrs` 0.13.1 (2026-09-13, MIT/Apache, pure-Rust `rten` runtime): easy to build and WASM-capable, but **Latin alphabet only** and self-described early preview. Fine for Latin-only Linux, not for CJK or Cyrillic.

### 3.4 Cloud options (opt-in only)

- **DeepL does not offer a text OCR API.** Correction to a common assumption: DeepL's *document* translation API accepts `jpeg/jpg/png` (beta, ≤3 MB) and returns a **translated image** **[verified developers.deepl.com]**. It is asynchronous (upload → poll → download) and returns no text or boxes. That means no history, no copy, no custom rendering, and latency of several seconds. Not suitable for the main flow. Possibly an experimental "let DeepL render it" mode.
- Google Cloud Vision `TEXT_DETECTION`: first 1,000 units/month free, then $1.50 per 1,000 **[verified cloud.google.com pricing]**. Excellent multilingual and CJK accuracy, word/paragraph/block hierarchy.
- Azure AI Vision Read: per-1,000-transaction pricing with a free tier (exact figures not retrieved). Good layout output.
- Both send **screenshots** off-device, which conflicts with twomatch's local-data promise. Off by default, explicit opt-in, own API key.

### 3.5 Comparison and recommendation

| Engine | Accuracy (UI text) | CJK | PL / UK | Latency | Bundle | Platforms |
|---|---|---|---|---|---|---|
| Windows.Media.Ocr | Good (with upscaling) | Yes, if pack installed; must choose language | PL yes; **UK no** (ru drops and misreads words; see §3.1.1) | Low per run (×N recognizers) | 0 | Windows |
| PP-OCR (`oar-ocr`) | Very good | Excellent | Yes (Latin / Cyrillic models) | Medium | 25–120 MB | All |
| Tesseract | Fair (needs preprocessing) | OK | Yes | Medium | System pkg / ~5 MB per lang | All |
| ocrs | Fair (preview) | No | PL yes / UK no | Medium | ~10 MB | All |
| Google / Azure | Excellent | Excellent | Yes | Network | 0 | All (privacy cost) |

**Recommendation (revised after the prototype findings).** Ukrainian, and any script without a Windows recognizer, drives the engine choice. A Windows-OCR-only MVP would fail on one of the app's three target languages whenever it appears as the *source*.

- **Tier 1, Windows.Media.Ocr.** Used for scripts with an installed recognizer: Latin via `pl`/`en`, CJK via `ja`/`zh`/`ko` when installed. Keep the prototype's plausibility scorer, but use it to choose a script and engine, not as the final answer for Cyrillic.
- **Tier 2, Ukrainian-capable engine, part of the Windows MVP.** Two candidates; pick one after an accuracy and latency bake-off on the Discord/UI fixture set:
  - **Tesseract** (`tesseract-rs`, statically built) with `ukr+eng` (+`rus`, `pol`). About 4 MB per language. Smallest, Apache-2.0, multi-language in one pass. Weaker on small anti-aliased UI text; needs ×2–3 upscale and binarization. The C/C++ build on Windows is the main cost.
  - **PP-OCRv5** (`oar-ocr` + `ort`) with `eslav` (or `cyrillic`) rec + mobile det. About 14 MB model + ~10–20 MB ONNX Runtime **[estimate]**. Better accuracy on screenshots and gives confidence scores. The same stack covers CJK and Linux later. `ort` is still RC.
  - Leaning: **PP-OCRv5** if its size and latency are acceptable, because one engine then serves Ukrainian, CJK fallback and Linux. Otherwise Tesseract. Either way, download models on first use into `~/.config/twomatch/models` (keeps the installer small) or ship `ukr`/`eslav` by default because it is a target language.
- **Routing.**
  1. Run Tier 1 with the profile language (Latin).
  2. If the Unicode-script histogram or plausibility score indicates Cyrillic (Latin look-alike density, mixed-script tokens like "pi3Hux"), or the user set `screen_ocr_language = "uk"`, rerun the region with Tier 2.
  3. Language hint: if `target_lang` ≠ `UK` and the user reads Ukrainian content often, a setting "Always use Tier 2 for Cyrillic" skips the Windows `ru` pass entirely.
- **Linux:** Tier 2 is the only engine (PP-OCR, or system Tesseract via distro packages).
- **Cloud (Google Vision / Azure Read):** opt-in Tier 3 only.
- Define an `OcrBackend` trait so engines are swappable:

```rust
pub struct OcrWord { pub text: String, pub rect: RectF }   // physical px in the cropped image
pub struct OcrLine { pub words: Vec<OcrWord>, pub rect: RectF }
pub struct OcrPage { pub lines: Vec<OcrLine>, pub angle_deg: f32, pub lang_hint: Option<String> }
pub trait OcrBackend: Send + Sync { fn recognize(&self, img: &RgbaImage, lang: Option<&str>) -> Result<OcrPage, String>; }
```

---

## 4. Layout reconstruction

Implement this in a pure-Rust `layout.rs` (unit-testable with JSON fixtures exported from the prototype).

1. **Normalise.** Undo the upscale factor. If `|angle| > 1°`, rotate boxes back around the image centre. Compute line rects as unions of word rects, and record per-line `h = median(word height)`.
2. **Split lines at column gaps.** Windows OCR may merge items across table or menu columns. Split a line where the inter-word gap exceeds ~2.5 × median character width (≈ `h × 0.5`).
3. **Group segments into blocks (paragraphs)**, in reading order (top→bottom, then left→right). Segment *B* joins the block ending with *A* if:
   - the vertical gap `B.top − A.bottom < 0.8 × h`;
   - the line heights are similar (`0.75 < hB/hA < 1.33`);
   - they overlap horizontally, or their left edges align within `1.5 × h`;
   - no other segment lies between them.

   Single-word UI labels end up as their own blocks.
4. **Build block text.** Join lines with spaces. A line ending in `-` followed by a lowercase start is joined without a space and without the hyphen. For CJK source, join without spaces.
5. **Translate** (see §5). One DeepL `text` item per block, order preserved.
6. **Cover the original.** For each *line* rect, inflated by ~2 px, sample the **background colour** from a 2–4 px ring outside the rect in the frozen capture (median per channel, or the mode of 4-bit-quantised colours). For the **text colour**, run 2-means on the pixels inside the rect and take the cluster farthest from the background. If contrast is below 4.5:1, use black or white. On gradients or images, fall back to a semi-opaque fill plus `backdrop-filter: blur(6px)`.
7. **Fit the text** (frontend, DOM measurement). Each block becomes an absolutely positioned `div` at `rect / scale_factor` (CSS px).
   - Start at `font-size ≈ 0.8 × original line height` and `line-height = original line pitch`.
   - Binary-search the font size down to `max(9px, 0.6 × start)` until `scrollHeight ≤ height` and `scrollWidth ≤ width`.
   - If it still overflows, grow the box right or down into empty space (no overlap with other blocks; stay inside the selection), then allow overflow with a "…" and show the full text on hover.
   - Expect expansion: EN→PL typically +20–30% (localisation rule of thumb); CJK→Latin can be 2–3× wider per glyph area.
   - Fonts: targets PL, EN, UK are Latin plus Cyrillic, all covered by Segoe UI (Windows) and DejaVu/Noto Sans (Linux). Prefer a font close to the original's weight; detect bold from stroke-width heuristics later.
8. **Rotated or vertical text.**
   - MVP: rotated blocks get a CSS `transform: rotate(angle)` from `TextAngle`.
   - Vertical CJK (tall, narrow line rects of single glyphs) is out of MVP scope: render horizontally inside the block rect or route to list mode.
9. **List mode fallback.** If there are more than N blocks, overlapping boxes, or fitting failures, show a side panel (original → translation) instead of, or in addition to, the in-place overlay.

---

## 5. DeepL specifics **[verified developers.deepl.com, 2026-10]**

- **Batching:** `text` is an array; translations come back **in request order**, each with its own `detected_source_language`. The current docs give **no maximum count**, only a **128 KiB total request size** (HTTP 413 above it) and a 16 KiB header limit. Older docs capped it at 50 texts per request, so chunk at ≤50 items and ≤100 KiB to be safe, and run chunks concurrently.
- **Context:** the `context` parameter is **not billed**. Passing the whole region's text (or neighbouring blocks) as context improves short UI labels. It applies to every text in the request.
- **Line structure:** `tag_handling: "xml"` / `"html"` exists, and `tag_handling_version: "v2"` (Oct 2025) is an improved algorithm. An alternative to the array is a single text like `<b i="0">…</b><b i="1">…</b>`, which gives cross-block sentence context while keeping the mapping. Risk: DeepL may move content between tags. Use the plain array for MVP and experiment with XML for list-like regions.
- `split_sentences`: default `1` (punctuation + newlines). Joining block lines with spaces (§4.4) avoids mid-sentence splits. `nonewlines` is the html default.
- `model_type`: `quality_optimized | prefer_quality_optimized | latency_optimized`. Try `latency_optimized` for this interactive use. Availability on Free keys is **[unverified]**.
- **Quota:** Free = 500,000 characters/month (counted as source code points, including when source = target). HTTP **456** means quota exhausted; don't retry. **429/5xx**: retry with exponential backoff. A full-screen region can hold 3–5k characters, so enforce a per-capture cap (e.g. 5,000 characters, with confirmation above it) and show `/v2/usage`.
- **Latency:** typically a few hundred ms per request **[estimate]**. The current `deepl.rs` builds a new `reqwest::Client` per call, which pays TLS and connection setup each time. Store one `Client` in app state.
- Add an in-memory LRU cache keyed on `(text, target_lang)` so re-capturing the same UI doesn't re-bill.

Proposed `deepl.rs` addition:

```rust
pub async fn translate_batch(client: &Client, api_key: &str, texts: &[String], target_lang: &str,
                             context: Option<&str>) -> Result<Vec<TranslateResult>, String>
```

The existing `translate()` can become a one-element wrapper. The request struct already uses `text: Vec<String>`.

---

## 6. Integration with this codebase

### 6.1 Config (`config.rs`)

Add these fields with `#[serde(default…)]` so existing TOML files keep loading:

| Field | Type / default | Notes |
|---|---|---|
| `hotkey_screen_translate` | `Option<String>`, default `Some("Alt+Shift+S")` | Avoid `Win+Shift+S` (Snipping Tool). |
| `screen_display_mode` | `"auto" \| "transparent" \| "frozen"` = `"auto"` | auto = transparent on Win/X11+compositor, frozen otherwise |
| `screen_ocr_engine` | `"auto" \| "windows" \| "paddle" \| "tesseract"` = `"auto"` | |
| `screen_ocr_language` | `"auto"` or BCP-47 (e.g. `"ja"`) | Windows engine selection |
| `screen_ocr_upscale` | `"auto"` or float | |
| `screen_max_chars` | `u32` = 5000 | quota guard |
| `screen_save_history` | `bool` = true | |
| `screen_result_dismiss` | `"click" \| "timeout" \| "pin"` | |

Also:
- Update `default_config_contents()` and `config.example.toml`.
- **The literal `AppConfig { … }` fallback in `main()` (main.rs:494) must get the new fields, or it won't compile.** Consider `impl Default for AppConfig`.
- Update settings.html/js with the fields and validation.

### 6.2 Hotkeys (`main.rs`)

- Add a branch to the `with_handler` closure (main.rs:539–571) that calls `screen_translate::start(app)`.
- `save_config_cmd` repeats its "unregister all → re-register old" rollback block four times. Adding a fourth hotkey makes this worse, so refactor first into a `fn register_shortcuts(gs, &AppConfig) -> Result<(), String>` and call it with the old config on failure.
- Also check that the new hotkey doesn't collide with the existing three.
- Linux Wayland: add a `--screen-translate` CLI path via `tauri-plugin-single-instance`, and later `ashpd` GlobalShortcuts.

### 6.3 New modules

```
src-tauri/src/screen_translate/
  mod.rs        // orchestration: start(), commands lens_select / lens_cancel, FrozenCapture state
  capture.rs    // Capturer trait; xcap impl; (linux) ashpd portal impl
  ocr/mod.rs    // OcrBackend trait + engine selection
  ocr/windows.rs   #[cfg(windows)]
  ocr/paddle.rs    #[cfg(feature = "ocr-paddle")]
  ocr/tesseract.rs #[cfg(feature = "ocr-tesseract")]
  layout.rs     // pure functions + tests
  colors.rs     // background/text colour sampling
src/lens.html, lens.js, lens.css   // selection + result overlay (one window per monitor)
```

Events and commands, following the CLAUDE.md protocol table:

| Name | Kind | Direction | Payload |
|---|---|---|---|
| `lens-ready` | event | Frontend → Rust | `{ monitor }` |
| `lens-start` | event | Rust → Frontend | `{ mode, monitor, scale_factor, frozen_url? }` |
| `lens_select` | command | Frontend → Rust | `{ monitor, x, y, w, h }` (physical px) |
| `lens-result` | event | Rust → Frontend | `{ blocks: [{ rect_css, lines: [{ rect_css, bg, fg }], source, translation, lang }], detected_lang, error? }` |
| `lens_close` | command | Frontend → Rust | — |

Emit `lens-progress` (`capturing | ocr | translating`) so the overlay can show a spinner inside the selection.

### 6.4 Capabilities (`capabilities/default.json`)

- The current capability applies to `"windows": ["*"]`, so new `lens-*` windows inherit **clipboard read/write and window creation**. For least privilege, add a separate `lens` capability scoped to `"windows": ["lens-*"]` and remove `"*"` in favour of explicit labels.
- Keep window manipulation in Rust commands; then no extra JS permissions are needed. If JS calls window APIs directly, add `core:window:allow-set-ignore-cursor-events`, `core:window:allow-set-fullscreen`, `core:window:allow-set-always-on-top` as needed.
- Custom app commands (`lens_select`, …) need no plugin permissions.

### 6.5 Cargo (`src-tauri/Cargo.toml`)

```toml
[dependencies]
xcap  = "0.9"                                    # brings windows 0.62 / image 0.25
image = { version = "0.25", default-features = false, features = ["png", "jpeg"] }
tauri-plugin-single-instance = "2"               # CLI trigger (Wayland), also prevents double tray
lru = "0.12"                                     # translation cache (optional)

[target.'cfg(windows)'.dependencies]
windows = { version = "0.62", features = [
  "Foundation", "Foundation_Collections", "Globalization",
  "Graphics_Imaging", "Media_Ocr", "Storage_Streams", "Win32_System_WinRT",
] }

[target.'cfg(target_os = "linux")'.dependencies]
ashpd = { version = "0.13", optional = true }    # portal screenshot + GlobalShortcuts

[dependencies.oar-ocr]
version = "0.10"
optional = true

[dependencies.tesseract-rs]
version = "0.4"
optional = true

[features]
default = ["custom-protocol"]
custom-protocol = ["tauri/custom-protocol"]
ocr-paddle = ["dep:oar-ocr"]
ocr-tesseract = ["dep:tesseract-rs"]
wayland-portal = ["dep:ashpd"]
xcap-wgc = ["xcap/wgc"]                          # try WGC instead of GDI
```

Because Ukrainian OCR needs Tier 2 (§3.5), whichever of `ocr-paddle` / `ocr-tesseract` wins the bake-off should go into the **default feature set for Windows and Linux release builds**. The features exist for dev-build speed and for packagers, not to make Ukrainian optional. The prototype's `windows = "0.61"` should be bumped to `0.62` to match xcap.

Note: the project is on Tauri 2.x. `tauri-plugin-global-shortcut` already has `3.0.0-alpha.3` on crates.io (2026-10-14); stay on `"2"`.

### 6.6 History (`history.rs`)

- Save **one row per capture**: `source_text` = blocks joined by `\n\n`, `translated_text` likewise, `source_lang` = the most frequent `detected_source_language`.
- Optional migration: `ALTER TABLE translations ADD COLUMN origin TEXT NOT NULL DEFAULT 'clipboard'` ('clipboard' | 'manual' | 'screen'), so the History window can show an icon or filter.
- **Never store the screenshot.**

### 6.7 Privacy

- The frozen capture lives in RAM and is dropped on overlay close.
- On the Wayland portal path, xcap reads and deletes the portal's temp file. Verify the deletion.
- Only OCR text is sent to DeepL. Say this in the settings UI.
- Don't log OCR text at `info` level.
- Cloud OCR, if ever added, is opt-in with a clear warning that images leave the device.

### 6.8 Existing bug surfaced by this feature

`main.rs:206` and `main.rs:214` slice log text with `&text[..text.len().min(80)]`. That is a *byte* index, so it **panics when byte 80 falls inside a multi-byte UTF-8 character** (Polish diacritics, Cyrillic, CJK). The panic kills the spawned task, and the tooltip stays on "Translating…". Screen OCR will produce much more non-ASCII text. Fix it before reusing that logging pattern (e.g. `text.chars().take(80).collect::<String>()`).

---

## 7. Non-functional targets (to validate in the prototype)

| Metric | Target |
|---|---|
| Hotkey → overlay visible (pre-warmed) | ≤ 150 ms |
| Mouse-up → translated overlay (typical 300–800 chars) | ≤ 1.5 s (capture crop ~0, OCR ≤ 400 ms, DeepL ≤ 800 ms) |
| Memory while active | ≤ 150 MB extra on a 2×4K setup |
| Idle cost of pre-warmed overlays | measure; if > 50 MB, create lazily on first use and keep |

---

## 8. Risks and open questions

1. **Ukrainian OCR on Windows (key risk, effectively confirmed).** No `uk-UA` recognizer exists per all credible sources. The prototype showed the `ru` substitute silently dropping words and misreading є/ї/і. **Mitigation: a Tier 2 engine (Tesseract `ukr` or PP-OCRv5 `eslav`) in the Windows MVP.** Remaining check: elevated `Get-WindowsCapability -Online -Name "Language.OCR*"` on a clean Win11 to close the question formally. The same applies to any other script Windows lacks (e.g. Belarusian, Kazakh, Hebrew, Thai, Hindi).
2. **Windows OCR language choice and latency.** There is no script detection and no confidence scores. Running every installed recognizer costs ~0.7–0.85 s for 3 runs in a debug build and grows with each installed pack. Mitigate with script detection first, then a single targeted run, recognizers in parallel, and a release build. Open UX question: offer a per-capture language override on the overlay (small dropdown or a hotkey to "re-OCR as Ukrainian/Japanese/…")?
2a. **Tier 2 packaging.** Static Tesseract build on Windows (MSVC) or shipping ONNX Runtime DLLs next to the exe, and the effect on installer size and code signing. Decide between bundling and on-demand download (download needs a trustworthy host and checksums).
3. **WebView2 transparent-window behaviour.** Hit-testing of transparent pixels, the white flash, and z-order versus the taskbar or other topmost windows (Task Manager "always on top", games). Test on Win10 22H2 and Win11 24H2+.
4. **Foreground or focus refusal** in edge cases (fullscreen games, UAC prompts, elevated windows: a non-elevated overlay cannot receive input over elevated apps under UIPI, but capture still works).
5. **HDR colour mismatch** in both display modes.
6. **Mixed DPI and monitor hot-plug** while overlays are pre-warmed.
7. **Layout heuristics** on dense UIs (tables, code editors, chat apps). Thresholds need a fixture corpus. Collect 30–50 screenshots (EN/DE/JA/ZH UI, web pages, PDFs, games).
8. **DeepL quota burn** from large regions, and the risk of XML tag reordering if that path is used.
9. **Linux build weight:** xcap pulls PipeWire, Wayland, EGL and D-Bus dev packages even for X11.
10. **Wayland fragmentation:**
    - GNOME (D-Bus Shell screenshot works; portal consent; no layer-shell).
    - KDE (portal; layer-shell available; GlobalShortcuts portal).
    - wlroots (screencopy; layer-shell; xdg-desktop-portal-wlr).
    - Portal v3 `target` support, fractional scaling mapping, and activation tokens for focus are all **[unverified]**.
11. **`ort` 2.0 still at release candidate**. ONNX Runtime adds DLL/SO packaging work, especially for AppImage/.deb.
12. Open product question: should the result overlay **replace** the original (Lens style), or show translation **below or next to** each block? Offer a toggle (hold Alt to peek at the original).

---

## 9. Phased implementation plan

**Phase 0: Prototype (in progress)**
- Transparent overlay + xcap + Windows OCR + DeepL, single monitor.
- Add capture-first, physical-pixel plumbing and timing logs per stage.
- Export OCR JSON fixtures for `layout.rs` tests.
- Decide on transparent vs frozen default after measuring latency and UX with menus.

**Phase 1: Windows MVP**
- Config fields, settings UI, hotkey registration refactor, fix of the UTF-8 slicing bug.
- Pre-warmed overlay per monitor; mixed-DPI correct; Esc / blur / right-click cancel.
- `Windows.Media.Ocr` (Tier 1) on blocking threads, run in parallel; engine cache; auto upscale; script detection; language selection (`auto` + manual override).
- **Tier 2 Ukrainian-capable engine** (Tesseract `ukr+eng` or PP-OCRv5 `eslav`; decided by a bake-off on the prototype's fixtures, including the Discord screenshot) with automatic routing for Cyrillic.
- Layout v1 (blocks, reflow, colour sampling, font fit); list-mode fallback.
- DeepL `translate_batch` with shared `Client`, `context`, chunking, 456/429 handling, char cap, LRU cache.
- One history row per capture (+ optional `origin` column).
- Separate `lens` capability; privacy text in settings.
- Tests: `layout.rs` and `colors.rs` unit tests on fixtures; config back-compat test (old TOML without new fields).

**Phase 2: Linux X11**
- xcap X11 capture; compositor detection → `frozen` fallback; X11 cursor-origin normalisation.
- OCR: Tesseract (system lib) and/or `oar-ocr` behind features; models downloaded on demand.
- Update CLAUDE.md build deps (PipeWire, Wayland, EGL, D-Bus, clang dev packages).

**Phase 3: Linux Wayland**
- `tauri-plugin-single-instance` + `--screen-translate` CLI trigger (document compositor keybinding).
- `ashpd` GlobalShortcuts portal (GNOME 48+, KDE, Hyprland).
- Capture via xcap's Wayland chain or `ashpd` Screenshot (non-interactive); always `frozen` fullscreen window per output; fractional-scale mapping.
- Optional: layer-shell on KDE/wlroots for a true overlay; interactive-portal "list mode" as last resort.

**Phase 4: Quality and extras**
- PP-OCR for CJK on machines without CJK Windows packs (if Tier 2 chose Tesseract in Phase 1); rotated text; vertical CJK; bold/size heuristics.
- DXGI FP16 HDR capture; DeepL XML/tag mode experiments; opt-in cloud OCR; "copy translation" / "translate again to …" actions on the overlay.

---

## 10. Sources

Tauri / WebView:
- Tauri `WebviewWindowBuilder` (2.12.4): https://docs.rs/tauri/latest/tauri/webview/struct.WebviewWindowBuilder.html
- Tauri `WebviewWindow` (set_ignore_cursor_events, set_content_protected, cursor_position notes): https://docs.rs/tauri/latest/tauri/webview/struct.WebviewWindow.html
- Click-through limitation: https://github.com/tauri-apps/tauri/issues/9250 and https://github.com/tauri-apps/tauri/issues/11461
- Transparency / white background history: https://github.com/tauri-apps/tauri/issues/1564, https://github.com/tauri-apps/tauri/issues/13415
- Local crate sources read: tao 0.34.8 (`set_content_protection` → `WDA_EXCLUDEFROMCAPTURE`; PMv2 DPI awareness), wry 0.54.4 (transparent → WebView2 background (0,0,0,0)), xcap 0.9.8 (`gdi.rs`, `wgc.rs`, `capture.rs`, `linux/wayland_capture.rs`)
- global-hotkey ("Linux (X11 Only)"): https://github.com/tauri-apps/global-hotkey
- Tauri pattern write-up (xcap + selection window): https://sspai.com/post/99755
- PowerToys Text Extractor: https://learn.microsoft.com/en-us/windows/powertoys/text-extractor, https://www.mintlify.com/microsoft/powertoys/utilities/text-extractor

Capture:
- xcap: https://github.com/nashaofu/xcap, https://crates.io/crates/xcap
- screenshots (superseded): https://crates.io/crates/screenshots
- windows-capture: https://github.com/NiiightmareXD/windows-capture, https://crates.io/crates/windows-capture
- win-screenshot: https://crates.io/crates/win-screenshot ; scrap: https://crates.io/crates/scrap ; libwayshot: https://crates.io/crates/libwayshot ; ashpd: https://crates.io/crates/ashpd
- SetWindowDisplayAffinity: https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-setwindowdisplayaffinity
- HDR capture colour (DXGI DuplicateOutput1 / FP16): https://gitlab.freedesktop.org/gstreamer/gstreamer/-/merge_requests/5671
- XDG Screenshot portal: https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.Screenshot.html
- Wayland always-on-top / positioning: https://discourse.gnome.org/t/gtk4-and-set-keep-above-and-other-similar-apis-that-used-to-be-tied-to-x11/12447, https://gitlab.freedesktop.org/wayland/wayland/-/issues/305
- Wayland global shortcuts: https://github.com/flatpak/xdg-desktop-portal/issues/624

OCR:
- OcrEngine: https://learn.microsoft.com/en-us/uwp/api/windows.media.ocr.ocrengine
- OcrLine (no BoundingRect): https://learn.microsoft.com/en-us/uwp/api/windows.media.ocr.ocrline
- OcrWord.BoundingRect / TextAngle: https://learn.microsoft.com/en-us/uwp/api/Windows.Media.Ocr.OcrWord
- windows-rs OcrEngine: https://microsoft.github.io/windows-docs-rs/doc/windows/Media/Ocr/struct.OcrEngine.html
- Language FODs (OCR capability naming): https://learn.microsoft.com/en-us/windows-hardware/manufacture/desktop/features-on-demand-language-fod
- Language pack install via Add-WindowsCapability: https://pypi.org/project/winocr/0.0.11 ; 25-language count: https://ocr.space/blog/2016/02/microsoft-updates-free-ocr-library
- Windows AI TextRecognizer (NPU): https://learn.microsoft.com/windows/ai/apis/text-recognition
- Ukrainian unsupported by Windows.Media.Ocr: https://en.ittrip.xyz/c-sharp/uwp-ukrainian-ocr ; PowerToys "not supported by OCR" guidance: https://learn.microsoft.com/windows/powertoys/text-extractor ; contrary (discounted) claim: https://www.mintlify.com/microsoft/powertoys/utilities/text-extractor
- Tesseract `ukr.traineddata` (fast, 3.8 MB, Apache-2.0): https://github.com/tesseract-ocr/tessdata_fast
- PP-OCRv5 multilingual models (eslav / cyrillic incl. Ukrainian): https://www.paddleocr.ai/main/en/version3.x/algorithm/PP-OCRv5/PP-OCRv5_multi_languages.html ; model sizes: https://paddlepaddle.github.io/PaddleX/3.1/en/module_usage/tutorials/ocr_modules/text_recognition.html
- ocrs: https://github.com/robertknight/ocrs ; oar-ocr: https://docs.rs/crate/oar-ocr ; ort: https://crates.io/crates/ort
- tesseract-rs: https://crates.io/crates/tesseract-rs ; leptess: https://crates.io/crates/leptess
- OCR comparisons (indicative only): https://codesota.com/ocr/paddleocr-vs-tesseract, https://arxiv.org/pdf/2603.17357
- Google Cloud Vision pricing: https://cloud.google.com/vision/pricing ; Azure AI Vision pricing: https://azure.microsoft.com/pricing/details/computer-vision/

DeepL:
- Translate API reference: https://developers.deepl.com/api-reference/translate
- Usage and limits: https://developers.deepl.com/docs/resources/usage-limits
- Document translation (image beta): https://developers.deepl.com/api-reference/document ; https://support.deepl.com/hc/articles/24657655145372
- API Free (500k chars/month): https://support.deepl.com/hc/en-us/articles/360021200939-DeepL-API-Free
