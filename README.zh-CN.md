# pask

[English](./README.md) | 简体中文

**pask**（"poor man's ask"，穷人版提问）会把同一个问题同时发给多个 AI 助手，并把它们的回答并排展示，方便你对比、挑出最好的答案。它使用各个 AI 的免费网页版，因此不需要付费订阅，也不需要 API key。

pask 有两种用法：带图形界面的**桌面 / 手机应用**（macOS、Windows、Linux、Android），以及适合喜欢终端的用户的**命令行工具**。

![pask 应用：元宝、秘塔和智谱并排回答“解释一下 TCP 的三次握手”](docs/gui-desktop.png)

## 功能

- **一次提问，多个回答**：同时询问元宝、秘塔、智谱、Kimi、豆包、ChatGPT、Gemini 和 Kagi。
- **并排对比**：每个 AI 单独一列，回答边生成边显示。
- **连续追问**：可以继续追问，每个 AI 都会记住之前的对话。
- **无需订阅或 API key**：使用你已有的免费账号即可。元宝无需登录，秘塔和智谱以访客身份也能回答几次。
- **回答易读**：支持格式化文本、表格和代码高亮，一键复制任意回答。
- **专注查看与历史记录**：可以全宽查看单个回答，也可以回看之前问过的问题。
- **图片提问**：可以给问题附上图片（由豆包回答）。

## 下载

打开 [GitHub 最新版本页面](https://github.com/sundy-li/pask/releases/latest)，下载适合你设备的文件。大多数用户选择**应用**即可。

### 应用（图形界面）

| 你的设备 | 下载这个文件 | 下载后怎么打开 |
|---|---|---|
| macOS（Apple 芯片**和** Intel 都适用） | [pask-gui-macos-universal.zip](https://github.com/sundy-li/pask/releases/latest/download/pask-gui-macos-universal.zip) | 双击 zip 解压，然后打开 **Pask.app**。如果 macOS 拦截，请右键点击 **Pask.app** 选择**打开**。 |
| Windows（64 位） | [pask-gui-windows-x64.zip](https://github.com/sundy-li/pask/releases/latest/download/pask-gui-windows-x64.zip) | 右键点击 zip 选择**全部解压缩**，然后打开 **Pask** 文件夹里的 **Pask.exe**。 |
| Linux（64 位） | [pask-gui-linux-x64.tar.gz](https://github.com/sundy-li/pask/releases/latest/download/pask-gui-linux-x64.tar.gz) | 解压后，打开 **Pask** 文件夹里的 **Pask**（需要 GTK 4）。 |
| Android 手机（大多数手机） | [pask-gui-android-arm64.apk](https://github.com/sundy-li/pask/releases/latest/download/pask-gui-android-arm64.apk) | 在手机上下载后点击该文件，按提示允许安装。 |

### 命令行工具（终端）

| 你的电脑 | 下载这个文件 | 下载后怎么运行 |
|---|---|---|
| macOS，Apple 芯片（M1/M2/M3/M4） | [pask-cli-macos-arm64.tar.gz](https://github.com/sundy-li/pask/releases/latest/download/pask-cli-macos-arm64.tar.gz) | 解压后，在包含 `pask` 的文件夹中打开“终端”，运行 `./pask`。 |
| macOS，Intel 芯片 | [pask-cli-macos-x64.tar.gz](https://github.com/sundy-li/pask/releases/latest/download/pask-cli-macos-x64.tar.gz) | 解压后，在包含 `pask` 的文件夹中打开“终端”，运行 `./pask`。 |
| Windows（64 位） | [pask-cli-windows-x64.zip](https://github.com/sundy-li/pask/releases/latest/download/pask-cli-windows-x64.zip) | 解压后，在包含 `pask.exe` 的文件夹中打开 Windows Terminal 或 PowerShell，运行 `.\pask.exe`。 |
| Linux（64 位） | [pask-cli-linux-x64.tar.gz](https://github.com/sundy-li/pask/releases/latest/download/pask-cli-linux-x64.tar.gz) | 解压后，在包含 `pask` 的文件夹中打开终端，运行 `./pask`。 |

不确定自己的 Mac 是哪种芯片？点击苹果菜单 → **关于本机**：显示“芯片 Apple M…”就是 Apple 芯片，显示“处理器 Intel…”就是 Intel。

## 应用使用教程

![pask 应用欢迎页：在左侧选择 AI 助手，在底部输入问题](docs/gui-desktop-welcome.png)

**第 1 步：打开应用**，方法见上面的下载表格。

**第 2 步：登录想使用的 AI 助手。** 一开始可以先跳过：元宝无需登录，秘塔和智谱以访客身份也能回答几次。

- **macOS、Windows、Linux：** 点击左下角的 **Logins**，再点击某个助手旁的 **Login**。弹出的浏览器窗口中按平时的方式登录即可，完成后状态会变成 **Logged in**。
- **Android：** 点击左上角的 **☰**，再点**账号登录**，然后点击某个助手旁的**登录**。在应用内打开的页面上完成登录，保存登录后页面会自动关闭。

**第 3 步：提问并对比回答。**

1. 在左侧**渠道**中选择要提问的助手（Android 上点击 **+ 渠道**）。
2. 在底部输入框中输入问题，例如 `解释一下 TCP 的三次握手`，然后按 **Enter**（或点击发送）。也可以直接点击某个示例问题。
3. 每个助手在单独一列中回答，并排阅读即可对比。
4. 点击某一列的 **Solo** 可以全宽阅读单个回答，**Copy** 复制回答，**Retry** 重新提问。
5. 输入追问可以继续对话，点击 **New Chat**（Android：**+ 新对话**）开始新的对话。

## 命令行工具使用教程

**第 1 步：登录**（元宝、秘塔、智谱可以先不登录，见上文）：

```bash
./pask login kimi
```

会打开一个浏览器窗口，在里面完成登录，pask 会保存登录状态供下次使用。其他助手：`glm`、`metaso`、`doubao`、`gpt`、`gemini`、`kagi`。登录 ChatGPT（`gpt`）和 Gemini（`gemini`）后，请在终端按 Enter。

**第 2 步：提问：**

```bash
./pask '解释一下 TCP 的三次握手'
```

回答会并排显示，每个助手一列。想指定询问哪些助手：

```bash
./pask -c qq,metaso,glm '解释一下 TCP 的三次握手'
```

（`qq` 是元宝，`metaso` 是秘塔，`glm` 是智谱，`doubao` 是豆包，`gpt` 是 ChatGPT。）

**第 3 步：追问或退出：** 在底部输入框中输入下一个问题并按 Enter。输入 `/exit` 或按 Ctrl-D 退出。

![pask 命令行工具：元宝、秘塔、智谱和 Kimi 并排作答](docs/screenshot.png)

在 Windows 上，请把 `./pask` 换成 `.\pask.exe`。

## 许可证

可任选 [Apache License, Version 2.0](LICENSE-APACHE) 或 [MIT license](LICENSE-MIT) 之一授权使用。

想从源码编译或参与开发？请查看[开发文档](docs/development.md)。
