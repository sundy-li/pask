# pask

Rust CLI that asks several web AI search engines in parallel, as a multi-turn chat. `README.md` is the product overview and quick start. `docs/cli-reference.md` is the source of truth for CLI/TUI usage, login, config, and JSON output. `docs/channel-protocols.md` is the source of truth for each channel's captured protocol (endpoints, payloads, stream formats). Read those before touching a channel, and update them in the same change when a protocol or usage detail changes.

## Layout

- `src/main.rs`: CLI flags, picking TUI or line mode (`use_tui`), the line-mode REPL, `Answer`, `Channel`, `Clients` (the connected channels; `ask_each` starts every channel on a question), `ask_all` (feeds their deltas and answers to `Output`).
- `src/config.rs`: the TOML config file (default channels, cookies, TUI theme) and where secrets come from. Keys are documented in `docs/cli-reference.md` "Config file"; change both together.
- `src/output.rs`: the `--output` formats (`text`, `stream`, `json`, `stream-json`). The JSON event protocol is documented in `docs/cli-reference.md`; change both together.
- `src/tui.rs`: the TUI (default when stdout is a terminal), ratatui columns per channel plus an input box. Wraps text itself (`wrap`); ratatui's wrapper can overflow a column by one cell on mixed CJK/ASCII text, which breaks the border under diff redraws. `streamed_columns_match_on_a_real_terminal` replays the output through `vt100` to catch that.
- `src/markdown.rs`: answer markdown as styled lines for the TUI (line by line, no parser crate); unknown or unclosed markup stays as written.
- `src/syntax.rs`: syntax colors for code blocks (syntect's bundled syntaxes and themes, `regex-fancy`, no C deps); results cached because answers redraw every frame while streaming.
- `src/yuanbao.rs`: 元宝搜索 (so.qq.com). Pure HTTP; ported `verify` sign.
- `src/metaso.rs`: 秘塔 AI 搜索 (metaso.cn). Pure HTTP; token from the home page, `tid` visitor cookie.
- `src/chatglm.rs`: 智谱清言 (chatglm.cn), as a guest or with a `pask login glm` session. Pure HTTP; ported `X-Sign`, guest token from `guest/access`, logged-in tokens refreshed through `user/refresh`.
- `src/kimi.rs`: Kimi (kimi.com), logged in. Connect-protocol streaming; refreshes its 15-minute token and saves the rotated pair.
- `src/chatgpt.rs`: ChatGPT (chatgpt.com), logged in. Sentinel requirements token and FNV-1a proof of work; Turnstile/`so` are skipped (enough when logged in). Temporary chats by default (`[gpt] temporary`).
- `src/gemini.rs`: Gemini (gemini.google.com), as a guest or with a `pask login gemini` session. Pure HTTP with a cookie jar; `StreamGenerate`, renews `__Secure-1PSIDTS` through `RotateCookies`. Temporary chats by default (`[gemini] temporary`).
- `src/login.rs`: `pask login`/`logout`: a browser (Chrome, Edge, Chromium, ego lite) with pask's own profile, a minimal CDP client over a websocket, per-channel `site()` rules for when a login is done. Sites that sign in with Google (`plain`) log in in a window without the DevTools port first, since Google blocks debuggable browsers.
- `src/kagi.rs`: Kagi Quick Answer for the first turn, Kagi Assistant for follow-ups.
- `src/doubao.rs`: 豆包 (doubao.com), logged in via `pask login doubao`. Pure HTTP SSE against `/samantha/chat/completion`; images go to ImageX first (temporary key from `prepare_upload`, AWS SigV4). The only channel that takes images (`Channel::supports_images`).

## Channels

Each channel is a struct with `ask(&mut self, &str, on_delta: &mut dyn FnMut(&str)) -> Result<Answer>` (answers within its own conversation, passing each new piece of text to `on_delta` as it streams in) and `reset(&mut self)` (starts a new one). The returned `Answer` is authoritative; deltas are for live display. Adding one means: a module with that shape, a `Channel` variant with its `id`/`label`, a field in `Clients` and its methods, connecting it in `main`, a `docs/channel-protocols.md` section with the captured protocol, and offline parser tests built from captured stream lines that also check the deltas.

Capture a site's API from a real browser:
- Logged-out pages: Chrome driven by `playwright-core` from a scratch dir under `/tmp`, logging XHR/fetch/eventsource responses.
- Logged-in pages: the user's Edge through the `kimi-webbridge` skill (`network` start/list/detail). Redact cookies in anything you print.

## Gotchas

- **Kagi quota.** Every first turn runs a real Kagi search on the user's trial account (`free_search_remaining` in the search stream). Keep live Kagi runs to one first turn plus one follow-up, and prefer `-c qq` for live checks that do not involve Kagi.
- **Secrets.** Logins saved by `pask login` live in `~/.config/pask/sessions/<channel>.json` (mode 600, dir 700); hand-set cookies live in the config file (`[kagi] session`, `[metaso] cookie`), with `PASK_KAGI_SESSION` and the old `~/.config/pask/kagi_session` file as fallbacks. The browser profile in `~/.config/pask/browser` holds the same logins. Keep them out of the repo, logs, argv and test fixtures. For live checks that must not touch the user's config, pass `--config` a scratch file under `/tmp`.
- **智谱 guest limit.** Guests get a few answers per device id (`chatglm_device_id`), then `chat/stream` returns JSON `您已多次体验过对话, 请登录后继续使用`. Do not rotate device ids to get around it.
- **秘塔 visitor limit.** Logged-out visitors get only a few answers per `tid` (then `4001 搜索次数超出限制`), and the limit also seems to follow the IP. Spend live runs sparingly: one multi-turn smoke run per change, with `XDG_CONFIG_HOME` pointed at a scratch dir so the user's `metaso_tid` is untouched. Do not rotate `tid`s to get around the limit.
- **Logged-in channels write to the user's account.** Every Kimi live run adds chats to the user's Kimi history; keep them to one multi-turn smoke run. ChatGPT runs in temporary chats by default; with `[gpt] temporary = false` a "记住" question also writes to ChatGPT's memory.
- **Gemini guests and region error 1060.** Guests get `尚未在你所在的地区推出（1060）` from many proxy/datacenter IPs, and the same IP flips between working and not. A 1060 in a live check is the network, not the parser. Never refresh Kimi tokens taken from the user's everyday browser: the refresh hands out a new pair, which can log that browser out. Use only the session `pask login kimi` saved.
- **元宝 `ext`.** The server's anti-crawl check wants `ext` in the exact shape the page sends; a trimmed `ext` gets `anti_crawl: verify`. The fingerprint fields `uskey`/`h38`/`h42` may stay empty.
- **Pinned crates.** `aes 0.8`, `cbc 0.1`, `md-5 0.10`, `sha2 0.10` share the `cipher 0.4` / `digest 0.10` APIs the sign code uses (元宝 and 智谱); bump them together, and only with both `sign_matches_browser` tests still green. `reqwest 0.13` needs the `query` feature for `RequestBuilder::query`.

## Verify

1. `cargo clippy --all-targets` with no warnings, and `cargo test` green.
2. For a channel change, one live multi-turn smoke run that checks the second answer uses the first turn's context:
   `printf '我叫什么名字？只回答名字\n' | ./target/release/pask -c <channel> -q 我叫小明，请记住。只回答好的 | cat` (the pipe on stdout keeps it in line mode)
