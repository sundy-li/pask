# pask

[English](./README.md) | 简体中文

**pask**（"poor man's ask"，穷人版提问）会把同一个问题同时发给多个网页版 AI 模型，并把它们的回答并排展示，方便你对比和继续追问。它直接调用各站点网页自己使用的接口，因此不需要付费订阅，也不需要 API key：用你在各站点已有的免费账号登录即可；部分渠道（元宝，以及访客身份的秘塔、智谱）甚至无需登录就能回答。

你可以在终端里以 TUI 方式使用，也可以在 Windows、macOS、Linux、Android 和网页上使用基于 [Native Shell (NSH)](https://nsh.dev) 的原生 GUI。

![pask 桌面 GUI：元宝、秘塔和智谱并排回答“解释一下 TCP 的三次握手”](docs/gui-desktop.png)

![pask 的 TUI：元宝、秘塔、智谱和 Kimi 并排作答](docs/screenshot.png)

## 目录

- [支持的渠道](#支持的渠道)
- [安装](#安装)
- [快速开始](#快速开始)
- [更多 CLI / TUI 用法](#更多-cli--tui-用法)
- [原生 GUI](#原生-gui)
- [配置文件](#配置文件)
- [文档](#文档)

## 支持的渠道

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

未指定 `-c`、且配置文件里也没有 `channels` 时，CLI 会询问 `qq` 和 `metaso`。桌面和网页 GUI 默认选中 `qq`、`metaso`、`glm` 和 `doubao`；Android 应用默认选中 `qq`、`metaso`、`glm` 和 `kimi`。

## 安装

### 预编译包（推荐）

从[最新的 GitHub Release](https://github.com/sundy-li/pask/releases/latest)下载适合你平台的 CLI 或 GUI。下表链接始终指向最新版本：

| 平台 | CLI | GUI |
|---|---|---|
| macOS（Apple 芯片） | [`pask-cli-macos-arm64.tar.gz`](https://github.com/sundy-li/pask/releases/latest/download/pask-cli-macos-arm64.tar.gz) | [`pask-gui-macos-universal.zip`](https://github.com/sundy-li/pask/releases/latest/download/pask-gui-macos-universal.zip)（`Pask.app`，同时支持 Apple 芯片和 Intel） |
| macOS（Intel） | [`pask-cli-macos-x64.tar.gz`](https://github.com/sundy-li/pask/releases/latest/download/pask-cli-macos-x64.tar.gz) | 同上，使用 universal 的 `Pask.app` 压缩包 |
| Windows x64 | [`pask-cli-windows-x64.zip`](https://github.com/sundy-li/pask/releases/latest/download/pask-cli-windows-x64.zip) | [`pask-gui-windows-x64.zip`](https://github.com/sundy-li/pask/releases/latest/download/pask-gui-windows-x64.zip)（`Pask/Pask.exe`） |
| Linux x64 | [`pask-cli-linux-x64.tar.gz`](https://github.com/sundy-li/pask/releases/latest/download/pask-cli-linux-x64.tar.gz) | [`pask-gui-linux-x64.tar.gz`](https://github.com/sundy-li/pask/releases/latest/download/pask-gui-linux-x64.tar.gz)（`Pask/Pask`，需要 GTK 4） |
| Android（arm64） | — | [`pask-gui-android-arm64.apk`](https://github.com/sundy-li/pask/releases/latest/download/pask-gui-android-arm64.apk) |
| Web | — | [`pask-gui-web.tar.gz`](https://github.com/sundy-li/pask/releases/latest/download/pask-gui-web.tar.gz)（含 `site/` 以及 Linux x64 的 `pask-web` 服务） |

**CLI。** 解开压缩包，把 `pask`（或 `pask.exe`）放到 `PATH` 中的某个目录：

```bash
# macOS / Linux（以 Linux x64 为例）
tar -xzf pask-cli-linux-x64.tar.gz
mkdir -p ~/.local/bin && cp pask-linux-x64/pask ~/.local/bin/
pask --version
```

```powershell
# Windows：解开 pask-cli-windows-x64.zip 后，在解压出的目录中运行
.\pask-windows-x64\pask.exe --version
```

**桌面 GUI。**

- **macOS**：解压 `pask-gui-macos-universal.zip`，把 `Pask.app` 拖到“应用程序”。应用使用临时（ad-hoc）签名，首次打开时 macOS 可能会拦截；请右键点击 `Pask.app` 选择**打开**，或在“系统设置 → 隐私与安全性”中允许打开。
- **Windows**：解压 `pask-gui-windows-x64.zip`，运行 `Pask\Pask.exe`。
- **Linux**：解开 `pask-gui-linux-x64.tar.gz`，运行 `./Pask/Pask`。需要 GTK 4 运行库（Debian/Ubuntu 上例如 `libgtk-4-1`）。

**Android。** 在手机上下载 `pask-gui-android-arm64.apk` 并打开安装。Android 会提示你允许所用浏览器或文件管理器安装应用。

**Web。** 网页压缩包包含静态站点和 `pask-web`。`pask-web` 是一个小型 Linux x64 服务，负责托管站点并把真实回答流式传给浏览器：

```bash
tar -xzf pask-gui-web.tar.gz
./pask-gui-web/pask-web --dir pask-gui-web/site --port 8787
# 打开 http://127.0.0.1:8787/
```

如果不用 `pask-web`，普通静态托管只能展示同样的界面和演示回答，因为浏览器无法直接调用这些 AI 站点。详见 [`gui/README.md`](./gui/README.md#why-the-web-build-needs-pask-web)。

### 从源码构建

需要 [Rust](https://rustup.rs/)（edition 2024）。构建 GUI 还需要 [`nsh` 命令行工具](https://nsh.dev/docs/installation)。

```bash
git clone https://github.com/sundy-li/pask.git
cd pask

# CLI
cargo install --path .          # 把 `pask` 安装到 ~/.cargo/bin
# 或者：cargo build --release --bin pask   → ./target/release/pask

# 桌面 GUI（macOS、Windows、Linux）
cd gui && nsh run
```

`cargo install pask-cli` 会从 crates.io 安装 CLI，但 crates.io 上的版本可能落后于 GitHub Releases。

如果已安装 [`just`](https://github.com/casey/just)，运行 `just` 会列出常用快捷方式：

| 命令 | 作用 |
|---|---|
| `just build` | 构建 CLI（release） |
| `just install` | 把 CLI 安装到 `~/.cargo/bin` |
| `just gui-dev` | 以热重载方式运行桌面 GUI |
| `just gui-package` | 为当前平台打包桌面 GUI |
| `just android` | 构建 Android APK（arm64-v8a） |
| `just web-build` | 把静态网站构建到 `gui/.nsh/out/Pask` |
| `just web --port 8787` | 构建网站并用 `pask-web` 启动 |
| `just test`、`just check` | 运行测试，或运行 CI 中的全部检查 |

## 快速开始

### 第 1 步：登录要使用的渠道

元宝（`qq`）无需登录，秘塔（`metaso`）和智谱（`glm`）以访客身份也能回答几次，所以你可以马上试用 pask。其他渠道，或者想让秘塔、智谱回答更多次时，登录一次即可。

**CLI / TUI：**

```bash
pask login kimi                 # 也可以是：glm、metaso、kagi、gpt、gemini、doubao
pask login glm --browser edge   # 指定浏览器：chrome、edge、chromium、ego（ego lite），或一个路径
pask logout kimi                # 忘掉已保存的会话
```

`pask login <channel>` 会打开一个浏览器窗口访问该站点。请在页面上自行完成登录（扫码、短信、密码等，以站点要求为准）。pask 会把会话保存到 `~/.config/pask/sessions/<channel>.json` 并关闭窗口。登录 ChatGPT 和 Gemini 时，登录完成后请在终端按 Enter（或关闭那个浏览器窗口）。

**桌面 GUI 和网页：** 点击左侧边栏底部的 **Logins**。每个渠道会显示当前状态（`Ready`、`Guest`、`Logged in`、`Login needed`）；点击渠道旁的 **Login** 会打开同样的登录浏览器窗口，点击 **Logout** 可退出登录。需要登录的回答列上也会显示 **Login** 按钮。在网页版中，登录浏览器会在运行 `pask-web` 的机器上打开。

**Android：** 打开菜单（☰），点击**账号登录**，再点击渠道旁的**登录**。登录页会在应用内打开，检测到登录后 pask 会自动保存登录态。

GUI 和 CLI 共用同一份已保存的会话，登录一次两边都能用。

### 第 2 步：提出第一个问题

**CLI / TUI：**

```bash
pask '解释一下 TCP 的三次握手'                  # 询问默认渠道（qq、metaso）
pask -c qq,metaso,glm '解释一下 TCP 的三次握手'   # 指定渠道
```

TUI 会为每个渠道打开一列，回答并排流式显示。在输入框中输入追问，例如 `为什么不是两次？`，然后按 Enter；每个渠道都会保留自己的对话，因此追问会延续上下文。`/new` 开始新对话，`/help` 列出命令，`/exit` 或 Ctrl-D 退出。

**桌面 GUI 和网页：**

1. 在欢迎页（“一次提问，多个 AI 一起回答”）左侧边栏的**渠道**中选择要提问的渠道。
2. 在底部输入框（“输入问题，同时问多个渠道…”）中输入问题并按 Enter，或直接点击某个示例问题。
3. 每个选中的渠道占一列，回答以 Markdown 形式流式显示，支持代码高亮，并显示耗时。
4. 对比各列回答。点击某一列的 **Solo**（或右上角的 **Solo**）可以全宽阅读单个回答，**Copy** 复制回答，**Retry** 重新提问。输入追问可继续所有对话，点击 **New Chat** 开始新对话。之前问过的问题会列在 **History** 中。

![pask 桌面 GUI 欢迎页：渠道选择和示例问题](docs/gui-desktop-welcome.png)

**Android：** 在底部输入框（“发消息，同时问多个 AI...”）中输入问题。点击渠道标签查看单个回答，或点击**对比**标签对比回答；点击 **+ 渠道** 可以调整渠道。

## 更多 CLI / TUI 用法

```bash
pask                                        # 打开 TUI，输入框为空
echo '解读一下 Rust 的 owner 机制' | pask      # 第一个问题来自 stdin
pask -c glm,kimi 什么是 RAII                  # 只询问这些渠道；多个词会拼成一句
pask -o json -q '1+1=?' | jq -c 'select(.type == "answer")'   # 每行一个 JSON 事件
```

每个渠道会同时收到同一个问题。一次运行中的所有提问，在每个渠道上都属于同一段对话，因此追问会保留上下文。

`--image PATH`（可重复）会把图片随第一个问题一起发送。目前只有豆包接收图片：

```bash
pask -c doubao --image photo.jpg -q 图片里是什么？
```

### 交互式 TUI

当 stdout 是终端时，pask 会打开 TUI：每个渠道一列，下方是用于追问的输入框。答案会边生成边写入对应列。每列标题显示该渠道状态，以及最近一次提问的耗时。

要点：

- Enter 发送问题；Shift-Enter、Alt-Enter 或 Ctrl-J 插入换行
- 点击链接即可打开；拖选可复制；双击答案可复制其 markdown
- Tab / Shift-Tab 或单击可聚焦某一列；Ctrl-O 只显示当前聚焦的渠道
- ↑ ↓ 浏览本次运行中问过的问题；鼠标滚轮、Shift-↑ ↓ 和 PgUp / PgDn 用于滚动
- Ctrl-C 会停止仍在返回的答案；若当前没有渠道在作答，则退出

完整参数、逐行模式行为、快捷键、JSON 事件和 `--resume` 见 [CLI / TUI 参考](./docs/cli-reference.md)。

## 原生 GUI

[`gui/`](./gui/) 中的原生 GUI 复用与 CLI/TUI 相同的 Rust 渠道客户端和登录会话。它把所选渠道并排展示，支持流式 Markdown、多轮追问、单列模式、历史记录、主题切换、登录管理，以及桌面和 Android 上的图片附件（仅豆包支持）。

从本地检出运行：

```bash
cd gui
nsh run                                  # 桌面

# 网页版，从本地检出构建：
nsh package --target web
cargo build --release -p pask-gui --bin pask-web
../target/release/pask-web --dir .nsh/out/Pask --port 8787
```

预编译应用见[安装](#安装)；打包、测试、平台说明，以及网页版为何需要 `pask-web`，见 [`gui/README.md`](./gui/README.md)。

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
