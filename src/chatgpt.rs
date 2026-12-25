//! Client for ChatGPT (https://chatgpt.com/), logged in through `pask login gpt`.
//!
//! Captured from a logged-in browser:
//! - `GET /api/auth/session` (with the next-auth session cookie) returns `accessToken`, a
//!   JWT valid for 10 days. `pask login gpt` saves it; pask gets a new one the same way.
//! - Each question first calls `POST /backend-api/sentinel/chat-requirements` with a
//!   requirements token `p` (a base64 browser fingerprint). The reply has a `token` and a
//!   proof-of-work challenge (`seed`, `difficulty`) solved with an FNV-1a hash. It also
//!   asks for Turnstile and `so` tokens, but a logged-in conversation goes through
//!   without them; a logged-out one does not (`Unusual activity`).
//! - `POST /backend-api/conversation` (SSE) streams the whole assistant message in every
//!   event. Its `metadata.model_dil_v2.fallbackMarkdown` is plain markdown; `parts[0]`
//!   may hold UI markup (`<box>`, `<Link>`). Citations are private-use markers
//!   (`\u{e200}cite\u{e202}turn0search1\u{e201}`) resolved from `search_result_groups`.
//! - A follow-up sends `conversation_id` and the previous answer's id as
//!   `parent_message_id`. `history_and_training_disabled: true` makes it a temporary chat:
//!   follow-ups still work, but it stays out of the history and memory.

use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use base64::Engine as _;
use futures_util::StreamExt;
use serde_json::{Value, json};

use crate::config::{self, Session};
use crate::{Answer, Channel, USER_AGENT};

const BASE: &str = "https://chatgpt.com";

pub struct Chatgpt {
    http: reqwest::Client,
    session: Session,
    access: String,
    /// Unix seconds when `access` expires.
    expires: u64,
    /// The page's `oai-did` device id.
    device: String,
    /// Ask in temporary chats (`[gpt] temporary`).
    temporary: bool,
    conv: Option<Conv>,
}

struct Conv {
    id: String,
    /// The last answer's message id; the next question replies to it.
    parent: String,
}

impl Chatgpt {
    /// Uses the session saved by `pask login gpt`. `temporary` asks in temporary chats.
    /// `state` is a saved [`Chatgpt::state`].
    pub async fn connect(session: Session, temporary: bool, state: Option<&Value>) -> Result<Self> {
        let http = reqwest::Client::builder().user_agent(USER_AGENT).build()?;
        let access = session.storage.get("access_token").cloned().unwrap_or_default();
        let expires = crate::login::jwt_claims(&access).and_then(|c| c["exp"].as_u64()).unwrap_or(0);
        let device = session.cookie_value("oai-did").unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
        let conv = match state {
            Some(s) => {
                let field = |k: &str| s[k].as_str().filter(|v| !v.is_empty()).map(str::to_string);
                let (Some(id), Some(parent)) = (field("conversation_id"), field("parent_id")) else {
                    bail!("ChatGPT resume state needs conversation_id and parent_id");
                };
                Some(Conv { id, parent })
            }
            None => None,
        };
        let mut c = Self { http, session, access, expires, device, temporary, conv };
        c.fresh_token().await?;
        Ok(c)
    }

    /// What [`Chatgpt::connect`] needs to continue this conversation in another run;
    /// `null` before the first answer.
    pub fn state(&self) -> Value {
        match &self.conv {
            Some(c) => json!({"conversation_id": c.id, "parent_id": c.parent}),
            None => Value::Null,
        }
    }

    /// Forget the conversation; the next question starts a new one.
    pub fn reset(&mut self) {
        self.conv = None;
    }

