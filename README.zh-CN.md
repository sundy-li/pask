# pask

[English](./README.md) | 简体中文

pask 会把同一个问题同时发给多个网页 AI 搜索引擎，并把它们的回答并排展示，形成可多轮追问的对话。它通过普通 HTTP 直接调用各站点自己的网页 API；聊天过程中不会启动浏览器。你可以在终端里用 TUI，也可以在桌面、Android 和网页上使用原生 GUI。

![pask 的 TUI：元宝、秘塔、智谱和 Kimi 并排作答](docs/screenshot.png)

| 渠道 | 站点 | 网页搜索 | 登录 |
|---|---|---|---|
| `qq` | 元宝搜索 AI 模式, https://so.qq.com/ | 是 | 无需登录 |
| `metaso` | 秘塔 AI 搜索, https://metaso.cn/ | 是 | 访客可答几次；更多次数请运行 `pask login metaso` |
| `glm` | 智谱清言, https://chatglm.cn/ | 是 | 访客可答几次；更多次数请运行 `pask login glm` |
| `kimi` | Kimi, https://www.kimi.com/ | 是 | `pask login kimi` |
| `kagi` | Kagi Quick Answer，后续追问走 Kagi Assistant | 是 | `pask login kagi`，或提供 `kagi_session` cookie |
| `gpt` | ChatGPT, https://chatgpt.com/ | 由模型自行决定 | `pask login gpt` |
| `gemini` | Gemini, https://gemini.google.com/ | 由模型自行决定 | 访客在部分网络会被拦截；也可 `pask login gemini` |
| `doubao` | 豆包, https://www.doubao.com/ | 由模型自行决定 | `pask login doubao` |

未指定 `-c`、且配置文件里也没有 `channels` 时，pask 会询问 `qq` 和 `metaso`。

## 安装

### Cargo

```bash
cargo install pask-cli        # 从 crates.io 安装；会把 `pask` 命令放到 ~/.cargo/bin
cargo install --path .        # 从本地检出安装
```

也可以先 `cargo build --release`，再运行 `./target/release/pask`。

