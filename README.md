# TrayClip

<div align="center">
  <img src="public/logo.png" alt="TrayClip" width="128" />
</div>

<p align="center">
  TrayClip is a local-only clipboard manager focused on history, groups, pinning, hotkeys, and fast recall from the main window. No online services are required.
</p>

---

<div align="center">

English | [简体中文](README_ZH.md)

</div>

<div align="center">
  <img alt="License: MIT" src="https://img.shields.io/badge/license-MIT-blue.svg" />
  <img alt="React 19" src="https://img.shields.io/badge/React-19-61dafb.svg?logo=react" />
  <img alt="TypeScript" src="https://img.shields.io/badge/TypeScript-5.6-3178c6.svg?logo=typescript" />
  <img alt="Rust stable" src="https://img.shields.io/badge/Rust-stable-9978c6.svg?logo=rust" />
  <img alt="Tauri" src="https://img.shields.io/badge/Tauri-2.0-3018c6.svg?logo=tauri" />
</div>

---

## Features

- Local-only storage, data stays on your machine
- Clipboard history with plain text, rich text, images, and file paths
- Group management, pinning, and auto cleanup by retention limit
- Main window: hotkey activation, search, and fast copy in one place
- Multi-select text clips and copy them as newline-separated plain text
- Light / dark theme toggle and interface language switching
- System tray resident behavior with configurable close action
- Only the main WebView stays resident; URL toasts are created on demand and destroyed when dismissed
- Data backup and restore for migration or reinstall
- Supports Windows / macOS / Linux

## Settings

- Retention limit: 5 to 10000
- Pause clipboard capture
- Capture exclusions: add or remove applications, or exclude a recognized source from a record's context menu
- Copy after behavior: None / Quick paste / Hide window
- URL toast
- Launch on startup
- Close behavior: hide to tray / exit directly / ask every time
- Window position: center of screen / follow mouse
- AI enhancement: API URL, API Key, model name, AI translation
- Hotkeys: customizable for the main window

## Capture Exclusions

In Settings, add a full executable path on Windows/Linux or a Bundle ID on macOS.
Windows/Linux also offer a file picker. Rules take effect when saved and do not delete existing
records. Older records without a stored application identity cannot be used to create a rule.
Windows matches the clipboard owner's executable path; macOS/Linux use the foreground app as
a best-effort source, and Wayland usually cannot identify it. Unknown sources are still captured.
This is not a guarantee against recording all sensitive content; pause capture for sensitive work.

## Hotkeys

| Function | Windows / Linux | macOS |
| --- | --- | --- |
| Open main window | `Ctrl+Shift+V` | `⌃+P` |
| Copy result 1 through 9 | `Ctrl+1` through `Ctrl+9` | `Command+1` through `Command+9` |
| Focus search | `Ctrl+F` | `Command+F` |
| Select / copy selected record | `↑` / `↓`, then `Enter` | `↑` / `↓`, then `Enter` |
| Range-select text clips | `Shift+Click` or `Shift+↑/↓` | `Shift+Click` or `Shift+↑/↓` |
| Add / remove one text clip | `Ctrl+Click` | `Command+Click` |

The global shortcut for opening the main window can be customized in Settings. Other shortcuts are fixed and window-local. Opening the window focuses the list, not search; press an arrow key to select the first result. Number shortcuts follow the current filtered list's first nine results, even while search has focus. See [Help](HELP.md#keyboard-shortcuts) for focus rules and exceptions.

With text clips selected, press `Enter` or the floating selection toolbar's Copy button to merge their full text in displayed list order, separated by newlines. Rich text contributes only its plain-text representation; images and files are not merged. Copying follows the copy-after setting; automatic paste is Windows-only. Press `Esc` or the toolbar's cancel button to clear the selection. See [Multi-Select Text](HELP.md#multi-select-text) for details.

## Help

- [HELP.md](HELP.md)
- [HELP_ZH.md](HELP_ZH.md)

## Prerequisites

- Node.js 22+
- Rust stable (as used by CI)
- npm 10+

## Development

```bash
npm install
npm run tauri:dev
```

## Build

```bash
npm run build
npm run tauri:build
```

Run `npm run build` before `cargo test --locked --manifest-path src-tauri/Cargo.toml --future-incompat-report`, because Rust tests embed the frontend output. The clipboard monitor uses `clipboard-master` 4.1; `windows-sys` is a Windows-only dependency. Release workflows use `actions/setup-python@v6`; its Node runtime is separate from the Node version used to build this project.

## Plugins

Open **Settings → Plugins** to see installation status, download size and disk usage. Install **Offline OCR** and its models to show **Recognize text** when you right-click a single supported image. Download the engine or import the matching ZIP. Missing models still require an internet connection. Recognition runs locally. Uninstalling removes the engine, models and menu entry while keeping your images.

### LAN transfer

Install and enable the extension under **Settings → Plugins → LAN transfer** on both computers on the same IPv4 LAN. Open **Transfer** using the arrows in the title bar and click **Pair** next to a nearby device. Compare the codes on both screens and accept on the other computer only if they match. You can decline the request or let it expire after 60 seconds. Once paired, either computer can send items without further prompts. Discovery uses UDP broadcast on port 43862 and transfers use encrypted TCP. Disabling the plugin stops the listener and hides both transfer shortcuts.

**Forget** removes the local pairing immediately and notifies the other computer to remove it too. If the other computer is offline, TrayClip retries when both are running Transfer on the same LAN and discovery resumes. Both plugins must support this feature. Pair again to resume transfers.

Clear sent or received items separately in Transfer. This only clears the local session list and keeps received files and clipboard history.

Right-click a clip, open **Send to device** and select an online paired device to send immediately. Offline devices are disabled. Use the title bar arrows to manage paired devices, discover nearby computers or select files and click **Send** next to a destination. Text (including the plain part of rich text) and clipboard images go to history without replacing the system clipboard. Files are saved sequentially to the selected folder with automatic renaming on conflicts. Batches support up to 256 items; folders, automatic sync and resume are excluded. Uninstalling clears pairing data but keeps received files.

Use `npm run transfer:dev` or `npm run transfer:build` with Python 3.11+ for local testing, then import the matching `src-tauri/target/transfer/trayclip-transfer-<target>.bin` under Settings → Plugins. Ordinary local builds omit the pin. Run `python scripts/test-transfer.py` for a two-process loopback test.

Run **Release Transfer Engine** in GitHub Actions for the initial `0.1.0` release. For subsequent engine changes, bump `src-tauri/transfer-engine/Cargo.toml` and update its `Cargo.lock` first. Review the four binaries, publish the `transfer-v<version>` draft as a prerelease, then commit its `transfer-engine.json` attachment as `config/transfer-engine.json` before tagging the app.

App releases verify the pinned binary's size and SHA-256 without rebuilding or uploading it. Missing pins, missing binaries or mismatches block release. Existing installations are identified by checksum. Updating the plugin preserves pairings and the enabled setting.

## Project Structure

- `src/` Frontend (React + TypeScript)
- `src-tauri/` Desktop backend (Rust + Tauri v2)

## License

[MIT](LICENSE)
