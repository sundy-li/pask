# Channel protocols

These sections record each site's API as captured from a real browser: endpoints, payloads, stream formats. Update them together with the code when a site changes. For usage, see the [README](../README.md) and the [CLI / TUI reference](./cli-reference.md).

## 元宝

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

## 秘塔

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

## 智谱清言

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

## Kimi

These requests were captured from a logged-in Edge.

1. The page keeps two JWTs in localStorage: `access_token` (valid for 15 minutes) and `refresh_token` (valid for 90 days). Logged-out visitors have neither. The `kimi-auth` cookie is a stale copy and is not used.
2. `POST https://auth.kimi.com/api/account.gateway.v1.AuthService/RefreshToken` (Connect unary JSON, `connect-protocol-version: 1`) with `{"refresh_token": ...}` returns a new `access_token` and `refresh_token`. An invalid token gets `401 {"code":"unauthenticated"}`.
3. `POST https://www.kimi.com/apiv2/kimi.gateway.chat.v1.ChatService/Chat` with `Authorization: Bearer <access_token>`, `content-type: application/connect+json`, `connect-protocol-version: 1`, `x-msh-platform: web`. It is a Connect server-streaming call: the request body and every reply are frames of one flag byte, a 4-byte big-endian length and a JSON message; the last frame has flag 2 and carries `error` on failure. The request is `{scenario: "SCENARIO_CHAT", tools: [{type: "TOOL_TYPE_SEARCH", search: {}}], message: {role: "user", blocks: [{message_id: "", text: {content}}]}, options: {model: "k28-instant", thinking: true, ...}}`. The page also sends `x-msh-device-id`, `x-msh-session-id`, `x-traffic-id` and a `x-msh-shield-data` token; the API answers without them.
4. Replies are patches: `{op: "set" | "append", mask, chat | message | block}`, plus `heartbeat` and a final `done`. `chat.id` is the chat; the `message` with `role: "assistant"` is the answer; `block.text.content` is the answer text (`set` replaces it, `append` adds to it), and `block.think` is the model's thinking.
5. Multi-turn: send `chat_id` and `message.parent_id` = the previous answer's message id.

## Kagi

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

## ChatGPT

These requests were captured from a logged-in browser (December 2026).

1. `GET https://chatgpt.com/api/auth/session` with the next-auth session cookie returns `accessToken`, a JWT valid for 10 days. Every API call sends it as `Authorization: Bearer`, with `oai-device-id` (the `oai-did` cookie).
2. `POST /backend-api/sentinel/chat-requirements` with `{"p": "gAAAAAC" + base64(JSON fingerprint)}`. The fingerprint is 25 fields in the page script's order (screen size, `Date.toString()`, user agent, language, a navigator/document/window key, `performance.now()`, a uuid, …). The reply has `token`, `proofofwork: {required, seed, difficulty}`, and also `turnstile` and `so` challenges (VM bytecode in `dx` / `collector_dx`).
3. Proof of work: set fingerprint field 3 to the attempt number and field 9 to the elapsed milliseconds, base64 it, and stop when the page's FNV-1a hash (32-bit FNV-1a with a murmur3-style finish, 8 hex digits) of `seed + base64` is at or below `difficulty` in its first `len(difficulty)` digits. The token is `gAAAAAB` + base64 + `~S`.
4. `POST /backend-api/conversation` (SSE) with `openai-sentinel-chat-requirements-token` and `openai-sentinel-proof-token`. Logged in, the Turnstile and `so` tokens can be left out; logged out (`/backend-anon/…`) the request then gets `403 Unusual activity has been detected from your device`. The body is `{action: "next", messages: [{id, author: {role: "user"}, content: {content_type: "text", parts: [question]}}], parent_message_id, conversation_id?, model: "auto", history_and_training_disabled, timezone, …}`. `history_and_training_disabled: true` is the page's temporary chat.
5. Without `supported_encodings: ["v1"]` (the page sends it and gets JSON-patch deltas instead), every event carries the whole message so far. The answer is the `assistant` message with `recipient: "all"`, `content_type: "text"` and `channel: "final"`; messages to tools (`web.run`, `bio` for memory) and `thoughts` are not. `content.parts[0]` may contain UI markup (`<box>`, `<Link ref=…/>`); `metadata.model_dil_v2.fallbackMarkdown` has the same answer as markdown.
6. The markdown holds private-use markers `U+E200 kind U+E202 arg … U+E201`: `cite` with refs like `turn682998search1`, `url` with a title and a URL or ref, `entity` with a JSON array whose second item is the name. A ref's last part (`search` + index) matches `ref_id.ref_type` / `ref_index` of an entry in `metadata.search_result_groups`, which has the title and URL.
7. Multi-turn: send `conversation_id` and `parent_message_id` = the previous answer's message id.