如果已安装 [`just`](https://github.com/casey/just)，运行 `just` 会列出常用快捷方式：`just build`、`just test`、`just check`、`just gui-dev`、`just gui-test`、`just android`、`just web-build` 等。

### 预编译包

从 [GitHub Releases `v0.1.0`](https://github.com/sundy-li/pask/releases/tag/v0.1.0) 下载 CLI 和 GUI 产物：

| 平台 | CLI | GUI |
|---|---|---|
| macOS（Apple 芯片） | [`pask-cli-macos-arm64.tar.gz`](https://github.com/sundy-li/pask/releases/download/v0.1.0/pask-cli-macos-arm64.tar.gz) | [`pask-gui-macos-universal.zip`](https://github.com/sundy-li/pask/releases/download/v0.1.0/pask-gui-macos-universal.zip)（同时支持 Apple 芯片和 Intel） |
| macOS（Intel） | [`pask-cli-macos-x64.tar.gz`](https://github.com/sundy-li/pask/releases/download/v0.1.0/pask-cli-macos-x64.tar.gz) | 同上，使用 universal GUI 压缩包 |
| Windows x64 | [`pask-cli-windows-x64.zip`](https://github.com/sundy-li/pask/releases/download/v0.1.0/pask-cli-windows-x64.zip) | [`pask-gui-windows-x64.zip`](https://github.com/sundy-li/pask/releases/download/v0.1.0/pask-gui-windows-x64.zip) |
| Linux x64 | [`pask-cli-linux-x64.tar.gz`](https://github.com/sundy-li/pask/releases/download/v0.1.0/pask-cli-linux-x64.tar.gz) | [`pask-gui-linux-x64.tar.gz`](https://github.com/sundy-li/pask/releases/download/v0.1.0/pask-gui-linux-x64.tar.gz) |
| Android（arm64） | — | [`pask-gui-android-arm64.apk`](https://github.com/sundy-li/pask/releases/download/v0.1.0/pask-gui-android-arm64.apk) |
| Web | — | [`pask-gui-web.tar.gz`](https://github.com/sundy-li/pask/releases/download/v0.1.0/pask-gui-web.tar.gz)（含 `site/` 以及 Linux x64 的 `pask-web` 服务） |

解开 CLI 压缩包后，把 `pask`（或 `pask.exe`）放到 `PATH` 中。网页压缩包里的 `pask-web` 会托管静态站点并流式返回答案；详见 [原生 GUI](#原生-gui) 和 [`gui/README.md`](./gui/README.md)。

## 快速开始

```bash
pask                                        # 打开 TUI，输入框为空
pask 'Rust 的所有权是什么'                     # 打开 TUI，并立刻提出第一个问题（等同于 -q '...'）
echo '解读一下 Rust 的 owner 机制' | pask      # 同上，问题来自 stdin
pask -c glm,kimi 什么是 RAII                  # 只询问这些渠道；多个词会拼成一句
pask login kimi                             # 需要登录的渠道先登录一次
pask -o json -q '1+1=?' | jq -c 'select(.type == "answer")'   # 每行一个 JSON 事件
```

每个渠道会同时收到同一个问题。一次运行中的所有提问，在每个渠道上都属于同一段对话，因此像“举个例子”这样的追问会保留上下文。

`--image PATH`（可重复）会把图片随第一个问题一起发送。目前只有豆包接收图片：

```bash
pask -c doubao --image photo.jpg -q 图片里是什么？
```

在 TUI 或逐行模式中，`/new` 开始新对话，`/help` 列出命令，`/exit` 或 Ctrl-D 退出。完整参数、逐行模式行为、JSON 事件和 `--resume` 见 [CLI / TUI 参考](./docs/cli-reference.md)。

## 登录

```bash
pask login kimi                 # 也可以是：glm、metaso、kagi、gpt、gemini、doubao
pask login glm --browser edge   # 指定浏览器：chrome、edge、chromium、ego（ego lite），或一个路径
pask logout kimi                # 忘掉已保存的会话
```

`pask login <channel>` 会打开 Chrome、Edge、Chromium 或 ego lite 窗口，等你在页面上自行完成登录。站点显示已登录后，pask 会把会话保存到 `~/.config/pask/sessions/<channel>.json` 并关闭窗口。`pask logout <channel>` 会忘掉该会话。`qq` 无需登录。

cookie / localStorage 细节、浏览器配置目录行为，以及各渠道限额，见 [CLI / TUI 参考](./docs/cli-reference.md#logging-in)。

## 交互式 TUI

当 stdout 是终端时，pask 会打开 TUI：每个渠道一列，下方是用于追问的输入框。答案会边生成边写入对应列。每列标题显示该渠道状态，以及最近一次提问的耗时。

要点：

- Enter 发送问题；Shift-Enter、Alt-Enter 或 Ctrl-J 插入换行
- 点击链接即可打开；拖选可复制；双击答案可复制其 markdown
- Tab / Shift-Tab 或单击可聚焦某一列；Ctrl-O 只显示当前聚焦的渠道
- ↑ ↓ 浏览本次运行中问过的问题；鼠标滚轮、Shift-↑ ↓ 和 PgUp / PgDn 用于滚动
- Ctrl-C 会停止仍在返回的答案；若当前没有渠道在作答，则退出

完整快捷键和 readline 表格、markdown 渲染以及 `NO_COLOR` 行为，见 [CLI / TUI 参考](./docs/cli-reference.md#tui)。

## 原生 GUI

基于 [Native Shell (NSH)](https://nsh.dev) 的原生 GUI 位于 [`gui/`](./gui/)。它复用与 CLI/TUI 相同的 Rust 渠道客户端和登录会话，并把所选渠道并排展示，支持流式 Markdown、多轮追问、单列模式、历史记录、主题切换和登录管理。

- **桌面**（macOS、Windows、Linux）：`cd gui && nsh run`
- **Android**：安装 [`pask-gui-android-arm64.apk`](https://github.com/sundy-li/pask/releases/download/v0.1.0/pask-gui-android-arm64.apk)，或用 `just android` 自行构建
- **Web**：[v0.1.0 网页压缩包](https://github.com/sundy-li/pask/releases/download/v0.1.0/pask-gui-web.tar.gz) 包含静态站点和 `pask-web`。浏览器通过同源接口访问 `pask-web`；答案经 SSE 流式返回（`POST /api/ask/stream`）：

```bash
tar -xzf pask-gui-web.tar.gz
./pask-gui-web/pask-web --dir pask-gui-web/site --port 8787
# 打开 http://127.0.0.1:8787/
```

从本地检出运行：

```bash
cd gui
nsh package --target web
cargo build --release -p pask-gui --bin pask-web
../target/release/pask-web --dir .nsh/out/Pask --port 8787
```

打包、测试、平台说明，以及网页版为何需要 `pask-web`，见 [`gui/README.md`](./gui/README.md)。

## 配置文件

pask 读取 `~/.config/pask/config.toml`（也可用 `$PASK_CONFIG` / `--config` 指定）。所有键都是可选的。一个最小示例：

```toml
# Channels asked when -c is not given.
channels = ["qq", "metaso", "glm", "kimi"]

[gpt]
temporary = true

[gemini]
temporary = true
```

完整的 `config.toml` 说明，包括 cookie、浏览器路径、TUI 主题，以及 `~/.config/pask/` 目录布局，见 [CLI / TUI 参考](./docs/cli-reference.md#config-file)。

## 文档

- [CLI / TUI 参考](./docs/cli-reference.md) — 参数、TUI 快捷键、登录 cookie、`config.toml`、NDJSON 事件、`--resume`、限额
- [渠道协议](./docs/channel-protocols.md) — 从浏览器抓取的网页 API，以及 DeepSeek 与 Google AI Mode 说明
- [GUI README](./gui/README.md) — 桌面、Android 和网页（`pask-web` SSE 流式传输）

## 许可证

可任选 [Apache License, Version 2.0](LICENSE-APACHE) 或 [MIT license](LICENSE-MIT) 之一授权使用。