    /// Gets a new access token from the session cookie when it expires within an hour,
    /// and saves it (and a renewed session cookie) for the next run.
    async fn fresh_token(&mut self) -> Result<()> {
        if self.expires > now() + 3600 {
            return Ok(());
        }
        let expired = || anyhow::anyhow!("the ChatGPT login expired; {}", crate::login::hint(Channel::Gpt));
        let resp = self
            .http
            .get(format!("{BASE}/api/auth/session"))
            .header("cookie", &self.session.cookie)
            .send()
            .await
            .context("GET /api/auth/session")?;
        let renewed: Vec<(String, String)> = resp
            .headers()
            .get_all("set-cookie")
            .iter()
            .filter_map(|h| h.to_str().ok()?.split(';').next()?.split_once('=').map(|(k, v)| (k.to_string(), v.to_string())))
            .filter(|(k, v)| k.starts_with("__Secure-next-auth.session-token") && !v.is_empty())
            .collect();
        let body: Value = resp.json().await.unwrap_or_default();
        let Some(token) = body["accessToken"].as_str().filter(|t| !t.is_empty()) else { return Err(expired()) };
        self.access = token.to_string();
        self.expires = crate::login::jwt_claims(token).and_then(|c| c["exp"].as_u64()).unwrap_or(now() + 3600);
        for (k, v) in renewed {
            self.session.set_cookie(&k, &v);
        }
        self.session.storage.insert("access_token".into(), token.to_string());
        config::save_session(Channel::Gpt, &self.session)?;
        Ok(())
    }

    /// Asks `query` in the current conversation. Text goes to `on_delta` as it arrives;
    /// the whole answer is returned at the end.
    pub async fn ask(&mut self, query: &str, on_delta: &mut dyn FnMut(&str)) -> Result<Answer> {
        self.fresh_token().await?;
        let mut fp = Fingerprint::new();
        let req = self
            .post("/backend-api/sentinel/chat-requirements", &json!({"p": fp.requirements()}))
            .send()
            .await
            .context("POST sentinel/chat-requirements")?;
        let req: Value = check(req).await?.json().await?;
        let Some(token) = req["token"].as_str() else {
            bail!("ChatGPT sentinel gave no token: {}", short(&req.to_string()));
        };
        let pow = &req["proofofwork"];
        let mut conversation = self
            .post("/backend-api/conversation", &request_body(query, self.conv.as_ref(), self.temporary))
            .header("accept", "text/event-stream")
            .header("openai-sentinel-chat-requirements-token", token);
        if pow["required"] == true {
            let (seed, diff) = (pow["seed"].as_str().unwrap_or_default(), pow["difficulty"].as_str().unwrap_or_default());
            conversation = conversation.header("openai-sentinel-proof-token", fp.solve(seed, diff));
        }
        let resp = conversation.send().await.context("POST /backend-api/conversation")?;
        let mut stream = check(resp).await?.bytes_stream();
        let mut turn = Turn::default();
        let mut buf = Vec::new();
        while let Some(chunk) = stream.next().await {
            buf.extend_from_slice(&chunk?);
            // SSE events end with a blank line.
            while let Some(i) = buf.windows(2).position(|w| w == b"\n\n") {
                let event: Vec<u8> = buf.drain(..i + 2).collect();
                turn.event(&String::from_utf8_lossy(&event), on_delta)?;
            }
        }
        turn.event(&String::from_utf8_lossy(&buf), on_delta)?;
        let (answer, conv) = turn.finish()?;
        if let Some(c) = conv {
            self.conv = Some(c);
        }
        Ok(answer)
    }

    fn post(&self, path: &str, body: &Value) -> reqwest::RequestBuilder {
        self.http
            .post(format!("{BASE}{path}"))
            .bearer_auth(&self.access)
            .header("oai-device-id", &self.device)
            .header("oai-language", "zh-CN")
            .header("accept-language", "zh-CN,zh;q=0.9,en;q=0.8")
            .header("origin", BASE)
            .header("referer", format!("{BASE}/"))
            .json(body)
    }
}

