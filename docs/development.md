# Development guide

How to build, run, test and package pask from source. For installing and using the released apps, see the [README](../README.md) ([简体中文](../README.zh-CN.md)).

The repository holds two crates:

- the `pask` CLI / TUI (`src/`, crate `pask-cli`)
- the GUI (`gui/`, crate `pask-gui`), built with [Native Shell (NSH)](https://nsh.dev) for macOS, Windows, Linux, Android and the web

Agent notes on the layout, channels and gotchas are in [`AGENTS.md`](../AGENTS.md).

## Prerequisites

- [Rust](https://rustup.rs/) (edition 2024)
- For the GUI: the [`nsh` CLI](https://nsh.dev/docs/installation)
- Optional: [`just`](https://github.com/casey/just) for the task shortcuts below

```bash
git clone https://github.com/sundy-li/pask.git
cd pask
```

## CLI

```bash
cargo build --release --bin pask    # ./target/release/pask
cargo install --path .             # installs `pask` into ~/.cargo/bin
```

`cargo install pask-cli` installs from crates.io, which may lag behind the GitHub releases.

Usage, flags, TUI keys, login, `config.toml` and JSON output are documented in the [CLI / TUI reference](./cli-reference.md). Each channel's captured web API is in [channel protocols](./channel-protocols.md).

## Desktop GUI

```bash
cd gui
nsh run                      # or: cargo run --manifest-path gui/Cargo.toml
nsh dev                      # hot reload
PASK_GUI_MOCK=1 nsh dev      # mock answers, no network or logins needed
```

The GUI reuses the CLI's Rust channel clients and the sessions saved by `pask login`.

### Packaging

```bash
cd gui
nsh package --target macos --sign -    # Pask.app; run on macOS (--arch universal for Apple silicon + Intel)
nsh package --target windows           # Pask.exe + zip
nsh package --target linux             # GTK 4 directory + .tar.gz
nsh package --target android --abi arm64-v8a   # Android APK
```

Platform notes (cross-compiling, macOS builds) are in [`gui/README.md`](../gui/README.md#platform-status).

## Web build and `pask-web`

`nsh package --target web` builds the GUI as a static site in `gui/.nsh/out/Pask/`. Browsers cannot call the AI sites directly (CORS, and page code cannot set `Cookie` / `User-Agent`), so the site needs `pask-web`: a small server that serves the site and runs the real channels through a same-origin `/api`, using the logins saved by `pask login` on the server machine.

```bash
cd gui
nsh package --target web
cargo build --release -p pask-gui --bin pask-web
../target/release/pask-web --dir .nsh/out/Pask --port 8787
# open http://127.0.0.1:8787/
```

The [web archive on GitHub Releases](https://github.com/sundy-li/pask/releases/latest/download/pask-gui-web.tar.gz) contains the prebuilt `site/` and a Linux x64 `pask-web`:

```bash
tar -xzf pask-gui-web.tar.gz
./pask-gui-web/pask-web --dir pask-gui-web/site --port 8787
```

`pask-web` listens on `127.0.0.1` by default; pass `--host 0.0.0.0` only on a trusted network, because anyone who can reach it can use the saved logins. Without `pask-web`, a plain static host shows the UI with demo answers only. Details, the API endpoints and SSE streaming are in [`gui/README.md`](../gui/README.md#web-nsh-web-target).

## `just` recipes

Run `just` to list them.

| Recipe | What it does |
|---|---|
| `just build` | build the CLI (release) |
| `just install` | install the CLI into `~/.cargo/bin` |
| `just gui-dev` | run the desktop GUI with hot reload |
| `just gui-mock` / `just gui-mock-mobile` | run the GUI with mock answers (desktop / mobile layout) |
| `just gui-check` | check the GUI crates |
| `just gui-package` | package the desktop GUI for this platform |
| `just android` | build the Android APK (arm64-v8a) |
| `just web-build` | build the static web site into `gui/.nsh/out/Pask` |
| `just web --port 8787` | build the web site and serve it with `pask-web` |
| `just fmt` / `just fmt-check` | format, or check formatting |
| `just lint` | `cargo clippy --workspace --all-targets` |
| `just test` | `cargo test --workspace` |
| `just check` | lint, Rust tests and GUI tests |
| `just clean` | remove `target/`, `gui/.nsh/`, `dist/` |

## Tests

```bash
cargo test --workspace
cd gui && PASK_GUI_MOCK=1 nsh test    # headless GUI tests with mock answers
```

## Releases

Pushing a `v*` tag runs [`.github/workflows/release.yml`](../.github/workflows/release.yml), which builds and publishes:

| File | Contents |
|---|---|
| `pask-cli-linux-x64.tar.gz`, `pask-cli-macos-arm64.tar.gz`, `pask-cli-macos-x64.tar.gz`, `pask-cli-windows-x64.zip` | CLI binary |
| `pask-gui-macos-universal.zip`, `pask-gui-windows-x64.zip`, `pask-gui-linux-x64.tar.gz` | desktop GUI |
| `pask-gui-android-arm64.apk` | Android app |
| `pask-gui-web.tar.gz` | web site + Linux x64 `pask-web` |

## Other documentation

- [CLI / TUI reference](./cli-reference.md)
- [Channel protocols](./channel-protocols.md)
- [GUI README](../gui/README.md)
