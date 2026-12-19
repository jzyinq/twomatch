# twomatch — Project Guide

## Overview

Cross-platform clipboard translation app built with **Tauri v2**. Runs as a system tray daemon with three main interfaces:

1. **Tooltip** — floating window near cursor showing instant clipboard translation via global hotkey
2. **Manual Translation Window (Composer)** — dedicated interface for manual text input with live translation
3. **Settings Window** — GUI for managing configuration without editing TOML
4. **History Window** — browsable list of recent translations (SQLite)

Uses DeepL API for translation. Detects source language automatically. All user data stored locally.

## Architecture

### Multi-Window Flow

```
┌─ Tooltip Translation (hotkey, default Alt+Shift+Y)
│   → Read clipboard → DeepL API → Show tooltip with result → Auto-dismiss
│
├─ Manual Translation (hotkey_manual_translate, e.g. Alt+Shift+T)
│   → Open composer window → Type/paste text → Live translation → Save to history
│
├─ Settings (click tray icon or menu)
│   → Load config from TOML → Edit in GUI → Save back to TOML
│
└─ History (link from tooltip or manual window)
    → Query SQLite DB → Display recent 100 translations → Copy, delete, manage
```

### Multiple Input Sources
- **Standard clipboard** (`hotkey`, default `Alt+Shift+Y`): reads via `tauri-plugin-clipboard-manager` — cross-platform
- **Manual text input** (`hotkey_manual_translate`): composer window with textarea
- **Linux selection** (`hotkey_linux_selection`, e.g. `Super+T`): reads middle-click selection via `xclip -selection primary -o` — Linux only, optional

### Project Structure
```
twomatch/
├── src-tauri/                    # Rust backend
│   ├── Cargo.toml
│   ├── tauri.conf.json           # Tauri config (no devUrl — static frontend)
│   ├── capabilities/default.json # Plugin permissions
│   ├── icons/                    # App/tray icons (generated PNGs + ICO)
│   └── src/
│       ├── main.rs               # Entry point: tray, window mgmt, hotkey handlers
│       ├── deepl.rs              # DeepL API client (reqwest + rustls)
│       ├── config.rs             # TOML config loading from platform config dir
│       ├── history.rs            # SQLite database for translation history
│       └── manual_translate.rs    # Validation, normalization for manual window
├── src/                          # Frontend (vanilla HTML/CSS/JS, no framework)
│   ├── index.html                # Tooltip markup (floating translation result)
│   ├── main.js                   # Tooltip event handling, copy, auto-dismiss
│   ├── style.css                 # Tooltip styles (dark theme, Catppuccin-style)
│   ├── composer.html             # Manual translation window markup
│   ├── composer.js               # Live translation, save to history, language selection
│   ├── composer.css              # Split-pane layout (source + translation)
│   ├── settings.html             # Configuration form (API key, hotkeys, target lang)
│   ├── settings.js               # Load/save config, password toggle
│   ├── settings.css              # Settings form styles
│   ├── history.html              # Translation history list
│   ├── history.js                # Query DB, copy, delete entries
│   └── history.css               # History table and list styles
├── package.json                  # Tauri CLI + JS plugin deps
└── config.example.toml           # Example user config
```

## Key Components

### `main.rs` — App lifecycle & window management
- **System tray**: `TrayIconBuilder` with Quit and Settings menu, uses default window icon
- **Global shortcuts**: `tauri-plugin-global-shortcut`, three configurable hotkeys:
  - `hotkey` → clipboard translation (shows tooltip)
  - `hotkey_manual_translate` → open composer window
  - `hotkey_linux_selection` (optional, Linux only) → translate middle-click selection
- **Three main windows**:
  - **Tooltip**: frameless, always-on-top, skip-taskbar, positioned at cursor (reused or recreated)
  - **Composer**: manual translation window with source/translation panes, language selector
  - **Settings**: GUI config editor (loads/saves to TOML file)
  - **History**: listable translation history from SQLite DB
