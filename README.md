# twomatch

A lightweight system tray app that translates your clipboard text with a single hotkey. Select text, press the shortcut, and get an instant translation in a floating tooltip near your cursor.

Part of [inq.pm](https://inq.pm).

*The name "twomatch" is a phonetic play on the Polish word "tłumacz" — meaning "translator".*

## Features

- **Global hotkey translation** — translate clipboard contents from anywhere, no window switching needed
- **Floating tooltip** — shows the result right next to your cursor, auto-dismisses after a timeout
- **Loading state** — tooltip appears instantly with an animated indicator while the translation is in progress
- **Linux selection support** — optionally translate mouse-selected text (primary selection) via a second hotkey, no need to copy first
- **Screen area translation** — drag a rectangle over any text on screen and the translation is drawn on top of it (Windows, Linux X11)
- **Manual translation window** — type source text on the left and see translated output on the right with an in-window target-language switcher
- **Translation history** — the last 100 translations, stored only on your machine
- **System tray** — runs quietly in the background, out of your way
- **Configurable** — target language, clipboard hotkey, manual-window hotkey, Linux selection hotkey, and dismiss timeout are all customizable via a simple TOML file
- **No browser or Electron** — native app, minimal resource usage

## Installation

### Download

Grab the latest release for your platform from [GitHub Releases](../../releases):

| Platform | Format |
|----------|--------|
| Linux | `.deb`, `.rpm`, `.AppImage` |
| macOS | `.dmg` |
| Windows | `.msi`, `.exe` |

You'll also need a [DeepL API key](https://www.deepl.com/pro-api) (free tier works).

### Build from source

<details>
<summary>Prerequisites</summary>

- [Rust](https://rustup.rs/) (stable toolchain)
- [Node.js](https://nodejs.org/) (LTS)
- Linux only: `sudo apt install libgtk-3-dev libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev libpipewire-0.3-dev libgbm-dev libwayland-dev libegl-dev libdbus-1-dev libxcb1-dev libxrandr-dev libclang-dev`
- Linux selection hotkey: `sudo apt install xclip`

</details>

```bash
git clone https://github.com/jzyinq/twomatch.git
cd twomatch
make build-linux    # .deb, .rpm, .AppImage
make build-macos    # .app, .dmg
make build-windows  # .msi, .exe (NSIS)
make build          # all bundles for current platform
```

### Run in dev mode

```bash
make dev
```

## Configuration

On first launch, a default config file is created at:

| Platform | Path |
|----------|------|
| Linux | `~/.config/twomatch/config.toml` |
| macOS | `~/Library/Application Support/twomatch/config.toml` |
| Windows | `C:\Users\<You>\AppData\Roaming\twomatch\config.toml` |

Edit it with your API key and preferences:

```toml
api_key = "your-deepl-api-key-here"
target_lang = "EN"
hotkey = "Alt+Shift+Y"
# Manual translation window hotkey.
hotkey_manual_translate = "Alt+Shift+T"
# Select a screen area to translate the text inside it (Windows and Linux X11).
hotkey_screen_translate = "Alt+Shift+S"
# Linux only: translate the primary selection (text selected with mouse)
# Requires xclip. Uncomment to enable.
# hotkey_linux_selection = "Super+T"
auto_dismiss_seconds = 5
```

On first run, the app creates the default config and opens Settings if `api_key` is empty. `hotkey` controls clipboard translation, `hotkey_manual_translate` defaults to `Alt+Shift+T` and opens the manual translation window, `hotkey_screen_translate` starts a screen area selection, and `hotkey_linux_selection` optionally translates the Linux primary selection.

## Privacy

The text you translate is sent to the DeepL API with your own key. Screenshots for screen area translation stay on your machine: text is recognised locally and only that text goes to DeepL. On Linux, the recognition models (about 26 MB) are downloaded on first use. History and settings are stored locally.

## Development

```bash
make dev                                             # run the app
cd src-tauri
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```

## Releasing

1. Set the new version in `package.json`, `src-tauri/Cargo.toml` and `src-tauri/tauri.conf.json`, update the lockfiles (`npm install`, `cargo check`), and commit to `master`.
2. Tag it and push the tag: `git tag v1.2.3 && git push origin v1.2.3`.
3. The release workflow runs the tests, builds installers for Linux, macOS and Windows, and publishes a [GitHub Release](../../releases) with generated notes. If anything fails, nothing is published.

## Built with

| | |
|---|---|
| [Tauri v2](https://tauri.app/) | Native app framework — lightweight alternative to Electron |
| [Rust](https://www.rust-lang.org/) | Backend: hotkeys, clipboard, tray, window management |
| [reqwest](https://docs.rs/reqwest/) + rustls | HTTP client for the DeepL API (no system OpenSSL needed) |
| [DeepL API](https://www.deepl.com/docs-api) | Translation engine |
| Vanilla HTML/CSS/JS | Tooltip frontend — no build step, no framework |

## License

[MIT](LICENSE)
