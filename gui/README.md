# pask GUI (Native Shell / NSH)

Cross-platform native desktop GUI for `pask` built with [Native Shell (NSH)](https://nsh.dev), running natively on **macOS (AppKit)**, **Windows (Win32 / Direct2D)**, and **Linux (GTK 4)** while reusing `pask-cli`'s Rust channel clients directly.

## Features

- **Multi-channel selection**: toggle any combination of `元宝`, `秘塔`, `智谱`, `Kimi`, `Kagi`, `ChatGPT`, `Gemini`, and `豆包` from the sidebar, or above the composer when the sidebar is hidden, with live login status dots.
- **Side-by-side streaming layout**: matches the `pask` TUI — one column per selected channel, focus highlight, live `first Xs · total Ys` timing badges, tinted question bands, and streaming Markdown rendering (headings, bold/italic, syntax-highlighted code blocks, lists, tables, clickable links, selectable text).
- **History** lists conversations, not individual questions. **New Chat** starts a blank multi-turn conversation without deleting the previous one. Open a History entry to read its turns and continue on each channel's saved conversation ID (and parent message ID when required). Pask does not resend old prompts. A channel without a saved ID starts fresh on the next question. The desktop sidebar starts hidden in narrower windows; use the panel button to open it. On mobile, History is in the drawer and Settings.
- History is stored locally (in the app's storage or the browser's `localStorage`). It contains questions, answers and channel conversation IDs, but no saved login cookies or image attachments. Providers may expire a conversation or require you to sign in again before you can continue it.
- **Resize desktop panes**: drag the grip on the right edge of the sidebar or any answer column in comparison mode. Widths are kept for the current run, even if you hide the sidebar or switch to Solo and back. Unadjusted columns share the remaining space; scroll horizontally when the columns no longer fit.
- **Desktop composer**: type in the top row; the bottom row holds the image picker, keyboard hints, active channel count, and the round send/stop button. Use Enter to send and Shift+Enter for a new line.
- **Multi-turn & TUI interactions**:
  - Follow-up questions continue each channel's conversation.
  - **Solo / All** (`Ctrl+O`, the top bar toggle, or a column's `Solo` button) focuses a single channel full-width.
  - **Tab / Shift+Tab** switches column focus; **↑ / ↓** browses question history.
  - Each answer has its own **Copy** button for its Markdown. **New Chat** (`/new`) starts another conversation; **Stop** (`Esc`) cancels in-flight answers. Stop the current turn before switching conversations.
  - **Logins** shows each channel's login state. **Logout** removes the saved login; it does not edit `config.toml` or sign you out of the browser. If `[metaso] cookie` is configured, 秘塔 stays logged in and the GUI explains why.
  - **Theme** cycles System / Light / Dark appearance.
- **Images**: the picture button in the composer (desktop and mobile) opens the system's photo picker; up to 4 images (scaled to 1600 px on the long side) wait as thumbnails above the input, each with × to remove it, and go with the next question. Only 豆包 takes them; other channels answer that question with “暂不支持图片”. The web build has no image button.

## Running locally

Requires Rust and [`nsh`](https://nsh.dev/docs/installation):

```bash
# Run directly on your desktop (macOS, Windows, or Linux)
cd gui
nsh run

# Or via Cargo directly
cargo run --manifest-path gui/Cargo.toml
```

## Packaging

```bash
cd gui

# macOS (.app bundle; run on macOS 14+ with Xcode Command Line Tools)
nsh package --target macos --sign -

# Windows (pask.exe + .zip; run on Windows or cross-compile from Linux/macOS with cargo-xwin)
nsh package --target windows

# Linux (GTK 4 directory + .tar.gz)
nsh package --target linux
```

## Testing

```bash
# Workspace Rust unit tests (from the repository root)
cargo test --workspace

# Headless NSH UI tests (runs with mock streaming responses)
cd gui
PASK_GUI_MOCK=1 nsh test
```

## Platform status

- **Linux**: built and run on the cloud host (GTK 4).
- **Windows**: `nsh package --target windows` cross-compiles on Linux with cargo-xwin and
  produces `pask.exe` (PE32+ GUI x86-64) plus `pask.zip`. It has not been run on Windows.
  The exe has no version resource when packaged off Windows, and the Inno Setup installer
  (`pask.iss`) is only compiled where Inno Setup 6 is installed.
- **macOS**: `nsh package --target macos` on Linux does **not** produce a macOS app. The
  `.app` it writes holds a Linux placeholder executable (and packaging stops at the missing
  `lipo`/`codesign` tools), and cross-compiling the crate for `aarch64-apple-darwin` fails
  because there is no Apple SDK or Darwin compiler on Linux. Build it on a Mac with Rust,
  the Xcode Command Line Tools and `nsh` installed:

  ```bash
  cd gui
  nsh package --target macos --sign -
  # result: gui/.nsh/out/pask.app  (use --arch universal for Apple silicon + Intel)
  ```

## Web (NSH web target)

`nsh package --target web` builds `pask-gui` as a static site in `.nsh/out/Pask/`
(`index.html` plus content-hashed files). The app's Rust crate is compiled to
WebAssembly (`wasm32-unknown-unknown`) and rendered as HTML/CSS by NSH's web runtime.
The build needs `rustup target add wasm32-unknown-unknown` and `clang`; the `web`
runtime component is downloaded by `nsh` on first use.

```bash
cd gui
nsh package --target web                 # .nsh/out/Pask/
nsh run --target web                     # dev server with hot reload, http://127.0.0.1:8790/

# Serve the site together with the channel backend:
cargo build --release -p pask-gui --bin pask-web
../target/release/pask-web --dir .nsh/out/Pask --port 8787
# open http://127.0.0.1:8787/
```

### Why the web build needs `pask-web`

The browser cannot run `pask`'s channel clients directly:

- Requests from a page to so.qq.com, metaso.cn, chatglm.cn, kimi.com, chatgpt.com,
  gemini.google.com and doubao.com are cross-origin, and those sites do not send
  CORS headers allowing another origin, so the browser blocks them.
- The channel protocols authenticate with `Cookie` headers and a desktop
  `User-Agent`; browsers refuse to let page code set those headers, and cookies are
  only sent to the page's own origin.
- Saved logins live in `~/.config/pask` on disk, and `pask login` drives a local browser.

`pask-web` serves the static site and a same-origin JSON API (`/api/health`,
`/api/login-status`, `/api/ask`, `/api/ask/stream`, `/api/stop`, `/api/reset`, `/api/login`,
`/api/logout`). It runs the same Rust channel clients as the desktop GUI, with the
logins saved by `pask login` on the machine where `pask-web` runs. `/api/login`
opens that machine's login browser. It listens on `127.0.0.1` by default; pass
`--host 0.0.0.0` only on a trusted network, because anyone who can reach it can use
those saved logins.

If the site is served by a plain static host (no `pask-web`), `/api/health` is
missing and the web app falls back to demo answers (the same mock streaming
responses as `PASK_GUI_MOCK=1`), so the UI can still be tried.

Answers stream incrementally on the web too: the page sends `POST /api/ask/stream`
and reads the `text/event-stream` response with `fetch` + `ReadableStream`, so each
delta shows up in its column as the channel produces it, as on the desktop. Every SSE
`data:` line carries the same JSON event as one line of the NDJSON `POST /api/ask`
response (`delta`, `done`, `stopped`, `conversation_state`, `turn_done`). The GUI
sends a `conversation_state` object with each question (`{}` for a new chat), and
the server returns updated channel mappings in a `conversation_state` event.
Callers that omit the object retain the legacy server-side conversation. **Stop**
or closing the tab aborts the request; the server notices the closed connection
and drops the in-flight channel tasks. Use a web build and `pask-web` from the
same version.
