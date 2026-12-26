# pask

English | [简体中文](./README.zh-CN.md)

**pask** ("poor man's ask") asks several web AI models the same question at once and shows their answers side by side, so you can compare them and ask follow-ups. It talks to each site's own web API, the same one its web page uses, so you don't need a paid subscription or an API key: sign in with the free account you already have on each site, and some channels (元宝, and 秘塔 / 智谱 as guests) answer without any login at all.

Use it in the terminal as a TUI, or in the native GUI built with [Native Shell (NSH)](https://nsh.dev) on Windows, macOS, Linux, Android, and the web.

![pask desktop GUI: 元宝, 秘塔 and 智谱 answering "解释一下 TCP 的三次握手" side by side](docs/gui-desktop.png)

![pask in the TUI: 元宝, 秘塔, 智谱 and Kimi answering side by side](docs/screenshot.png)

## Contents

- [Supported channels](#supported-channels)
- [Installation](#installation)
- [Quick start](#quick-start)
- [More CLI / TUI usage](#more-cli--tui-usage)
- [Native GUI](#native-gui)
- [Config file](#config-file)
- [Documentation](#documentation)

## Supported channels

| Channel | Site | Web search | Login |
|---|---|---|---|
| `qq` | 元宝搜索 AI 模式, https://so.qq.com/ | yes | none |
| `metaso` | 秘塔 AI 搜索, https://metaso.cn/ | yes | none for a few answers; `pask login metaso` for more |
| `glm` | 智谱清言, https://chatglm.cn/ | yes | none for a few answers; `pask login glm` for more |
| `kimi` | Kimi, https://www.kimi.com/ | yes | `pask login kimi` |
| `kagi` | Kagi Quick Answer, follow-ups in Kagi Assistant | yes | `pask login kagi`, or a `kagi_session` cookie |
| `gpt` | ChatGPT, https://chatgpt.com/ | when the model decides to | `pask login gpt` |
| `gemini` | Gemini, https://gemini.google.com/ | when the model decides to | none (guests are blocked from some networks); `pask login gemini` |
| `doubao` | 豆包, https://www.doubao.com/ | when the model decides to | `pask login doubao` |

Without `-c` and without `channels` in the config file, the CLI asks `qq` and `metaso`. The desktop and web GUI start with `qq`, `metaso`, `glm` and `doubao` selected; the Android app starts with `qq`, `metaso`, `glm` and `kimi`.

## Installation

### Prebuilt binaries (recommended)

Download the CLI or GUI for your platform from the [latest GitHub Release](https://github.com/sundy-li/pask/releases/latest). The links below always point at the newest release:

| Platform | CLI | GUI |
|---|---|---|
| macOS (Apple silicon) | [`pask-cli-macos-arm64.tar.gz`](https://github.com/sundy-li/pask/releases/latest/download/pask-cli-macos-arm64.tar.gz) | [`pask-gui-macos-universal.zip`](https://github.com/sundy-li/pask/releases/latest/download/pask-gui-macos-universal.zip) (`Pask.app`, Apple silicon + Intel) |
| macOS (Intel) | [`pask-cli-macos-x64.tar.gz`](https://github.com/sundy-li/pask/releases/latest/download/pask-cli-macos-x64.tar.gz) | same universal `Pask.app` zip |
| Windows x64 | [`pask-cli-windows-x64.zip`](https://github.com/sundy-li/pask/releases/latest/download/pask-cli-windows-x64.zip) | [`pask-gui-windows-x64.zip`](https://github.com/sundy-li/pask/releases/latest/download/pask-gui-windows-x64.zip) (`Pask/Pask.exe`) |
| Linux x64 | [`pask-cli-linux-x64.tar.gz`](https://github.com/sundy-li/pask/releases/latest/download/pask-cli-linux-x64.tar.gz) | [`pask-gui-linux-x64.tar.gz`](https://github.com/sundy-li/pask/releases/latest/download/pask-gui-linux-x64.tar.gz) (`Pask/Pask`, needs GTK 4) |
| Android (arm64) | — | [`pask-gui-android-arm64.apk`](https://github.com/sundy-li/pask/releases/latest/download/pask-gui-android-arm64.apk) |
| Web | — | [`pask-gui-web.tar.gz`](https://github.com/sundy-li/pask/releases/latest/download/pask-gui-web.tar.gz) (`site/` plus the Linux x64 `pask-web` server) |

**CLI.** Unpack the archive and put `pask` (or `pask.exe`) somewhere on your `PATH`:

```bash
# macOS / Linux (example: Linux x64)
tar -xzf pask-cli-linux-x64.tar.gz
mkdir -p ~/.local/bin && cp pask-linux-x64/pask ~/.local/bin/
pask --version
```

```powershell
# Windows: unpack pask-cli-windows-x64.zip, then run it from the unpacked folder
.\pask-windows-x64\pask.exe --version
```

**Desktop GUI.**

- **macOS**: unzip `pask-gui-macos-universal.zip` and move `Pask.app` to Applications. The app is ad-hoc signed, so on first launch macOS may block it; right-click `Pask.app` and choose **Open**, or allow it under System Settings → Privacy & Security.
- **Windows**: unzip `pask-gui-windows-x64.zip` and run `Pask\Pask.exe`.
- **Linux**: unpack `pask-gui-linux-x64.tar.gz` and run `./Pask/Pask`. It needs the GTK 4 runtime (for example `libgtk-4-1` on Debian/Ubuntu).

**Android.** Download `pask-gui-android-arm64.apk` on the phone and open it to install. Android asks you to allow installs from the browser or file manager you used.

**Web.** The web archive contains the static site and `pask-web`, a small Linux x64 server that serves the site and streams real answers to the browser:

```bash
tar -xzf pask-gui-web.tar.gz
./pask-gui-web/pask-web --dir pask-gui-web/site --port 8787
# open http://127.0.0.1:8787/
```

Without `pask-web`, a plain static host shows the same UI with demo answers only, because browsers cannot call the AI sites directly. See [`gui/README.md`](./gui/README.md#why-the-web-build-needs-pask-web).

### From source

You need [Rust](https://rustup.rs/) (edition 2024). Building the GUI also needs the [`nsh` CLI](https://nsh.dev/docs/installation).

```bash
git clone https://github.com/sundy-li/pask.git
cd pask

# CLI
cargo install --path .          # puts `pask` in ~/.cargo/bin
# or: cargo build --release --bin pask   → ./target/release/pask

# Desktop GUI (macOS, Windows, Linux)
cd gui && nsh run
```

`cargo install pask-cli` installs the CLI from crates.io, but crates.io may lag behind the GitHub releases.

With [`just`](https://github.com/casey/just) installed, `just` lists shortcuts for common tasks:

| Recipe | What it does |
|---|---|
| `just build` | build the CLI (release) |
| `just install` | install the CLI into `~/.cargo/bin` |
| `just gui-dev` | run the desktop GUI with hot reload |
| `just gui-package` | package the desktop GUI for this platform |
| `just android` | build the Android APK (arm64-v8a) |
| `just web-build` | build the static web site into `gui/.nsh/out/Pask` |
| `just web --port 8787` | build the web site and serve it with `pask-web` |
| `just test`, `just check` | run the tests, or every check CI runs |

## Quick start

### Step 1: Log in to the channels you want

元宝 (`qq`) needs no login, and 秘塔 (`metaso`) and 智谱 (`glm`) answer a few questions as guests, so you can try pask right away. For the other channels, or for more answers from 秘塔 and 智谱, log in once.

**CLI / TUI:**

```bash
pask login kimi                 # also: glm, metaso, kagi, gpt, gemini, doubao
pask login glm --browser edge   # pick the browser: chrome, edge, chromium, ego (ego lite), or a path
pask logout kimi                # forget the saved session
```

`pask login <channel>` opens a browser window on the site. Log in there yourself (QR code, SMS, password, whatever the site asks). pask saves the session in `~/.config/pask/sessions/<channel>.json` and closes the window. For ChatGPT and Gemini, log in and then press Enter in the terminal (or quit that browser window).

**Desktop GUI and web:** click **Logins** at the bottom of the left sidebar. Each channel shows its state (`Ready`, `Guest`, `Logged in`, `Login needed`); click **Login** next to a channel to open the same login browser window, and **Logout** to forget it. A column that needs a login also shows a **Login** button. On the web, the login browser opens on the machine running `pask-web`.

**Android:** open the menu (☰), tap **账号登录**, then tap **登录** next to a channel. The login page opens inside the app, and pask saves the login automatically once it detects it.

The GUI and the CLI share the same saved sessions, so logging in once works for both.

### Step 2: Ask your first question

**CLI / TUI:**

```bash
pask '解释一下 TCP 的三次握手'                  # ask the default channels (qq, metaso)
pask -c qq,metaso,glm '解释一下 TCP 的三次握手'   # choose channels
```

The TUI opens with one column per channel, and the answers stream in side by side. Type a follow-up such as `为什么不是两次？` in the input box and press Enter; every channel keeps its own conversation, so follow-ups keep the context. `/new` starts a new conversation, `/help` lists commands, and `/exit` or Ctrl-D quits.

**Desktop GUI and web:**

1. On the welcome screen ("一次提问，多个 AI 一起回答"), pick channels under **渠道** in the left sidebar.
2. Type your question in the input box at the bottom ("输入问题，同时问多个渠道…") and press Enter, or click one of the example questions.
3. Each selected channel gets its own column, and answers stream in with Markdown, code highlighting and timing badges.
4. Compare the columns. Click **Solo** on a column (or **Solo** at the top right) to read one answer full width, **Copy** to copy an answer, and **Retry** to ask again. Type a follow-up to continue every conversation, or click **New Chat** to start over. Earlier questions are listed under **History**.

![pask desktop GUI welcome screen with channel selection and example questions](docs/gui-desktop-welcome.png)

**Android:** type in the box at the bottom ("发消息，同时问多个 AI..."). Tap a channel tab to read one answer, or the **对比** tab to compare answers, and tap **+ 渠道** to change the channels.

## More CLI / TUI usage

```bash
pask                                        # TUI with an empty input box
echo '解读一下 Rust 的 owner 机制' | pask      # first question from stdin
pask -c glm,kimi 什么是 RAII                  # only these channels; several words are joined
pask -o json -q '1+1=?' | jq -c 'select(.type == "answer")'   # one JSON event per line
```

Every channel gets each question at the same time. All questions in a run belong to the same conversation on every channel, so follow-ups keep the context.

`--image PATH` (repeatable) sends images with the first question. Only 豆包 takes images so far:

```bash
pask -c doubao --image photo.jpg -q 图片里是什么？
```

### Interactive TUI

When stdout is a terminal, pask opens a TUI with one column per channel and an input box below for follow-ups. Answers stream into their columns as they arrive. Each column title shows the channel state and timing for the latest question.

Highlights:

- Enter sends the question; Shift-Enter, Alt-Enter, or Ctrl-J inserts a new line
- Click a link to open it; drag to copy a selection; double-click an answer to copy its markdown
- Tab / Shift-Tab or a click focuses a column; Ctrl-O shows only the focused channel
- ↑ ↓ walks this run's questions; the mouse wheel, Shift-↑ ↓, and PgUp / PgDn scroll
- Ctrl-C stops answers that are still coming, or quits when nothing is answering

Full flags, line-mode behavior, keybindings, JSON events, and `--resume` are in the [CLI / TUI reference](./docs/cli-reference.md).

## Native GUI

The native GUI in [`gui/`](./gui/) reuses the same Rust channel clients and login sessions as the CLI/TUI. It shows the selected channels side by side with streaming Markdown, multi-turn follow-ups, solo mode, history, theme switching, a login manager, and image attachments on desktop and Android (豆包 only).

To run it from a checkout:

```bash
cd gui
nsh run                                  # desktop

# Web, from a checkout:
nsh package --target web
cargo build --release -p pask-gui --bin pask-web
../target/release/pask-web --dir .nsh/out/Pask --port 8787
```

See [Installation](#installation) for the prebuilt apps, and [`gui/README.md`](./gui/README.md) for packaging, tests, platform notes, and why the web build needs `pask-web`.

## Config file

pask reads `~/.config/pask/config.toml` (or `$PASK_CONFIG` / `--config`). Every key is optional. A minimal example:

```toml
# Channels asked when -c is not given.
channels = ["qq", "metaso", "glm", "kimi"]

[gpt]
temporary = true

[gemini]
temporary = true
```

The full `config.toml` reference, including cookies, browser path, TUI theme, and the `~/.config/pask/` layout, is in the [CLI / TUI reference](./docs/cli-reference.md#config-file).

## Documentation

- [CLI / TUI reference](./docs/cli-reference.md) — flags, TUI keys, login cookies, `config.toml`, NDJSON events, `--resume`, limits
- [Channel protocols](./docs/channel-protocols.md) — browser-captured web APIs, plus DeepSeek and Google AI Mode notes
- [GUI README](./gui/README.md) — desktop, Android, and web (`pask-web` SSE streaming)

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT license](LICENSE-MIT) at your option.