- **Window management**: watches for close events, hides tooltip instead of closing (enables reuse)

### `deepl.rs` — Translation API client
- Uses `reqwest` with `rustls-tls` (no system OpenSSL dependency)
- Auto-detects free vs paid endpoint: keys ending with `:fx` → `api-free.deepl.com`
- POST `/v2/translate` with JSON body, `DeepL-Auth-Key` header
- Returns `{ translations: [{ detected_source_language, text }] }`
- Error handling: returns user-friendly messages to tooltip/composer

### `config.rs` — Configuration management
- Config file at `~/.config/twomatch/config.toml` (platform config dir)
- Auto-creates default config on first run (exits with message to set API key)
- Fields:
  - `api_key` (required, DeepL free/paid key)
  - `target_lang` (e.g., "PL", "EN", "DE")
  - `hotkey` (default: `Alt+Shift+Y`)
  - `hotkey_manual_translate` (default: `Alt+Shift+T`)
  - `hotkey_linux_selection` (optional, Linux only)
  - `auto_dismiss_seconds` (tooltip dismiss timeout)
- Settings window writes changes directly to this file

### `history.rs` — Translation persistence (SQLite)
- Database at `~/.config/twomatch/history.db`
- Stores up to 100 most recent translations (auto-prunes older entries)
- Schema: `translations(id, source_text, translated_text, target_lang, source_lang, created_at)`
- Exposed via Tauri command to history window frontend
- Functions: `save_translation()`, `get_translations()`, `clear_translations()`

### `manual_translate.rs` — Input validation for composer
- Supports 3 target languages: `PL`, `EN`, `UK`
- `normalize_source_text()`: trims input, rejects blanks
- `validate_target_lang()`: normalizes to uppercase, checks against whitelist

### Frontend (`src/`) — Multi-window static UI
No build step, no framework — served as static files via `frontendDist`. Uses `window.__TAURI__` for IPC.

**Tooltip** (`index.html`, `main.js`, `style.css`):
- Floating window positioned at cursor
- Hides (not closes) on dismiss → window reuse
- **Loading state**: animated "Translating..." appears immediately
- **Result state**: translation + source language + copy button
- **Error state**: red error message, copy button disabled
- **Auto-dismiss**: pauses while hovering (tracks `isHovering` to handle translation-arrival races), resumes 3s after mouse leaves

**Composer** (`composer.html`, `composer.js`, `composer.css`):
- Split-pane layout: source textarea (left) + translation output (right)
- Language selector: dropdown for PL, EN, UK
- Live translation: debounced input updates → DeepL call → shows detected source language
- Save button: saves current translation to SQLite history

**Settings** (`settings.html`, `settings.js`, `settings.css`):
- Form loads config from TOML on startup
- API key field with show/hide toggle
- Target language, three hotkey fields, auto-dismiss timeout
- Save button: writes changes back to TOML file
- Validation: provides feedback on invalid hotkey formats or unsupported languages

**History** (`history.html`, `history.js`, `history.css`):
- Table listing recent 100 translations
- Columns: source text, translation, language pair, timestamp
- Actions: copy translation to clipboard, delete entry
- Clear button: empties entire history DB

## Event Protocol (Rust ↔ Frontend)

| Event | Direction | Payload | Purpose |
|-------|-----------|---------|---------|
| `tooltip-ready` | Frontend → Rust | — | Tooltip webview loaded, ready for data |
| `show-translation` | Rust → Frontend | `{ loading: true }` | Show tooltip loading state |
| `show-translation` | Rust → Frontend | `{ text, detected_lang, auto_dismiss_seconds, error? }` | Show result or error |
| `close-composer` | Frontend → Rust | — | User closed composer window |
| `save-translation` | Frontend → Rust | `{ source_text, translated_text, target_lang, detected_source_language }` | Save to history DB |