/// Turns error replies into errors that say what to do.
async fn check(r: reqwest::Response) -> Result<reqwest::Response> {
    let status = r.status();
    if status.is_success() {
        return Ok(r);
    }
    if status.as_u16() == 401 {
        bail!("the ChatGPT login expired; {}", crate::login::hint(Channel::Gpt));
    }
    let url = r.url().path().to_string();
    let body = r.text().await.unwrap_or_default();
    // `detail` is a string, or an object with a `message`.
    let detail = serde_json::from_str::<Value>(&body).ok().and_then(|v| {
        let d = &v["detail"];
        d.as_str().or_else(|| d["message"].as_str()).map(str::to_string)
    });
    bail!("ChatGPT {url}: HTTP {status}: {}", detail.unwrap_or_else(|| short(&body)));
}

/// The first 200 chars of `s`, for error messages.
fn short(s: &str) -> String {
    s.chars().take(200).collect()
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn request_body(query: &str, conv: Option<&Conv>, temporary: bool) -> Value {
    let mut body = json!({
        "action": "next",
        "messages": [{
            "id": uuid::Uuid::new_v4().to_string(),
            "author": {"role": "user"},
            "content": {"content_type": "text", "parts": [query]},
            "metadata": {},
        }],
        "parent_message_id": conv.map_or("client-created-root", |c| c.parent.as_str()),
        "model": "auto",
        "timezone_offset_min": -480,
        "timezone": "Asia/Shanghai",
        "history_and_training_disabled": temporary,
        "conversation_mode": {"kind": "primary_assistant"},
        "force_paragen": false,
        "system_hints": [],
        "paragen_cot_summary_display_override": "allow",
        "force_parallel_switch": "auto",
    });
    if let Some(c) = conv {
        body["conversation_id"] = json!(c.id);
    }
    body
}

/// The browser fingerprint the sentinel tokens carry: 25 fields in the order the page's
/// script sends them. Field 3 counts proof-of-work attempts, field 9 their milliseconds.
struct Fingerprint {
    config: Vec<Value>,
}

impl Fingerprint {
    fn new() -> Self {
        let ms = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0) as f64;
        let config = vec![
            json!(2180),
            json!(js_date(now())),
            json!(4_294_967_296_u64),
            json!(1),
            json!(USER_AGENT),
            json!(""),
            json!(""),
            json!("zh-CN"),
            json!("zh-CN,zh,en"),
            json!(0),
            json!("setAppBadge\u{2212}function setAppBadge() { [native code] }"),
            json!("_lightweightWebPageView"),
            json!("onplay"),
            json!(1327.4),
            json!(uuid::Uuid::new_v4().to_string()),
            json!(""),
            json!(8),
            json!(ms - 1327.4),
        ];
        let mut config = config;
        config.resize(25, json!(0));
        Self { config }
    }

    fn encoded(&self) -> String {
        base64::engine::general_purpose::STANDARD.encode(serde_json::to_string(&self.config).unwrap_or_default())
    }

    /// The `p` of `sentinel/chat-requirements`.
    fn requirements(&self) -> String {
        format!("gAAAAAC{}", self.encoded())
    }

    /// The `openai-sentinel-proof-token`: a fingerprint whose hash with `seed` sorts at or
    /// below `difficulty` (hex).
    fn solve(&mut self, seed: &str, difficulty: &str) -> String {
        let start = std::time::Instant::now();
        for i in 0..500_000_u32 {
            self.config[3] = json!(i);
            self.config[9] = json!(start.elapsed().as_millis() as u64);
            let e = self.encoded();
            if fnv1a(&format!("{seed}{e}"))[..difficulty.len().min(8)] <= *difficulty {
                return format!("gAAAAAB{e}~S");
            }
        }
        // What the page sends when it gives up: base64 of JSON "e".
        "gAAAAABwQ8Lk5FbGpA2NcR9dShT6gYjU7VxZ4DImUi~S".into()
    }
}

