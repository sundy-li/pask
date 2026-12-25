# pask

pask asks several web AI search engines the same question at once and shows their answers side by side, as a multi-turn chat in the terminal. It talks to each site's own web API over plain HTTP; no browser runs while you chat.

![pask in the TUI: 元宝, 秘塔, 智谱 and Kimi answering side by side](https://raw.githubusercontent.com/sundy-li/pask/main/docs/screenshot.png)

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

```bash
cargo install pask-cli        # from crates.io; puts the `pask` command in ~/.cargo/bin
cargo install --path .        # from a checkout
```

Or build it with `cargo build --release` and run `./target/release/pask`.

With [`just`](https://github.com/casey/just) installed, `just` lists shortcuts for the common tasks: `just build`, `just test`, `just check`, `just gui-dev`, `just gui-test`, `just android`, `just web-build` and more.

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

`--image PATH` (repeatable) sends images with the first question. Only 豆包 takes images so far; the other channels answer that question with an error instead of answering it without the images. 元宝's upload endpoint needs the page's device fingerprint (see [元宝](#元宝)), so it gets no images.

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
pask login kimi                 # also: glm, metaso, kagi, gpt, gemini
pask login glm --browser edge   # pick the browser: chrome, edge, chromium, ego (ego lite), or a path
pask logout kimi                # forget the saved session
```

`pask login <channel>` opens a Chrome, Edge, Chromium or ego lite window on the site and waits while you log in there yourself (QR code, SMS, captcha: whatever the site asks). Once the site's cookies or localStorage show a login, pask saves them, closes the window, and exits. Ctrl-C, closing the window, or 15 minutes without a login cancels it.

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
- **豆包** needs a login (`pask login doubao`); every conversation adds a chat to your 豆包 history. If the server returns a risk-control verification error (`710022002` / `710022004`), complete verification in the browser and retry.
- **ChatGPT** needs a login: logged-out requests get `403 Unusual activity has been detected`. By default pask asks in temporary chats (`[gpt] temporary`), which do not show up in your history or touch ChatGPT's memory; with `temporary = false` every run adds chats to your history.
- **Gemini** answers a guest only from some networks. From others, including many datacenter and proxy IPs, every question gets `Gemini 尚未在你所在的地区推出。（1060）` (error 1060), and the same IP can switch between working and not. A login may help. By default pask asks in temporary chats (`[gemini] temporary`), which do not show up in your Gemini history.

## Channel protocols

These sections record each site's API as captured from a real browser: endpoints, payloads, stream formats. Update them together with the code when a site changes.

### 元宝

These requests were captured from the so.qq.com page with Chrome.

1. `GET https://so.qq.com/` returns `Set-Cookie: cuid=...`. The page uses `cuid_<cuid>` as `uid`.
2. `POST https://lizhiassistant.search.qq.com/browser_aimode/aimode/query_get` with a JSON body (`session_id`, `uid`, `query`, `ext`, `verify`) and `accept: text/event-stream`. The SSE stream sends:
   - `{"data_type":"anti_crawl","data":{"status":"pass"}}`. Any other status means the request was blocked.
   - `{"data_type":"query_info","query_id":N}`. `N` is the turn number in the session.
   - OpenAI-style `chat.completion.chunk` lines; the text is in `choices[0].delta.content`.
   - `{"data_type":"afu","data":[...]}`, the suggested follow-up questions.
3. Multi-turn: send the same `session_id` again. The server keeps the history.
4. `verify` is `generateAuthSign(query)` from the page bundle:
   - `salt` = 16 random bytes as hex, `timestamp` = Unix seconds
   - `sign` = hex(AES-256-CBC-PKCS7(key = SHA256(token), iv = salt, plaintext = md5_hex(query) + salt + timestamp))
   - `token` is the constant `aimode_token_1739178536` from the bundle.

   `cargo test` checks the port against a sign captured from the browser.

The `ext.uskey`, `ext.h38` and `ext.h42` fingerprint fields can be empty. But `ext` must keep the shape the page sends: a minimal `ext` gets `anti_crawl: verify` (captcha).

Images (captured December 2026, not implemented): the page uploads each picked image with `POST https://lizhiassistant.search.qq.com/browser_aimode/aimode/media_upload`, multipart fields `file`, `uid`, `verify` (signed over the `uid` instead of the query), `media_type: image`, `trace_id` (a UUID) and `ext` (the query's `ext` without `regen_query_id`, `neo_sphere`, `need_dsh` and `guid`, `page_uid` empty). The reply is `{"ret_code":0,"data":{"url":"https://lizhicdn.search.qq.com/cdn/aimode/...png",...}}`, and `query_get` then carries `ext.media_info: [{"media_type":"image","media_url":<url>,"source":"internal"}]`; the answer comes from `model: yuanbao_vlm`. Unlike `query_get`, the upload checks the fingerprint fields: with them empty it answers `anti_crawl: verify` (`请完成安全验证后重试`), and with another session's values `1007 reject`. They come from the page's scripts, so pask does not upload to 元宝. A `media_url` that is a `data:` URI is ignored.

### 秘塔

These requests were captured from the metaso.cn page with a logged-out Chrome.

1. `GET https://metaso.cn/` returns the page. `<meta id="meta-token" content="...">` holds the API token.
2. The page creates a `tid` cookie, a random lowercase UUID kept for two years, and sends it with every request. Without `tid`, the chat API answers `429 Too Many Requests`; no other cookie is needed (the Aliyun device-fingerprint cookies can be left out).
3. `POST https://metaso.cn/api/search/chat` with headers `token: <meta-token>`, `metaso-pc: pc`, `accept: text/event-stream`, and a JSON body `{model: "fast_thinking", stream: true, messages: [{content, conversationId, ...}], mode: "detail", token, ...}`. The SSE stream sends:
   - `{"type":"conversation_init","data":{"id":C}}` (first turn only), `user_message_init`, and `{"type":"response_message_init","data":{"id":R}}`
   - `{"type":"heartbeat"}` while waiting
   - OpenAI-style chunks with `choices[0].delta`: `reasoning_content` is the search progress, `content` is the answer (markdown with `[[n]]` citation marks), `citations` is the source list (`title`, `link`, `snippet`)
   - `{"type":"error","code":N,"msg":...}` on failure, e.g. `4001 搜索次数超出限制` once a visitor is out of answers
   - `data:[DONE]`
4. Multi-turn: send `conversationId: C` in the message and in the body, plus `parentId` / `parentMessageId: R` from the previous answer's `response_message_init`. Each answer gives a new `R`.

### 智谱清言

These requests were captured from the chatglm.cn page with a logged-out Chrome. Visitors chat as guests; no login is needed.

1. Every request carries `App-Name: chatglm`, `X-App-Platform: pc`, `X-App-Version: 0.0.1`, `X-Device-Id`, `X-Request-Id`, `X-Timestamp`, `X-Nonce` and `X-Sign`. The device id is a random 32-hex-digit UUID the page keeps in local storage; pask keeps one in `~/.config/pask/chatglm_device_id`.
   - `X-Timestamp` is Unix milliseconds with the second-to-last digit replaced by a check digit: (sum of the other digits) mod 10.
   - `X-Nonce` is a random 32-hex-digit UUID.
   - `X-Sign` = md5_hex(`{timestamp}-{nonce}-{secret}`), where `secret` is the constant `8a1317a7468aa3ad86e997d08f3f31cb` from the page bundle. `cargo test` checks the port against a sign captured from the browser.
2. `POST https://chatglm.cn/chatglm/user-api/guest/access` with `{}` returns `result.access_token`, a JWT valid for 24 hours and tied to the device id (the same device id gets the same guest user). Guests get a few answers per device; after that `chat/stream` answers `200` with plain JSON instead of a stream: `{"status":500,"message":"您已多次体验过对话, 请登录后继续使用","result":null}`.
   - Logged in, the page keeps the tokens in cookies `chatglm_token` / `chatglm_refresh_token` (a guest gets them too, with `is_guest: true` in the JWT; a logged-in JWT has no `is_guest`) and its device id in localStorage `chatglm-deid`. `POST https://chatglm.cn/chatglm/user-api/user/refresh` with `Authorization: Bearer <refresh_token>` (and the signed headers) returns `result.access_token` and `result.refresh_token`.
3. `POST https://chatglm.cn/chatglm/agent-api/chat/stream` with `Authorization: Bearer <access_token>`, `accept: text/event-stream` and `{assistant_id: "65940acff94777010aa6b796", conversation_id: "", meta_data: {selected_model: "glm-5.3-flash", is_networking: true, chat_mode: "main_chat", ...}, messages: [{role: "user", content: [{type: "text", text}]}]}`. The SSE `data:` lines are JSON messages `{conversation_id, parts, status, last_error, meta_data}`, plus `data: HEARTBEAT` keep-alives:
   - each part has a `logic_id` and `content` items of type `text` (the answer), `think`, `tool_calls` (the search queries) and `tool_result` (search results as `[ref_id=turn1search0†Title†URL]` lines)
   - ordinary events carry only the new piece of each item; events with `meta_data.full: true` repeat whole parts
   - the answer cites sources as `【turn1searchN】`; the last event has `status: "finish"`
4. Multi-turn: send the `conversation_id` of the first answer.

### Kimi

These requests were captured from a logged-in Edge.

1. The page keeps two JWTs in localStorage: `access_token` (valid for 15 minutes) and `refresh_token` (valid for 90 days). Logged-out visitors have neither. The `kimi-auth` cookie is a stale copy and is not used.
2. `POST https://auth.kimi.com/api/account.gateway.v1.AuthService/RefreshToken` (Connect unary JSON, `connect-protocol-version: 1`) with `{"refresh_token": ...}` returns a new `access_token` and `refresh_token`. An invalid token gets `401 {"code":"unauthenticated"}`.
3. `POST https://www.kimi.com/apiv2/kimi.gateway.chat.v1.ChatService/Chat` with `Authorization: Bearer <access_token>`, `content-type: application/connect+json`, `connect-protocol-version: 1`, `x-msh-platform: web`. It is a Connect server-streaming call: the request body and every reply are frames of one flag byte, a 4-byte big-endian length and a JSON message; the last frame has flag 2 and carries `error` on failure. The request is `{scenario: "SCENARIO_CHAT", tools: [{type: "TOOL_TYPE_SEARCH", search: {}}], message: {role: "user", blocks: [{message_id: "", text: {content}}]}, options: {model: "k28-instant", thinking: true, ...}}`. The page also sends `x-msh-device-id`, `x-msh-session-id`, `x-traffic-id` and a `x-msh-shield-data` token; the API answers without them.
4. Replies are patches: `{op: "set" | "append", mask, chat | message | block}`, plus `heartbeat` and a final `done`. `chat.id` is the chat; the `message` with `role: "assistant"` is the answer; `block.text.content` is the answer text (`set` replaces it, `append` adds to it), and `block.think` is the model's thinking.
5. Multi-turn: send `chat_id` and `message.parent_id` = the previous answer's message id.

### Kagi

These requests were captured from a logged-in Edge. Every request sends only `Cookie: kagi_session=...`.

First question (Quick Answer, what the search page does for a query ending in `?`):

1. `GET https://kagi.com/socket/search?q=...` (SSE). The data lines are JSON arrays of `{tag, payload}`. The `search_results_json` payload is a JSON string `{items, answer_box}`. The `free_search_remaining` tag shows the remaining quota on trial accounts.
2. `POST https://assistant-api.kagi.com/mother/context` with `{query, items, answer_box}` and `accept: application/vnd.kagi.stream`. The response is records separated by `\0\n`:
   - `update:{output_text}`, where `output_text` is the whole answer so far as HTML. pask renders it as plain text (citation `<sup>`s dropped) and streams the part that extends the previous update
   - `final:{output_text, output_data, thread_id}`. `output_data` has `markdown`, `md_references` (numbered sources) and `followup_questions`.

Follow-ups continue `thread_id` in Kagi Assistant. This is the same thread the page's follow-up box opens at `assistant.kagi.com/chat/<thread_id>?profile=ki_quick`.

1. `GET https://assistant.kagi.com/api/v2/conversations/<thread_id>/init` returns `active_branch.uuid`.
2. `POST https://assistant.kagi.com/api/v2/branches/<branch>/respond` with `{"content": "...", "model": "ki_quick", "enable_search": true, "operation": "new_turn", ...}` returns `assistant_turn_uuid`.
3. `GET https://assistant.kagi.com/api/v2/turns/<turn>/stream` (SSE) sends `event` objects: `node.created` / `node.delta` / `node.completed`, then `turn.completed`. The answer is the `node.delta` text of nodes created with `payload.kind == "text"`. Nodes with `kind == "activity"` are the model's thinking. The last line is `{"is_final": true, "billing": {...}}`.

Without the cookie, every endpoint returns `401 not_authenticated`. Logged-out visitors get a guest session only after passing a Cloudflare Turnstile check on the page, so pask does not try that.

### ChatGPT

These requests were captured from a logged-in browser (December 2026).

1. `GET https://chatgpt.com/api/auth/session` with the next-auth session cookie returns `accessToken`, a JWT valid for 10 days. Every API call sends it as `Authorization: Bearer`, with `oai-device-id` (the `oai-did` cookie).
2. `POST /backend-api/sentinel/chat-requirements` with `{"p": "gAAAAAC" + base64(JSON fingerprint)}`. The fingerprint is 25 fields in the page script's order (screen size, `Date.toString()`, user agent, language, a navigator/document/window key, `performance.now()`, a uuid, …). The reply has `token`, `proofofwork: {required, seed, difficulty}`, and also `turnstile` and `so` challenges (VM bytecode in `dx` / `collector_dx`).
3. Proof of work: set fingerprint field 3 to the attempt number and field 9 to the elapsed milliseconds, base64 it, and stop when the page's FNV-1a hash (32-bit FNV-1a with a murmur3-style finish, 8 hex digits) of `seed + base64` is at or below `difficulty` in its first `len(difficulty)` digits. The token is `gAAAAAB` + base64 + `~S`.
4. `POST /backend-api/conversation` (SSE) with `openai-sentinel-chat-requirements-token` and `openai-sentinel-proof-token`. Logged in, the Turnstile and `so` tokens can be left out; logged out (`/backend-anon/…`) the request then gets `403 Unusual activity has been detected from your device`. The body is `{action: "next", messages: [{id, author: {role: "user"}, content: {content_type: "text", parts: [question]}}], parent_message_id, conversation_id?, model: "auto", history_and_training_disabled, timezone, …}`. `history_and_training_disabled: true` is the page's temporary chat.
5. Without `supported_encodings: ["v1"]` (the page sends it and gets JSON-patch deltas instead), every event carries the whole message so far. The answer is the `assistant` message with `recipient: "all"`, `content_type: "text"` and `channel: "final"`; messages to tools (`web.run`, `bio` for memory) and `thoughts` are not. `content.parts[0]` may contain UI markup (`<box>`, `<Link ref=…/>`); `metadata.model_dil_v2.fallbackMarkdown` has the same answer as markdown.
6. The markdown holds private-use markers `U+E200 kind U+E202 arg … U+E201`: `cite` with refs like `turn682998search1`, `url` with a title and a URL or ref, `entity` with a JSON array whose second item is the name. A ref's last part (`search` + index) matches `ref_id.ref_type` / `ref_index` of an entry in `metadata.search_result_groups`, which has the title and URL.
7. Multi-turn: send `conversation_id` and `parent_message_id` = the previous answer's message id.

### Gemini

Captured from a guest session (December 2026), following [Gemini-API](https://github.com/HanaokaYuzu/Gemini-API). The web app itself now streams through `geminiweb-pa.clients6.google.com/v1/processSession` (WebChannel); the older endpoint below still answers.

1. A guest first gets `https://www.google.com/` for its cookies (`NID`, `AEC`, …). Then `GET https://gemini.google.com/app`; the page has `"cfb2h"` (build label, the `bl` query value), `"FdrFJe"` (session id, `f.sid`) and, logged in, `"SNlM0e"` (the `at` form value; guests send it empty). The page sends a 20 KB `content-security-policy` header, over hyper's default HTTP/2 header limit.
2. `POST /_/BardChatUi/data/assistant.lamda.BardFrontendService/StreamGenerate?hl=…&_reqid=…&rt=c&bl=…&f.sid=…`, form `at=…&f.req=[null, "<inner>"]`, headers `x-same-domain: 1` and `x-goog-ext-525005358-jspb: ["<UUID>",1]`. `<inner>` is a JSON array of 81 slots: `[0]` = `[question, 0, null, null, null, null, 0]`, `[1]` = `[language]`, `[2]` = the conversation metadata, `[7]` = 1 (streaming), `[59]` = the same UUID, and a few constant flags.
3. The reply is `)]}'`, then lines of byte counts and JSON arrays of parts. A `["wrb.fr", null, "<JSON>"]` part holds `[_, [cid, rid], …, [candidates]]`; candidate `[0]` is `rcid`, `[1][0]` the answer so far (the whole of it in every part). `[25]` is a context string for the next turn. Placeholder links `http://googleusercontent.com/<kind>/<n>` stand where attachments go.
4. Errors come as a part with no payload and `[code, null, message]` at `[5][2][0][1]`: 1037 usage limit, 1060 `Gemini 尚未在你所在的地区推出` (region or IP).
5. Multi-turn: send `[cid, rid, rcid, null × 6, context]` as `[2]`. `[45]` = 1 makes it a temporary chat, kept out of the history.
6. Logged in, the request carries the google.com cookies. When the page has no `SNlM0e`, `POST https://accounts.google.com/RotateCookies` with `[000,"-0000000000000000000"]` sets a new `__Secure-1PSIDTS`.

### 豆包

1. Logged in via `pask login doubao`, which saves the `doubao.com` cookies (including `sessionid`, `ttwid`, and `passport_csrf_token`).
2. `POST https://www.doubao.com/samantha/chat/completion?aid=497858&device_platform=web&language=zh&pkg_type=release_version&real_aid=497858&region=CN&samantha_web=1&sys_region=CN&use-olympus-account=1&version_code=20800` (plus `msToken` only when a real `msToken` cookie or `x-ms-token` response header is present), with `Agw-Js-Conv: str`, `x-tt-passport-csrf-token`, and a JSON body carrying `messages[0].content = JSON.stringify({text})` (`content_type: 2001`), `completion_option`, `conversation_id` (`"0"` for a new conversation), and `local_conversation_id`.
3. The SSE stream sends `event: message` lines whose `data` JSON has `event_type` and nested JSON `event_data`:
   - `2002`: conversation metadata (`conversation_id`, `bot_id`).
   - `2001`: message chunk (`message.content_type` `2001` / `2003` / `10000` / `2008` carry answer deltas in `content.text`; `2002` carries suggested follow-ups in `content.suggest`).
   - `2003`: end of stream.
   - `2005`: stream error.
   - `event: gateway-error` or a JSON error body with code `710012000` / `710012001` means the login expired; `710022002` / `710022004` means risk-control verification is required.
4. Multi-turn: send the returned `conversation_id` (and `bot_id`, if present) with `completion_option.need_create_conversation = false`. As of December 2026 the server answers every turn with `conversation_id: "0"` (in the `2002` event and in each chunk), even with a `bot_id`, so each question starts afresh and follow-ups do not see earlier turns. The web page now uses `POST /chat/completion` (a `content_block` message format, `SSE_ACK` with the conversation id), which answers pask's requests without the page's `a_bogus` signature with `710022004 rate limited`.
5. Images (`--image`, the GUI's image button) go to ImageX first, as the page uploads them:
   - `POST /alice/resource/prepare_upload` (the query parameters above) with `{"tenant_id":"5","scene_id":"5","resource_type":2}` returns `data.service_id` and `data.upload_auth_token` = `{access_key, secret_key, session_token}`, a temporary key valid for an hour.
   - `GET https://www.doubao.com/top/v1?Action=ApplyImageUpload&Version=2018-08-01&ServiceId=…&NeedFallback=true&FileSize=N&FileExtension=.png&s=<random>` (the page's proxy of `imagex.bytedanceapi.com`), signed with AWS Signature V4: `AWS4-HMAC-SHA256`, region `cn-north-1`, service `imagex`, signed headers `x-amz-date;x-amz-security-token` (the session token), path `/top/v1`. The reply's `Result.UploadAddress` has `StoreInfos[0].StoreUri` and `.Auth`, `UploadHosts[0]` and `SessionKey`.
   - `POST https://<UploadHost>/upload/v1/<StoreUri>` with the bytes, `Authorization: <Auth>`, `Content-CRC32: <crc32 hex>` and `Content-Type: application/octet-stream`. The reply is `{"code":2000,...}`.
   - `POST /top/v1?Action=CommitImageUpload&Version=2018-08-01&ServiceId=…` with `{"SessionKey": ...}`, signed the same way plus `x-amz-content-sha256`. `Result.Results[0].Uri` is the image's key (`tos-cn-i-<service>/<hash>.png`), and `Result.PluginResult[0]` its size and format.
   - The message then carries `attachments: [{"type":"image","key":<Uri>,"extra":{"refer_types":"overall"},"identifier":<uuid>}]`. The page also calls `/alice/message/pre_handle_v2_without_conv` with the key before sending; the answer comes without it.

### DeepSeek (not implemented)

- `GET https://chat.deepseek.com/` with a desktop browser `User-Agent` is intercepted by CloudFront / AWS WAF with HTTP `202` and `x-amzn-waf-action: challenge` (JS challenge).
- Every `POST https://chat.deepseek.com/api/v0/chat/completion` call strictly requires first requesting `POST /api/v0/chat/create_pow_challenge` and solving a per-request `DeepSeekHashV1` Keccak-256 WASM proof-of-work challenge (~144,000 iterations) sent in `X-Ds-Pow-Response`, along with client risk-control headers (`X-Hif-Leim`).
- Because pask talks to sites over plain HTTP without bypassing WAF challenges, solving PoW challenges, or forging anti-abuse headers, DeepSeek's web interface is not implemented.

### Google AI Mode (not implemented)

- `GET /search?udm=50&q=...` returns the page. Its `data-*` attributes hold `srtst`, `garc`, `xsrf-folif-token`, `elrc` and others.
- Answers come from `GET /async/folif?...&async=_fmt:adl,_xsrf:<folif token>` as HTML fragments. Follow-ups add `mstk` from `data-mstk` in the previous answer.
- Blockers: the search page needs JS (SearchGuard) and checks the TLS fingerprint. curl and Playwright-launched Chrome get redirected to `/sorry` (captcha) or a `SG_REL` soft block. [XD06/google-ai-mode](https://github.com/XD06/google-ai-mode) reports that a Chrome started normally and driven over CDP works, after visiting the home page first.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT license](LICENSE-MIT) at your option.

## Desktop GUI (macOS, Windows, Linux)

A native desktop GUI built with [Native Shell (NSH)](https://nsh.dev) lives in [`gui/`](gui/). It shares the same Rust channel clients and login sessions as the CLI/TUI, presenting selected channels side by side with streaming Markdown rendering, multi-turn follow-ups, solo mode, history, theme switching, and a login manager.

```bash
cd gui
nsh run                       # run on macOS, Windows, or Linux
nsh package --target macos    # package macOS .app (on macOS)
nsh package --target windows  # package Windows .exe / .zip
```

See [`gui/README.md`](gui/README.md) for details and testing instructions.