## Gemini

Captured from a guest session (December 2026), following [Gemini-API](https://github.com/HanaokaYuzu/Gemini-API). The web app itself now streams through `geminiweb-pa.clients6.google.com/v1/processSession` (WebChannel); the older endpoint below still answers.

1. A guest first gets `https://www.google.com/` for its cookies (`NID`, `AEC`, …). Then `GET https://gemini.google.com/app`; the page has `"cfb2h"` (build label, the `bl` query value), `"FdrFJe"` (session id, `f.sid`) and, logged in, `"SNlM0e"` (the `at` form value; guests send it empty). The page sends a 20 KB `content-security-policy` header, over hyper's default HTTP/2 header limit.
2. `POST /_/BardChatUi/data/assistant.lamda.BardFrontendService/StreamGenerate?hl=…&_reqid=…&rt=c&bl=…&f.sid=…`, form `at=…&f.req=[null, "<inner>"]`, headers `x-same-domain: 1` and `x-goog-ext-525005358-jspb: ["<UUID>",1]`. `<inner>` is a JSON array of 81 slots: `[0]` = `[question, 0, null, null, null, null, 0]`, `[1]` = `[language]`, `[2]` = the conversation metadata, `[7]` = 1 (streaming), `[59]` = the same UUID, and a few constant flags.
3. The reply is `)]}'`, then lines of byte counts and JSON arrays of parts. A `["wrb.fr", null, "<JSON>"]` part holds `[_, [cid, rid], …, [candidates]]`; candidate `[0]` is `rcid`, `[1][0]` the answer so far (the whole of it in every part). `[25]` is a context string for the next turn. Placeholder links `http://googleusercontent.com/<kind>/<n>` stand where attachments go.
4. Errors come as a part with no payload and `[code, null, message]` at `[5][2][0][1]`: 1037 usage limit, 1060 `Gemini 尚未在你所在的地区推出` (region or IP).
5. Multi-turn: send `[cid, rid, rcid, null × 6, context]` as `[2]`. `[45]` = 1 makes it a temporary chat, kept out of the history.
6. Logged in, the request carries the google.com cookies. When the page has no `SNlM0e`, `POST https://accounts.google.com/RotateCookies` with `[000,"-0000000000000000000"]` sets a new `__Secure-1PSIDTS`.

## 豆包

1. Logged in via `pask login doubao`, which saves the `doubao.com` cookies (including `sessionid`, `ttwid`, and `passport_csrf_token`).
2. `POST https://www.doubao.com/samantha/chat/completion?aid=497858&device_platform=web&language=zh&pkg_type=release_version&real_aid=497858&region=CN&samantha_web=1&sys_region=CN&use-olympus-account=1&version_code=20800` (plus `msToken` only when a real `msToken` cookie or `x-ms-token` response header is present), with `Agw-Js-Conv: str`, `x-tt-passport-csrf-token`, and a JSON body carrying `messages[0].content = JSON.stringify({text})` (`content_type: 2001`), `completion_option`, `conversation_id` (`"0"` for a new conversation), and `local_conversation_id`.
3. The SSE stream sends `event: message` lines whose `data` JSON has `event_type` and nested JSON `event_data`:
   - `2002`: conversation metadata (`conversation_id`, `bot_id`).
   - `2001`: message chunk (`message.content_type` `2001` / `2003` / `10000` / `2008` carry answer deltas in `content.text`; `2002` carries suggested follow-ups in `content.suggest`).
   - `2003`: end of stream.
   - `2005`: stream error. pask displays the business code and message when present. A `rate limited` message alone does not distinguish throttling from verification or session issues.
   - `2005`, `event: gateway-error`, and JSON error bodies share error classification: `710012000` / `710012001` mean the login expired; `710022002` / `710022004` mean risk-control verification is required. On the completion request, HTTP `429` without a recognized auth or verification code means wait before retrying; HTTP `403` alone does not establish that the session expired.
4. Multi-turn: send the returned `conversation_id` (and `bot_id`, if present) with `completion_option.need_create_conversation = false`. As of December 2026 the server answers every turn with `conversation_id: "0"` (in the `2002` event and in each chunk), even with a `bot_id`, so each question starts afresh and follow-ups do not see earlier turns. The web page now uses `POST /chat/completion` (a `content_block` message format, `SSE_ACK` with the conversation id), which answers pask's requests without the page's `a_bogus` signature with `710022004 rate limited`.
5. Images (`--image`, the GUI's image button) go to ImageX first, as the page uploads them:
   - `POST /alice/resource/prepare_upload` (the query parameters above) with `{"tenant_id":"5","scene_id":"5","resource_type":2}` returns `data.service_id` and `data.upload_auth_token` = `{access_key, secret_key, session_token}`, a temporary key valid for an hour.
   - `GET https://www.doubao.com/top/v1?Action=ApplyImageUpload&Version=2018-08-01&ServiceId=…&NeedFallback=true&FileSize=N&FileExtension=.png&s=<random>` (the page's proxy of `imagex.bytedanceapi.com`), signed with AWS Signature V4: `AWS4-HMAC-SHA256`, region `cn-north-1`, service `imagex`, signed headers `x-amz-date;x-amz-security-token` (the session token), path `/top/v1`. The reply's `Result.UploadAddress` has `StoreInfos[0].StoreUri` and `.Auth`, `UploadHosts[0]` and `SessionKey`.
   - `POST https://<UploadHost>/upload/v1/<StoreUri>` with the bytes, `Authorization: <Auth>`, `Content-CRC32: <crc32 hex>` and `Content-Type: application/octet-stream`. The reply is `{"code":2000,...}`.
   - `POST /top/v1?Action=CommitImageUpload&Version=2018-08-01&ServiceId=…` with `{"SessionKey": ...}`, signed the same way plus `x-amz-content-sha256`. `Result.Results[0].Uri` is the image's key (`tos-cn-i-<service>/<hash>.png`), and `Result.PluginResult[0]` its size and format.
   - The message then carries `attachments: [{"type":"image","key":<Uri>,"extra":{"refer_types":"overall"},"identifier":<uuid>}]`. The page also calls `/alice/message/pre_handle_v2_without_conv` with the key before sending; the answer comes without it.

## DeepSeek (not implemented)

- `GET https://chat.deepseek.com/` with a desktop browser `User-Agent` is intercepted by CloudFront / AWS WAF with HTTP `202` and `x-amzn-waf-action: challenge` (JS challenge).
- Every `POST https://chat.deepseek.com/api/v0/chat/completion` call strictly requires first requesting `POST /api/v0/chat/create_pow_challenge` and solving a per-request `DeepSeekHashV1` Keccak-256 WASM proof-of-work challenge (~144,000 iterations) sent in `X-Ds-Pow-Response`, along with client risk-control headers (`X-Hif-Leim`).
- Because pask talks to sites over plain HTTP without bypassing WAF challenges, solving PoW challenges, or forging anti-abuse headers, DeepSeek's web interface is not implemented.

## Google AI Mode (not implemented)

- `GET /search?udm=50&q=...` returns the page. Its `data-*` attributes hold `srtst`, `garc`, `xsrf-folif-token`, `elrc` and others.
- Answers come from `GET /async/folif?...&async=_fmt:adl,_xsrf:<folif token>` as HTML fragments. Follow-ups add `mstk` from `data-mstk` in the previous answer.
- Blockers: the search page needs JS (SearchGuard) and checks the TLS fingerprint. curl and Playwright-launched Chrome get redirected to `/sorry` (captcha) or a `SG_REL` soft block. [XD06/google-ai-mode](https://github.com/XD06/google-ai-mode) reports that a Chrome started normally and driven over CDP works, after visiting the home page first.

