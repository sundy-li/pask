# CLI / TUI reference

Detailed command-line, TUI, login, config, output, and limit documentation for `pask`. For a product overview and quick start, see the [README](../README.md). Channel web API notes live in [channel-protocols.md](./channel-protocols.md).

## Asking questions

The first question comes from `-q`. Without `-q`, when stdin is not a terminal, the whole of stdin is the first question (it may span several lines). Without either, pask starts at an empty prompt.

pask picks one of two views:

- **TUI** when stdout is a terminal, unless `--no-tui` or a JSON `-o` is given. With stdin piped, keys are read from the terminal (`/dev/tty`), so `echo question | pask` still opens the TUI.
- **Line mode** otherwise, for example `pask -q ... | jq`. It prints answers in the `-o` format and reads follow-up questions one per line: from stdin when it is piped and a question is given (as words or `-q`), or else from the prompt. A lone `login` or `logout` word is the subcommand; ask that with `-q`.

These commands work in both views:

| Input | Effect |
|---|---|
| `/new` | start a new conversation on every channel |
| `/exit`, Ctrl-D on an empty line | quit |
| Ctrl-C while answering | stop the answers still coming |
| `/help` | show the commands |
| `/only [channel]`, `/all` | TUI only: show and ask only one channel (default: the focused column), or every channel again |

