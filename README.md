# pask

English | [简体中文](./README.zh-CN.md)

**pask** ("poor man's ask") asks several AI assistants the same question at once and shows their answers side by side, so you can compare them and pick the best one. It uses the free web versions of each AI, so you don't need a paid subscription or an API key.

There is a **desktop / mobile app** with a graphical interface for macOS, Windows, Linux and Android, and a **command-line tool** for people who like the terminal.

![pask app: 元宝, 秘塔 and 智谱 answering "解释一下 TCP 的三次握手" side by side](docs/gui-desktop.png)

## Features

- **One question, many answers**: ask 元宝, 秘塔, 智谱, Kimi, 豆包, ChatGPT, Gemini and Kagi at the same time.
- **Side-by-side comparison**: every AI gets its own column, and answers appear as they are written.
- **Follow-up questions**: keep asking, and each AI remembers the conversation.
- **No subscription or API key**: use the free accounts you already have. 元宝 works without any login, and 秘塔 and 智谱 answer a few questions as guests.
- **Readable answers**: formatted text, tables and highlighted code; copy any answer with one click.
- **Focus and history**: view a single answer full width, and revisit earlier questions.
- **Pictures**: attach images to a question (answered by 豆包).

## Download

Go to the [latest release on GitHub](https://github.com/sundy-li/pask/releases/latest) and download the file for your device. Most people want the **app**.

### App (graphical interface)

| Your device | Download this file | How to open it |
|---|---|---|
| macOS (Apple silicon **and** Intel) | [pask-gui-macos-universal.zip](https://github.com/sundy-li/pask/releases/latest/download/pask-gui-macos-universal.zip) | Double-click the zip, then open **Pask.app**. If macOS blocks it, right-click **Pask.app** and choose **Open**. |
| Windows (64-bit) | [pask-gui-windows-x64.zip](https://github.com/sundy-li/pask/releases/latest/download/pask-gui-windows-x64.zip) | Right-click the zip → **Extract All**, then open **Pask.exe** in the **Pask** folder. |
| Linux (64-bit) | [pask-gui-linux-x64.tar.gz](https://github.com/sundy-li/pask/releases/latest/download/pask-gui-linux-x64.tar.gz) | Extract the archive, then open **Pask** in the **Pask** folder (needs GTK 4). |
| Android phone (most phones) | [pask-gui-android-arm64.apk](https://github.com/sundy-li/pask/releases/latest/download/pask-gui-android-arm64.apk) | Download it on the phone, tap the file, and allow the installation when asked. |

### Command-line tool (terminal)

| Your computer | Download this file | How to run it |
|---|---|---|
| macOS, Apple silicon (M1/M2/M3/M4) | [pask-cli-macos-arm64.tar.gz](https://github.com/sundy-li/pask/releases/latest/download/pask-cli-macos-arm64.tar.gz) | Extract it, open Terminal in the folder that contains `pask`, and run `./pask`. |
| macOS, Intel | [pask-cli-macos-x64.tar.gz](https://github.com/sundy-li/pask/releases/latest/download/pask-cli-macos-x64.tar.gz) | Extract it, open Terminal in the folder that contains `pask`, and run `./pask`. |
| Windows (64-bit) | [pask-cli-windows-x64.zip](https://github.com/sundy-li/pask/releases/latest/download/pask-cli-windows-x64.zip) | Extract it, open the folder that contains `pask.exe` in Windows Terminal or PowerShell, and run `.\pask.exe`. |
| Linux (64-bit) | [pask-cli-linux-x64.tar.gz](https://github.com/sundy-li/pask/releases/latest/download/pask-cli-linux-x64.tar.gz) | Extract it, open a terminal in the folder that contains `pask`, and run `./pask`. |

Not sure which Mac you have? Open the Apple menu → **About This Mac**: "Chip Apple M…" means Apple silicon, "Processor Intel…" means Intel.

## How to use the app

![pask app welcome screen: choose AI assistants on the left and type a question at the bottom](docs/gui-desktop-welcome.png)

**Step 1. Open the app** as described in the download table.

**Step 2. Log in to the AI assistants you want to use.** You can skip this at first: 元宝 needs no login, and 秘塔 and 智谱 work as guests for a few questions.

- **macOS, Windows, Linux:** click **Logins** at the bottom left. Click **Login** next to an assistant; a browser window opens where you log in as usual. When it is done, the status changes to **Logged in**.
- **Android:** tap **☰** at the top left, then **账号登录**, then **登录** next to an assistant. Log in on the page that opens inside the app; it closes by itself when the login is saved.

**Step 3. Ask a question and compare the answers.**

1. Choose the assistants you want to ask under **渠道** on the left (on Android, tap **+ 渠道**).
2. Type your question in the box at the bottom, for example `解释一下 TCP 的三次握手`, and press **Enter** (or tap send). You can also click one of the example questions.
3. Each assistant answers in its own column. Read them side by side to compare.
4. Click **Solo** on a column to read one answer full width, **Copy** to copy it, or **Retry** to ask again.
5. Type a follow-up question to continue, or click **New Chat** (Android: **+ 新对话**) to start fresh.

## How to use the command-line tool

**Step 1. Log in** (optional for 元宝, 秘塔 and 智谱, see above):

```bash
./pask login kimi
```

A browser window opens. Log in there, and pask saves the login for next time. Other assistants: `glm`, `metaso`, `doubao`, `gpt`, `gemini`, `kagi`. For ChatGPT (`gpt`) and Gemini (`gemini`), press Enter in the terminal after logging in.

**Step 2. Ask a question:**

```bash
./pask '解释一下 TCP 的三次握手'
```

The answers appear side by side, one column per assistant. To choose which assistants to ask:

```bash
./pask -c qq,metaso,glm '解释一下 TCP 的三次握手'
```

(`qq` is 元宝, `metaso` is 秘塔, `glm` is 智谱, `doubao` is 豆包, `gpt` is ChatGPT.)

**Step 3. Follow up or quit:** type your next question in the box at the bottom and press Enter. Type `/exit` or press Ctrl-D to quit.

![pask command-line tool: 元宝, 秘塔, 智谱 and Kimi answering side by side](docs/screenshot.png)

On Windows, type `.\pask.exe` instead of `./pask`.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT license](LICENSE-MIT) at your option.

Want to build from source or contribute? See the [Development Guide](docs/development.md).