/// The page's FNV-1a hash with a murmur-style finish, as 8 hex digits.
fn fnv1a(text: &str) -> String {
    let mut h: u32 = 2_166_136_261;
    for c in text.encode_utf16() {
        h ^= u32::from(c);
        h = h.wrapping_mul(16_777_619);
    }
    h ^= h >> 16;
    h = h.wrapping_mul(2_246_822_507);
    h ^= h >> 13;
    h = h.wrapping_mul(3_266_489_909);
    h ^= h >> 16;
    format!("{h:08x}")
}

/// `Thu Dec 24 2026 21:29:49 GMT+0800 (China Standard Time)` for Unix seconds `t`, the
/// way JavaScript's `Date.toString()` shows it in Asia/Shanghai.
fn js_date(t: u64) -> String {
    let t = t + 8 * 3600;
    let (days, secs) = (t / 86_400, t % 86_400);
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    const WEEKDAYS: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    format!(
        "{} {} {day:02} {year} {:02}:{:02}:{:02} GMT+0800 (China Standard Time)",
        WEEKDAYS[(days % 7) as usize],
        MONTHS[(month - 1) as usize],
        secs / 3600,
        secs / 60 % 60,
        secs % 60
    )
}

/// Collects one answer from the stream.
#[derive(Default)]
struct Turn {
    text: String,
    sources: Vec<(String, String)>,
    conversation: Option<String>,
    answer_id: Option<String>,
}

impl Turn {
    /// Feeds one SSE event; only `data:` lines with a JSON object matter.
    fn event(&mut self, event: &str, on_delta: &mut dyn FnMut(&str)) -> Result<()> {
        let data: String = event.lines().filter_map(|l| l.strip_prefix("data: ")).collect();
        if !data.starts_with('{') {
            return Ok(());
        }
        let v: Value = serde_json::from_str(&data).context("parse a ChatGPT stream event")?;
        if let Some(e) = v["error"].as_str().filter(|e| !e.is_empty()) {
            bail!("ChatGPT error: {e}");
        }
        if let Some(id) = v["conversation_id"].as_str() {
            self.conversation = Some(id.to_string());
        }
        let m = &v["message"];
        let is_answer = m["author"]["role"] == "assistant"
            && m["recipient"] == "all"
            && m["content"]["content_type"] == "text"
            && (m["channel"].is_null() || m["channel"] == "final");
        if !is_answer {
            return Ok(());
        }
        self.answer_id = m["id"].as_str().map(str::to_string);
        let md = &m["metadata"];
        let raw = md["model_dil_v2"]["fallbackMarkdown"].as_str().or_else(|| m["content"]["parts"][0].as_str());
        let Some(raw) = raw else { return Ok(()) };
        let (text, sources) = resolve_markers(raw, &md["search_result_groups"]);
        self.sources = sources;
        match text.strip_prefix(self.text.as_str()) {
            Some(rest) if !rest.is_empty() => on_delta(rest),
            _ => {}
        }
        self.text = text;
        Ok(())
    }

    fn finish(self) -> Result<(Answer, Option<Conv>)> {
        let text = self.text.trim().to_string();
        if text.is_empty() {
            bail!("empty answer");
        }
        let sources = (!self.sources.is_empty()).then(|| {
            let lines: Vec<String> =
                self.sources.iter().enumerate().map(|(i, (title, url))| format!("[{}] [{title}]({url})", i + 1)).collect();
            lines.join("\n")
        });
        let conv = match (self.conversation, self.answer_id) {
            (Some(id), Some(parent)) => Some(Conv { id, parent }),
            _ => None,
        };
        Ok((Answer { text, sources, ..Default::default() }, conv))
    }
}