Tooltip window: Rust listens for `tooltip-ready` once on creation, then emits `show-translation` directly on reuse.

## Dependencies

| Crate/Package | Purpose |
|---|---|
| `tauri` v2 | App framework, window management, tray, CLI |
| `tauri-plugin-global-shortcut` | System-wide hotkey registration |
| `tauri-plugin-clipboard-manager` | Clipboard read/write |
| `reqwest` (rustls-tls) | HTTP client for DeepL API |
| `dirs` | Platform-appropriate config/data directory paths |
| `toml` + `serde` | Config file parsing and serialization |
| `rusqlite` (bundled) | SQLite database for translation history |
| `tokio` (full) | Async runtime for API calls |
| `tauri-plugin-log` | Logging to file |

## Commands

```bash
# Dev mode (no frontend dev server needed)
npx tauri dev

# Production build (outputs .deb, .rpm, .AppImage on Linux)
npx tauri build

# Install npm deps
npm install

# What CI checks (run in src-tauri/)
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```

## CI & releases

- `.github/workflows/ci.yml`: fmt, clippy and tests on Linux, tests on Windows and macOS. Runs on PRs and pushes to `master`.
- `.github/workflows/release.yml`: on a `v*` tag, checks that the tag matches the version in `package.json`, `src-tauri/Cargo.toml` and `src-tauri/tauri.conf.json`, runs CI, builds all installers, then publishes the GitHub Release. Nothing is published if any step fails.

## Configuration

User config at `~/.config/twomatch/config.toml`:
```toml
api_key = "your-deepl-api-key"
target_lang = "PL"
hotkey = "Alt+Shift+Y"
hotkey_manual_translate = "Alt+Shift+T"
# Linux only: translate text selected with mouse (middle-click clipboard)
# Requires xclip installed. Uncomment to enable.
# hotkey_linux_selection = "Super+T"
auto_dismiss_seconds = 5
```

**Editing config**:
- Direct TOML edit: `~/.config/twomatch/config.toml` (must restart app)
- Settings window GUI: click tray → Settings (live reload, no restart needed)

**Supported target languages** (as of v1.4.0): `PL`, `EN`, `UK`, and others supported by DeepL API (e.g., `DE`, `FR`, `ES`, etc.)

## Known Patterns & Gotchas

- **No `devUrl`** in tauri.conf.json — vanilla frontend is served directly from `frontendDist`, no dev server needed
- **Window reuse** — tooltip window hides (not closes) on dismiss, so next hotkey press reuses it (avoids label conflicts and re-creation overhead)
- **Multiple windows share state** — config and history DB are shared via Tauri commands; changes in settings window immediately affect all windows
- **Tray icon** — uses `app.default_window_icon()`, generated from `icons/` directory
- **History is local** — SQLite DB stored at `~/.config/twomatch/history.db`, never sent to DeepL or external services
- **Linux system deps** for building: `libgtk-3-dev libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev libsqlite3-dev`, plus for screen capture (`xcap`): `libpipewire-0.3-dev libgbm-dev libwayland-dev libegl-dev libdbus-1-dev libxcb1-dev libxrandr-dev libclang-dev`
- **Screen translation on Linux** is X11 only. OCR is PP-OCR via `oar-ocr`/ONNX Runtime (`paddle_ocr.rs`); models (~26 MB) download on first use into `~/.config/twomatch/models`
- **Clipboard errors** (non-text content) show user-friendly message in tooltip instead of failing silently
- **Linux selection** requires `xclip` installed — reads via `xclip -selection primary -o` subprocess call
- **`ClipboardSource` enum** in main.rs determines which read path to use (Standard vs Primary)
- **Window close events** — app watches for `CloseRequested` to hide tooltip instead of fully closing (window reuse pattern); other windows close normally
- **Source language detection** — DeepL API returns `detected_source_language` in response, shown in tooltip and saved to history