A channel that cannot connect (not logged in, network error) still gets its column or its `error` event, and answers every question with the reason, such as ``not logged in to Kimi; run `pask login kimi` to log in (opens https://www.kimi.com/)``.

`--image PATH` (repeatable) sends images with the first question. Only 豆包 takes images so far; the other channels answer that question with an error instead of answering it without the images. 元宝's upload endpoint needs the page's device fingerprint (see [元宝](./channel-protocols.md#元宝)), so it gets no images.

```bash
pask -c doubao --image photo.jpg -q 图片里是什么？
```

## TUI

The TUI shows one column per channel side by side, with an input box below for follow-ups. Answers stream into their columns as they arrive; with `-o text`, each answer shows only when it is complete.

Each column title shows the channel's state and its timing for the latest question, for example `元宝 ✓ first 5.6s · total 7.4s` (below 40 columns only the total is shown):

- `…` answering, `✓` done, `✗` error, `■` stopped
- `first` time to the first piece of answer text
- `total` total time; it counts up while the channel answers and stops when it finishes

| Key | Effect |
|---|---|
| Enter | send the question to every channel shown (while answering, wait or press Ctrl-C first) |
| Shift-Enter, Alt-Enter, Ctrl-J | new line in the question; the input box grows up to 8 rows. Shift-Enter needs a terminal with the kitty keyboard protocol (Ghostty, kitty, WezTerm, iTerm2 with "Report keys using CSI u"); Ctrl-J works in every terminal. Pasted text keeps its line breaks |
| Click a link | open it in the default browser, even when it wraps over several rows; links are underlined |
| Drag | select text and copy it to the clipboard, with the answer's own line breaks (not the wrapping); dragging past the top or bottom scrolls |
| Double-click an answer | copy the whole answer as markdown |
| Mouse wheel | scroll the column under the pointer |
| Click, Tab, Shift-Tab | focus a column |
| Ctrl-O | single-column mode: only the focused channel, full width, and only it gets the next questions. Tab / Shift-Tab switch to the next channel; Ctrl-O again shows every channel |
| ↑ ↓ | go through the questions sent in this run (the text being written comes back after the newest). In a question of several lines ↑ ↓ first move between its lines |
| Shift-↑ ↓, PgUp PgDn | scroll the focused column; scrolling back to the end follows new text again |
| Ctrl-C | stop the answers still coming; quit when nothing is answering |

The input box takes the usual readline (emacs-mode) keys:

| Key | Effect |
|---|---|
| Ctrl-A / Ctrl-E, Home / End | cursor to the start / end of the line |
| Ctrl-B / Ctrl-F, ← → | cursor one char back / forward |
| Alt-B / Alt-F, Alt-← → or Ctrl-← → | cursor one word back / forward |
| Ctrl-W | cut the word before the cursor (up to whitespace, like bash) |
| Alt-Backspace / Alt-D | cut the word before / after the cursor (stops at punctuation too) |
| Ctrl-U / Ctrl-K | cut from the cursor to the start / end of the line; Ctrl-K at a line end joins the next line |
| Ctrl-Y | paste the last cut text |
| Ctrl-H, Backspace / Ctrl-D, Delete | delete the char before / under the cursor |
| Ctrl-T | swap the two chars around the cursor |

On macOS the Alt keys need Option set to send Esc+ (iTerm2: Profiles → Keys; Terminal.app: "Use Option as Meta key"). pask copies with `pbcopy` on macOS, `wl-copy`, `xclip` or `xsel` on Linux, and otherwise with the OSC 52 escape. The terminal's own selection still works with Option-drag (iTerm2, Terminal.app) or Shift-drag (most other terminals), but it copies the screen as wrapped and across columns.

In single-column mode the hidden channels keep their conversations; they just miss the questions asked meanwhile.

Answers are drawn as markdown: headings, **bold**, *italic*, ~~strikethrough~~, `inline code`, fenced code blocks on a band with their language on the first row and syntax colors for that language (syntect's bundled syntaxes: Rust, Python, JavaScript/TypeScript, Go, C/C++, Java, shell, SQL, JSON, YAML and more; 24-bit colors when `COLORTERM=truecolor`, else the nearest of 256), lists, quotes, rules and tables; a `[text](url)` link shows its text and opens its URL. Copying a selection copies the text as shown; a double-click copies the answer's markdown. Questions use navy on pale blue, with a blank line before the answer when space permits. Wider panes add horizontal padding. The focused column has a rounded blue border and a blue tab;  `[theme]` in the config file changes these colors. With `NO_COLOR` set (https://no-color.org) the TUI uses no colors and shows both in reverse video, unless `[theme] color = "always"`.

## Logging in

```bash
pask login kimi                 # also: glm, metaso, kagi, gpt, gemini, doubao
pask login glm --browser edge   # pick the browser: chrome, edge, chromium, ego (ego lite), or a path
pask logout kimi                # forget the saved session
```

`pask login <channel>` opens a Chrome, Edge, Chromium or ego lite window on the site and waits while you log in there yourself (QR code, SMS, captcha: whatever the site asks). Once the site's cookies or localStorage show a login, pask saves them, closes the window, and exits. Ctrl-C, closing the window, or 15 minutes without a login cancels it.

`pask logout <channel>` deletes only the saved login file. It does not sign the browser out or clear credentials supplied in config or the environment. For 秘塔, if `[metaso] cookie` is still set, remove that key to return to guest mode.

`gpt` and `gemini` sign in through Google's page, which refuses a browser that has a DevTools port open ("This browser or app may not be secure"). For them the window opens without the port: log in, then press Enter in the terminal (or quit the browser). pask then stops that browser, opens the same profile again with the port for a moment, reads the login, and closes it.

pask opens the first of: `--browser`, `[browser] path`, your system default browser when it is Chrome, Edge, Chromium or ego lite, and the first of those installed. If a site's captcha misbehaves in one browser, try another with `--browser`.

The window uses pask's own browser profile (`~/.config/pask/browser` for Chrome, `browser-edge` / `browser-chromium` for the others), apart from your everyday profile, so your own browser keeps running. pask reads the site's cookies from the browser while you log in, and touches the page itself (for localStorage) only once the cookies show a login. If a pask browser window is still open from an earlier `pask login` (one that failed or was cancelled, say), pask uses that window instead of starting a new one, so a login you already finished there is picked up at once. That profile keeps the login, so running `pask login` again after a session expires usually finishes on its own. Sessions are saved in `~/.config/pask/sessions/<channel>.json` (mode 600) and are never printed.

| Channel | Logged in when | Saved |
|---|---|---|
| `kimi` | localStorage has `access_token` and `refresh_token` | those two values; pask refreshes the 15-minute `access_token` itself and saves the new pair |
| `glm` | cookies `chatglm_token` and `chatglm_refresh_token` are set and the token is not a guest's (guest tokens carry `is_guest: true`) | all chatglm.cn cookies and the page's device id `chatglm-deid`; pask refreshes the token itself and saves the new pair |
| `metaso` | cookies `uid` and `sid` are set | all metaso.cn cookies; they are used before `[metaso] cookie` |
| `kagi` | cookie `kagi_session` is set | all kagi.com cookies; `kagi_session` is used before `[kagi] session` |
| `gpt` | cookie `__Secure-next-auth.session-token` (or its `.0`, `.1` parts) is set | all chatgpt.com cookies and the page's `accessToken` from `/api/auth/session` (valid 10 days); pask gets a new one from the session cookie and saves it |
| `gemini` | cookies `__Secure-1PSID` and `__Secure-1PSIDTS` are set | all google.com cookies; when the page stops showing a login, pask renews `__Secure-1PSIDTS` through `accounts.google.com/RotateCookies` and saves it |
| `doubao` | cookie `sessionid` is set | all doubao.com cookies |

Logging in drives a site's web API with your account, which its terms may not allow; use an account you are fine with.

## Config file

pask reads a TOML file from the first of: `--config <path>`, `$PASK_CONFIG`, `~/.config/pask/config.toml` (`$XDG_CONFIG_HOME/pask/config.toml` when that is set). A missing default file is fine; a missing file named by `--config` or `$PASK_CONFIG` is an error, and so are unknown keys. Every key is optional.

```toml
# Channels asked when -c is not given.
channels = ["qq", "metaso", "glm", "kimi"]

[kagi]
# The kagi_session cookie: the bare value, "kagi_session=...", or a whole pasted Cookie header.
session = "..."

[metaso]
# The Cookie header of a browser logged in to metaso.cn, for more than the few answers
# metaso gives visitors. A `pask login metaso` session is used before this.
cookie = "..."

[gpt]
# Ask ChatGPT in temporary chats, which stay out of your ChatGPT history and memory
# (follow-ups still work). Default: true; false asks in normal chats.
temporary = true

[gemini]
# Ask Gemini in temporary chats, which stay out of your Gemini history (follow-ups still
# work). Default: true; false asks in normal chats.
temporary = true

[browser]
# The browser `pask login` opens. Default: the system default browser when it is
# Chrome, Edge, Chromium or ego lite, else the first of those installed. `--browser` overrides it.
path = "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge"

[theme]
# TUI colors: "auto" (default) uses none when NO_COLOR is set, "always" uses them anyway,
# "never" uses none. Without colors, highlights are reverse video.
color = "auto"
# A color is a name (yellow, light-blue, dark-gray, ...), a 256-color index ("236") or "#rrggbb".
question = "#1e4070"    # your question's text
question_bg = "#e4ecfc"     # the band behind your question
accent = "blue"         # the focused column's border and tab, the input box, headings, bullets
code = "#1e293b"        # inline code and unhighlighted code
code_bg = "#f1f5f9"     # omit both code colors to follow the syntax palette
# Syntax colors in code blocks: base16-ocean.dark, base16-eighties.dark,
# base16-mocha.dark, base16-ocean.light, InspiredGitHub (default), "Solarized (dark)",
# "Solarized (light)", or "none".
code_theme = "InspiredGitHub"
```

Keep the file at mode 600 (`chmod 600 ~/.config/pask/config.toml`); pask warns when a file holding a cookie is readable by others. The Kagi session is the first of `$PASK_KAGI_SESSION`, the `pask login kagi` session, `[kagi] session`, and the older `~/.config/pask/kagi_session` file.

Everything pask keeps lives in `~/.config/pask/`:

| Path | What |
|---|---|
| `config.toml` | the config file above, written by you |
| `sessions/<channel>.json` | logins saved by `pask login` (mode 600) |
| `browser/`, `browser-edge/`, … | the browser profiles `pask login` uses, one per browser |
| `metaso_tid`, `chatglm_device_id` | visitor ids, made on first use the way each site's page makes them |

## Output formats

`-o, --output` picks how answers are printed. Status lines (the `…` marker, errors in the text formats, `(new conversation)`) always go to stderr.

| `-o` | Prints |
|---|---|
| `text` (line-mode default) | each whole answer when it is complete, in the order channels finish |
| `stream` (TUI default) | answer text as it arrives. In line mode one channel prints at a time; text from the others is held back and printed when the current one finishes |
| `json` | one JSON event per line (NDJSON): `question`, then `answer` or `error` per channel, then `done` |
| `stream-json` | the `json` events, plus a `delta` event for every piece of text as it arrives |

`-s` adds each answer's source list in `text` and `stream`; JSON always has it.

```bash
pask --no-tui -o stream -q 'Rust 的所有权是什么'
printf '举个例子\n' | pask -c qq -o stream-json -q 'Rust 的所有权是什么' | jq -c 'select(.type == "answer")'
```

### JSON events

Every event has `type` and `turn`. `turn` counts questions in the run from 1 and keeps counting after `/new`. Events of one turn come in this order: `question`, then the `delta`, `answer` and `error` events of all channels interleaved as they happen, then `done`. A channel ends with exactly one `answer` or `error`, unless the turn is interrupted.

```json
{"type":"question","turn":1,"text":"1+1=?","channels":["qq","kimi"]}
{"type":"delta","turn":1,"channel":"qq","text":"1+1"}
{"type":"answer","turn":1,"channel":"qq","text":"1+1 = 2","related":["为什么 1+1=2"],"sources":null}
{"type":"error","turn":1,"channel":"kimi","message":"not logged in to Kimi; run `pask login kimi` to log in (opens https://www.kimi.com/)"}
{"type":"done","turn":1,"dropped":[],"session":{"qq":{"uid":"cuid_…","session_id":"…"}}}
```

| Field | Meaning |
|---|---|
| `channel` | the `-c` name, such as `qq` or `kimi` |
| `question.channels` | the channels asked this turn |
| `delta.text` | the next piece of the answer text |
| `answer.text` | the whole answer, markdown |
| `answer.related` | suggested follow-up questions, possibly empty |
| `answer.sources` | numbered source list as markdown, or `null` |
| `error.message` | what went wrong |
| `done.dropped` | channels that had not finished when Ctrl-C interrupted the turn; empty otherwise |
| `done.session` | each connected channel's conversation state after this turn, for `--resume`: `qq` `{uid, session_id}`, `metaso` `{conversation_id, parent_id}`, `glm` `{conversation_id}`, `kimi` `{chat_id, parent_id}`, `kagi` `{thread_id, branch}`; `null` for a channel with no conversation yet |

Use `answer.text` as the answer. The `delta` texts are for live display and do not always add up to it: Kagi's first turn streams a plain preview of the page's HTML updates without citation marks, and its final markdown adds `【n】` marks.

### Continuing in a later run

`--resume '<json>'` continues the conversations of an earlier run: pass the `session` object from its last `done` event. Channels with a saved state continue their conversation (Kagi goes straight to Kagi Assistant, so no new search is used); other channels start a new one. The state holds conversation IDs only, never cookies or tokens.

```bash
s=$(printf '' | pask -c qq -o json -q 我叫小明 | jq -c 'select(.type == "done").session')
printf '' | pask -c qq -o json --resume "$s" -q 我叫什么名字
```

## Limits

- **秘塔** answers a visitor a few times, then the stream returns `4001 搜索次数超出限制` (or `429 Too Many Requests`). For more, run `pask login metaso` (a pask already running picks the login up at the next limit error and asks again), or put the `Cookie` request header of a logged-in metaso.cn page (DevTools → Network) in `[metaso] cookie`. pask keeps its own visitor id in `~/.config/pask/metaso_tid`, the way the page keeps its `tid` cookie; a `tid` in a saved or configured cookie takes precedence.
- **智谱清言** answers a guest a few times per device, then `chat/stream` replies `您已多次体验过对话, 请登录后继续使用`, and pask shows that with a hint to run `pask login glm`.
- **Kagi**: each first question uses one search from the account's quota; follow-ups go through Kagi Assistant and count toward its interaction limit instead. Trial accounts get 100 searches in total, and they do not reset; the search stream reports what is left as `free_search_remaining`, and pask names it in the error once it reaches 0. Paid Starter plans reset monthly ([Kagi plan types](https://help.kagi.com/kagi/plans/plan-types.html)). To set the cookie by hand instead of `pask login kagi`: log in to kagi.com, open DevTools → Application → Cookies → `https://kagi.com`, and copy the value of `kagi_session`.
- **Kimi**: every question adds a chat to your Kimi history.
- **豆包** needs a login (`pask login doubao`); every conversation adds a chat to your 豆包 history. If pask reports an expired login (`710012000` / `710012001` or HTTP `401`), log in again. For verification errors (`710022002` / `710022004`), complete verification in the browser before trying again. For HTTP `429`, wait before retrying. A `rate limited` stream message without a recognized code does not prove the saved session has expired; if it persists, check whether the 豆包 website works in the browser.
- **ChatGPT** needs a login: logged-out requests get `403 Unusual activity has been detected`. By default pask asks in temporary chats (`[gpt] temporary`), which do not show up in your history or touch ChatGPT's memory; with `temporary = false` every run adds chats to your history.
- **Gemini** answers a guest only from some networks. From others, including many datacenter and proxy IPs, every question gets `Gemini 尚未在你所在的地区推出。（1060）` (error 1060), and the same IP can switch between working and not. A login may help. By default pask asks in temporary chats (`[gemini] temporary`), which do not show up in your Gemini history.