/// Replaces the private-use markers `\u{e200}kind\u{e202}arg…\u{e201}` in an answer:
/// `cite` becomes `[n]` (and source n), `url` a markdown link, `entity` its name; other
/// kinds and a marker still being streamed are dropped. Returns the text and the sources.
fn resolve_markers(raw: &str, groups: &Value) -> (String, Vec<(String, String)>) {
    let mut out = String::with_capacity(raw.len());
    let mut sources: Vec<(String, String)> = vec![];
    let mut rest = raw;
    while let Some(i) = rest.find('\u{e200}') {
        out.push_str(&rest[..i]);
        let tail = &rest[i + '\u{e200}'.len_utf8()..];
        let Some(end) = tail.find('\u{e201}') else {
            rest = "";
            break;
        };
        let args: Vec<&str> = tail[..end].split('\u{e202}').collect();
        rest = &tail[end + '\u{e201}'.len_utf8()..];
        match args[0] {
            "cite" => {
                for r in &args[1..] {
                    let Some((title, url)) = search_result(groups, r) else { continue };
                    let n = match sources.iter().position(|(_, u)| *u == url) {
                        Some(n) => n,
                        None => {
                            sources.push((title, url));
                            sources.len() - 1
                        }
                    };
                    out.push_str(&format!("[{}]", n + 1));
                }
            }
            "url" if args.len() >= 3 => {
                let target = args[2];
                let url = if target.starts_with("http") {
                    Some(target.to_string())
                } else {
                    search_result(groups, target).map(|(_, u)| u)
                };
                match url {
                    Some(u) => out.push_str(&format!("[{}]({u})", args[1])),
                    None => out.push_str(args[1]),
                }
            }
            "entity" if args.len() >= 2 => {
                let name = serde_json::from_str::<Value>(args[1]).ok().and_then(|v| v[1].as_str().map(str::to_string));
                out.push_str(&name.unwrap_or_default());
            }
            _ => {}
        }
    }
    out.push_str(rest);
    (out, sources)
}

