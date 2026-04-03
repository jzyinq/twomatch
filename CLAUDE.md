# twomatch — Project Guide

## Overview

Cross-platform clipboard translation app built with **Tauri v2**. Runs as a system tray daemon, translates clipboard text via DeepL API on a global hotkey, and shows the result in a floating tooltip near the mouse cursor.

Related project: [lang2lang](../lang2lang/) (audio transcription) — same author, separate repo.

## Architecture

### Flow
```
Global hotkey pressed
  → Rust: show tooltip immediately with loading state
  → Rust: read text from clipboard or linux selection (xclip)
  → Rust: call DeepL API (reqwest, async)
  → Rust: emit translation to tooltip window
  → Frontend: update tooltip with translation or error
  → Auto-dismiss after timeout (paused while mouse hovers)
```

### Two Input Sources
- **Standard clipboard** (`hotkey`, default `Alt+Shift+Y`): reads via `tauri-plugin-clipboard-manager` — cross-platform
- **Linux selection** (`hotkey_linux_selection`, e.g. `Super+T`): reads the middle-click selection via `xclip -selection primary -o` — Linux only, optional

### Project Structure
```
twomatch/
├── src-tauri/                    # Rust backend
│   ├── Cargo.toml
│   ├── tauri.conf.json           # Tauri config (no devUrl — static frontend)
│   ├── capabilities/default.json # Plugin permissions
│   ├── icons/                    # App/tray icons (generated PNGs + ICO)
│   └── src/
│       ├── main.rs               # Entry point: tray, hotkey, tooltip window management
│       ├── deepl.rs              # DeepL API client (reqwest + rustls)
│       └── config.rs             # TOML config loading from platform config dir
├── src/                          # Frontend (vanilla HTML/CSS/JS, no framework)
│   ├── index.html                # Tooltip markup
│   ├── style.css                 # Dark theme (Catppuccin-style)
│   └── main.js                   # Event handling, copy, auto-dismiss
├── package.json                  # Tauri CLI + JS plugin deps
└── config.example.toml           # Example user config
```

## Key Components

### `main.rs` — App lifecycle
- **System tray**: `TrayIconBuilder` with Quit menu, uses default window icon
- **Global shortcuts**: `tauri-plugin-global-shortcut`, two configurable hotkeys (clipboard + linux selection)
- **Shortcut handler**: shows loading tooltip → reads text from appropriate source → spawns async translate → emits result
- **Tooltip window**: frameless, always-on-top, skip-taskbar, positioned at cursor
  - **Reused** if already open (repositioned + new event emitted)
  - **Created fresh** if closed/hidden (waits for `tooltip-ready` event from frontend)

### `deepl.rs` — Translation
- Uses `reqwest` with `rustls-tls` (no system OpenSSL dependency)
- Auto-detects free vs paid endpoint: keys ending with `:fx` → `api-free.deepl.com`
- POST `/v2/translate` with JSON body, `DeepL-Auth-Key` header

### `config.rs` — Configuration
- Config file at platform config dir: `~/.config/twomatch/config.toml` (Linux)
- Auto-creates default config on first run (exits with message to set API key)
- Fields: `api_key`, `target_lang`, `hotkey`, `hotkey_linux_selection` (optional), `auto_dismiss_seconds`

### Frontend (`src/`)
- No build step, no framework — served as static files via `frontendDist`
- Uses `window.__TAURI__` globals (`withGlobalTauri: true` in tauri.conf.json)
- Tooltip hides (not closes) on dismiss — enables window reuse
- **Loading state**: tooltip appears immediately with animated "Translating..." on hotkey, updates with result when ready
- **Error state**: errors shown in red (`#tooltip.error` CSS class), copy button disabled
- **Auto-dismiss**: pauses while mouse hovers (tracks `isHovering` flag to handle race when translation arrives during hover), resumes 3s after mouse leaves

## Event Protocol (Rust ↔ Frontend)

| Event | Direction | Payload | Purpose |
|-------|-----------|---------|---------|
| `tooltip-ready` | Frontend → Rust | — | Signals webview loaded, safe to send data |
| `show-translation` | Rust → Frontend | `{ loading: true }` | Show loading state |
| `show-translation` | Rust → Frontend | `{ text, auto_dismiss_seconds, error? }` | Show translation or error |

On first creation: Rust listens for `tooltip-ready` (once), then emits `show-translation`.
On reuse: Rust emits `show-translation` directly (frontend listener is persistent).

## Dependencies

| Crate/Package | Purpose |
|---|---|
| `tauri` v2 | App framework, window management, tray |
| `tauri-plugin-global-shortcut` | System-wide hotkey registration |
| `tauri-plugin-clipboard-manager` | Clipboard read/write |
| `reqwest` (rustls-tls) | HTTP client for DeepL API |
| `dirs` | Platform-appropriate config directory |
| `toml` + `serde` | Config file parsing |

## Commands

```bash
# Dev mode (no frontend dev server needed)
npx tauri dev

# Production build (outputs .deb, .rpm, .AppImage on Linux)
npx tauri build

# Install npm deps
npm install
```

## Configuration

User config at `~/.config/twomatch/config.toml`:
```toml
api_key = "your-deepl-api-key"
target_lang = "PL"
hotkey = "Alt+Shift+Y"
# Linux only: translate text selected with mouse (middle-click clipboard)
# Requires xclip installed. Uncomment to enable.
# hotkey_linux_selection = "Super+T"
auto_dismiss_seconds = 5
```

## Known Patterns & Gotchas

- **No `devUrl`** in tauri.conf.json — vanilla frontend is served directly from `frontendDist`, no dev server needed
- **Window reuse** — tooltip window hides instead of closing, so the next hotkey press reuses it (avoids label conflicts and re-creation overhead)
- **Tray icon** — uses `app.default_window_icon()`, generated from `icons/` directory
- **Linux system deps** for building: `libgtk-3-dev libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev`
- Clipboard errors (non-text content) show a user-friendly message in the tooltip instead of failing silently
- **Linux selection** requires `xclip` installed — reads via `xclip -selection primary -o` subprocess call
- **`ClipboardSource` enum** in main.rs determines which read path to use (Standard vs Primary)
