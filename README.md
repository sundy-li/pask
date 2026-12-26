# pask

English | [简体中文](./README.zh-CN.md)

pask asks several web AI search engines the same question at once and shows their answers side by side, as a multi-turn chat. It talks to each site's own web API over plain HTTP; no browser runs while you chat. Use it in the terminal as a TUI, or in the native GUI on desktop, Android, and the web.

![pask in the TUI: 元宝, 秘塔, 智谱 and Kimi answering side by side](docs/screenshot.png)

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

Without `-c` and without `channels` in the config file, pask asks `qq` and `metaso`.

## Install

### Cargo

```bash
cargo install pask-cli        # from crates.io; puts the `pask` command in ~/.cargo/bin
cargo install --path .        # from a checkout
```

Or build it with `cargo build --release` and run `./target/release/pask`.

With [`just`](https://github.com/casey/just) installed, `just` lists shortcuts for the common tasks: `just build`, `just test`, `just check`, `just gui-dev`, `just gui-test`, `just android`, `just web-build` and more.

### Prebuilt binaries

Download CLI and GUI artifacts from [GitHub Releases `v0.1.0`](https://github.com/sundy-li/pask/releases/tag/v0.1.0):

| Platform | CLI | GUI |
|---|---|---|
| macOS (Apple silicon) | [`pask-cli-macos-arm64.tar.gz`](https://github.com/sundy-li/pask/releases/download/v0.1.0/pask-cli-macos-arm64.tar.gz) | [`pask-gui-macos-universal.zip`](https://github.com/sundy-li/pask/releases/download/v0.1.0/pask-gui-macos-universal.zip) (Apple silicon + Intel) |
| macOS (Intel) | [`pask-cli-macos-x64.tar.gz`](https://github.com/sundy-li/pask/releases/download/v0.1.0/pask-cli-macos-x64.tar.gz) | same universal GUI zip |
| Windows x64 | [`pask-cli-windows-x64.zip`](https://github.com/sundy-li/pask/releases/download/v0.1.0/pask-cli-windows-x64.zip) | [`pask-gui-windows-x64.zip`](https://github.com/sundy-li/pask/releases/download/v0.1.0/pask-gui-windows-x64.zip) |
| Linux x64 | [`pask-cli-linux-x64.tar.gz`](https://github.com/sundy-li/pask/releases/download/v0.1.0/pask-cli-linux-x64.tar.gz) | [`pask-gui-linux-x64.tar.gz`](https://github.com/sundy-li/pask/releases/download/v0.1.0/pask-gui-linux-x64.tar.gz) |
| Android (arm64) | — | [`pask-gui-android-arm64.apk`](https://github.com/sundy-li/pask/releases/download/v0.1.0/pask-gui-android-arm64.apk) |
| Web | — | [`pask-gui-web.tar.gz`](https://github.com/sundy-li/pask/releases/download/v0.1.0/pask-gui-web.tar.gz) (`site/` plus the Linux x64 `pask-web` server) |

Unpack a CLI archive and put `pask` (or `pask.exe`) on your `PATH`. The web archive's `pask-web` serves the static site and streams answers; see [Native GUI](#native-gui) and [`gui/README.md`](./gui/README.md).

## Quick start

```bash
pask                                        # TUI with an empty input box
pask 'Rust 的所有权是什么'                     # TUI, first question already asked (same as -q '...')
echo '解读一下 Rust 的 owner 机制' | pask      # the same, question from stdin
pask -c glm,kimi 什么是 RAII                  # only these channels; several words are joined
pask login kimi                             # log in once for a channel that needs it
pask -o json -q '1+1=?' | jq -c 'select(.type == "answer")'   # one JSON event per line
```

Every channel gets each question at the same time. All questions in a run belong to the same conversation on every channel, so follow-ups like "举个例子" keep the context.

`--image PATH` (repeatable) sends images with the first question. Only 豆包 takes images so far:

```bash
pask -c doubao --image photo.jpg -q 图片里是什么？
```

In the TUI or line mode, `/new` starts a new conversation, `/help` lists commands, and `/exit` or Ctrl-D quits. Full flags, line-mode behavior, JSON events, and `--resume` are in the [CLI / TUI reference](./docs/cli-reference.md).

## Logging in

```bash
pask login kimi                 # also: glm, metaso, kagi, gpt, gemini, doubao
pask login glm --browser edge   # pick the browser: chrome, edge, chromium, ego (ego lite), or a path
pask logout kimi                # forget the saved session
```

`pask login <channel>` opens a Chrome, Edge, Chromium, or ego lite window on the site and waits while you log in there yourself. Once the site shows a login, pask saves the session in `~/.config/pask/sessions/<channel>.json` and closes the window. `pask logout <channel>` forgets that session. `qq` needs no login.

Cookie and localStorage details, browser-profile behavior, and per-channel limits are in the [CLI / TUI reference](./docs/cli-reference.md#logging-in).

## Interactive TUI

When stdout is a terminal, pask opens a TUI with one column per channel and an input box below for follow-ups. Answers stream into their columns as they arrive. Each column title shows the channel state and timing for the latest question.

Highlights:

- Enter sends the question; Shift-Enter, Alt-Enter, or Ctrl-J inserts a new line
- Click a link to open it; drag to copy a selection; double-click an answer to copy its markdown
- Tab / Shift-Tab or a click focuses a column; Ctrl-O shows only the focused channel
- ↑ ↓ walks this run's questions; the mouse wheel, Shift-↑ ↓, and PgUp / PgDn scroll
- Ctrl-C stops answers that are still coming, or quits when nothing is answering

The full keybinding and readline tables, markdown rendering, and `NO_COLOR` behavior are in the [CLI / TUI reference](./docs/cli-reference.md#tui).

## Native GUI

A native GUI built with [Native Shell (NSH)](https://nsh.dev) lives in [`gui/`](./gui/). It reuses the same Rust channel clients and login sessions as the CLI/TUI, and shows selected channels side by side with streaming Markdown, multi-turn follow-ups, solo mode, history, theme switching, and a login manager.

- **Desktop** (macOS, Windows, Linux): `cd gui && nsh run`
- **Android**: install [`pask-gui-android-arm64.apk`](https://github.com/sundy-li/pask/releases/download/v0.1.0/pask-gui-android-arm64.apk), or build with `just android`
- **Web**: the [v0.1.0 web archive](https://github.com/sundy-li/pask/releases/download/v0.1.0/pask-gui-web.tar.gz) contains the static site and `pask-web`. The browser talks to `pask-web` on the same origin; answers stream over SSE (`POST /api/ask/stream`):

```bash
tar -xzf pask-gui-web.tar.gz
./pask-gui-web/pask-web --dir pask-gui-web/site --port 8787
# open http://127.0.0.1:8787/
```

From a checkout:

```bash
cd gui
nsh package --target web
cargo build --release -p pask-gui --bin pask-web
../target/release/pask-web --dir .nsh/out/Pask --port 8787
```

See [`gui/README.md`](./gui/README.md) for packaging, tests, platform notes, and why the web build needs `pask-web`.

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