/// The title and URL of search result `turn<N><kind><i>` (like `turn682998search1`).
fn search_result(groups: &Value, r: &str) -> Option<(String, String)> {
    let r = r.strip_prefix("turn")?.trim_start_matches(|c: char| c.is_ascii_digit());
    let digits = r.len() - r.trim_end_matches(|c: char| c.is_ascii_digit()).len();
    let (kind, index) = r.split_at(r.len() - digits);
    let index: u64 = index.parse().ok()?;
    let entries = groups.as_array()?.iter().flat_map(|g| g["entries"].as_array().into_iter().flatten());
    entries
        .filter(|e| e["ref_id"]["ref_type"] == kind && e["ref_id"]["ref_index"] == index)
        .find_map(|e| Some((e["title"].as_str().unwrap_or_default().to_string(), e["url"].as_str()?.to_string())))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data(v: Value) -> String {
        format!("event: delta\ndata: {v}\n\n")
    }

    fn answer(id: &str, text: &str, status: &str) -> Value {
        json!({"message": {"id": id, "author": {"role": "assistant"}, "recipient": "all", "channel": "final",
            "content": {"content_type": "text", "parts": [format!("<box>{text}</box>")]}, "status": status,
            "metadata": {"model_dil_v2": {"fallbackMarkdown": text}, "search_result_groups": [{"entries": [
                {"url": "https://doc.rust-lang.org/releases.html", "title": "Rust Release Notes",
                 "ref_id": {"turn_index": 0, "ref_type": "search", "ref_index": 1}}]}]}},
            "conversation_id": "c1", "error": null})
    }

    #[test]
    fn parses_a_stream() {
        // Shapes from a captured stream: other events, the memory tool, thinking, then the
        // answer growing event by event.
        let events = [
            "data: {\"type\":\"resume_conversation_token\",\"token\":\"x\"}\n\n".to_string(),
            data(json!({"message": {"id": "m0", "author": {"role": "assistant"}, "recipient": "bio",
                "content": {"content_type": "code", "text": "用户叫小明"}}, "conversation_id": "c1"})),
            data(json!({"message": {"id": "m1", "author": {"role": "assistant"}, "recipient": "all",
                "content": {"content_type": "thoughts", "thoughts": []}}, "conversation_id": "c1"})),
            data(answer("a1", "Rust 1.101.0", "in_progress")),
            data(answer("a1", "Rust 1.101.0 已发布\u{e200}cite\u{e202}turn682998sea", "in_progress")),
            data(answer("a1", "Rust 1.101.0 已发布\u{e200}cite\u{e202}turn682998search1\u{e201}。", "finished_successfully")),
            "data: [DONE]\n\n".to_string(),
        ];
        let mut t = Turn::default();
        let mut deltas = vec![];
        for e in &events {
            t.event(e, &mut |d| deltas.push(d.to_string())).unwrap();
        }
        assert_eq!(deltas, ["Rust 1.101.0", " 已发布", "[1]。"], "a marker still streaming is held back");
        let (a, conv) = t.finish().unwrap();
        assert_eq!(a.text, "Rust 1.101.0 已发布[1]。");
        assert_eq!(a.sources.as_deref(), Some("[1] [Rust Release Notes](https://doc.rust-lang.org/releases.html)"));
        let conv = conv.unwrap();
        assert_eq!((conv.id.as_str(), conv.parent.as_str()), ("c1", "a1"));
    }

    #[test]
    fn markers_become_links_and_names() {
        let groups = answer("a", "", "")["message"]["metadata"]["search_result_groups"].clone();
        let raw = "\u{e200}url\u{e202}Notes\u{e202}turn5search1\u{e201} · \u{e200}url\u{e202}Rust\u{e202}https://www.rust-lang.org/\u{e201} · \u{e200}entity\u{e202}[\"company\",\"Mozilla\",\"x\"]\u{e201} · \u{e200}image_group\u{e202}{}\u{e201}";
        let (text, sources) = resolve_markers(raw, &groups);
        assert_eq!(text, "[Notes](https://doc.rust-lang.org/releases.html) · [Rust](https://www.rust-lang.org/) · Mozilla · ");
        assert!(sources.is_empty());
    }

    #[test]
    fn stream_errors_surface() {
        let mut t = Turn::default();
        let e = t.event(&data(json!({"error": "Something went wrong"})), &mut |_| {}).unwrap_err();
        assert!(e.to_string().contains("Something went wrong"));
        assert!(Turn::default().finish().is_err(), "no answer is an error");
    }

    #[test]
    fn fingerprint_tokens() {
        assert_eq!(fnv1a(""), "ab3e7c0b");
        assert_eq!(js_date(0), "Thu Jan 01 1970 08:00:00 GMT+0800 (China Standard Time)");
        assert_eq!(js_date(1_798_118_989), "Thu Dec 24 2026 21:29:49 GMT+0800 (China Standard Time)");
        let mut fp = Fingerprint::new();
        let p = fp.requirements();
        let config: Vec<Value> =
            serde_json::from_slice(&base64::engine::general_purpose::STANDARD.decode(&p[7..]).unwrap()).unwrap();
        assert_eq!((p.starts_with("gAAAAAC"), config.len()), (true, 25));
        let proof = fp.solve("0.5", "0fffff");
        let e = proof.strip_prefix("gAAAAAB").and_then(|r| r.strip_suffix("~S")).unwrap();
        assert!(fnv1a(&format!("0.5{e}"))[..6] <= *"0fffff");
    }

    #[test]
    fn follow_up_body() {
        let b = request_body("q", Some(&Conv { id: "c1".into(), parent: "a1".into() }), true);
        assert_eq!((b["conversation_id"].as_str(), b["parent_message_id"].as_str()), (Some("c1"), Some("a1")));
        assert_eq!(b["history_and_training_disabled"], true);
        let b = request_body("q", None, false);
        assert_eq!(b["history_and_training_disabled"], false);
        assert!(b.get("conversation_id").is_none());
        assert_eq!(b["parent_message_id"], "client-created-root");
        assert_eq!(b["messages"][0]["content"]["parts"][0], "q");
    }
}
