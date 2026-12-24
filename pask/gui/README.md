# pask GUI (Native Shell / NSH)

Cross-platform native desktop GUI for `pask` built with [Native Shell (NSH)](https://nsh.dev), running natively on **macOS (AppKit)**, **Windows (Win32 / Direct2D)**, and **Linux (GTK 4)** while reusing `pask-cli`'s Rust channel clients directly.

## Features

- **Multi-channel selection**: toggle any combination of `元宝`, `秘塔`, `智谱`, `Kimi`, `Kagi`, `ChatGPT`, `Gemini`, and `豆包` from the top bar, with live login status dots.
- **Side-by-side streaming layout**: matches the `pask` TUI — one column per selected channel, focus highlight, live `first Xs · total Ys` timing badges, tinted question bands, and streaming Markdown rendering (headings, bold/italic, syntax-highlighted code blocks, lists, tables, clickable links, selectable text).
- **Multi-turn & TUI interactions**:
  - Follow-up questions continue each channel's conversation.
  - **Solo / All** (`Ctrl+O` or column `Solo` button) focuses a single channel full-width.
  - **Tab / Shift+Tab** switches column focus; **↑ / ↓** browses question history.
  - **Copy** copies a column's latest Markdown answer; **New Chat** (`/new`) resets all conversations; **Stop** (`Esc`) cancels in-flight answers.
  - **Logins** drawer displays per-channel login state and triggers `pask login <channel>` / logout directly from the GUI.
  - **Theme** cycles System / Light / Dark appearance.

## Running locally

Requires Rust and [`nsh`](https://nsh.dev/docs/installation):

```bash
# Run directly on your desktop (macOS, Windows, or Linux)
cd pask/gui
nsh run

# Or via Cargo directly
cargo run --manifest-path pask/gui/Cargo.toml
```

## Packaging

```bash
cd pask/gui

# macOS (.app bundle; run on macOS 14+ with Xcode Command Line Tools)
nsh package --target macos --sign -

# Windows (pask.exe + .zip; run on Windows or cross-compile from Linux/macOS with cargo-xwin)
nsh package --target windows

# Linux (GTK 4 directory + .tar.gz)
nsh package --target linux
```

## Testing

```bash
# Workspace Rust unit tests
cd pask
cargo test --workspace

# Headless NSH UI tests (runs with mock streaming responses)
cd pask/gui
PASK_GUI_MOCK=1 nsh test
```
