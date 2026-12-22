//! Client for 智谱清言 (https://chatglm.cn/), as a guest.
//!
//! Captured from the web page:
//! - Every API request carries `X-Device-Id`, `X-Timestamp`, `X-Nonce` and `X-Sign` (see
//!   [`sign`]). The device id is a random hex UUID the page keeps in local storage.
//! - `POST /chatglm/user-api/guest/access` with `{}` returns a guest `access_token` (a JWT
//!   valid for 24 hours, tied to the device id). Guests get a few answers per device; then
//!   `chat/stream` answers with plain JSON `{"status": 500, "message": "您已多次体验过对话,
//!   请登录后继续使用"}` instead of a stream.
//! - A login (`pask login glm`) leaves `chatglm_token` / `chatglm_refresh_token` cookies and
//!   the page's device id `chatglm-deid` in localStorage. `POST /chatglm/user-api/user/refresh`
//!   with `Authorization: Bearer <refresh_token>` returns a new pair.
//! - `POST /chatglm/agent-api/chat/stream` with `Authorization: Bearer <token>` streams the
//!   answer as SSE. Each event is the whole message so far as `parts`; a part's `content`
//!   holds `text` pieces (the answer), `think`, `tool_calls` and `tool_result` (search results).
//!   A follow-up sends the `conversation_id` of the first answer.

use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, anyhow, bail};
use futures_util::StreamExt;
use md5::{Digest as _, Md5};
use serde_json::{Value, json};

use crate::config::{self, Session};
use crate::{Answer, Channel, USER_AGENT};

const API: &str = "https://chatglm.cn/chatglm";
/// Hard-coded in the page bundle, in the function that builds `X-Sign`.
const SIGN_SECRET: &str = "8a1317a7468aa3ad86e997d08f3f31cb";
/// The page's default assistant ("ChatGLM").
const ASSISTANT_ID: &str = "65940acff94777010aa6b796";
const MODEL: &str = "glm-5.3-flash";

pub struct Chatglm {
    http: reqwest::Client,
    device_id: String,
    token: String,
    /// The `pask login glm` session, when logged in; `None` for a guest.
    login: Option<Session>,
    conversation: Option<String>,
}

impl Chatglm {
    /// Uses the `pask login glm` session when there is one, or else gets a guest token for
    /// `device_id`. `state` is a saved [`Chatglm::state`].
    pub async fn connect(device_id: String, login: Option<Session>, state: Option<&Value>) -> Result<Self> {
        let http = reqwest::Client::builder().user_agent(USER_AGENT).build()?;
        let mut c = Self { http, device_id, token: String::new(), login: None, conversation: None };
        match login {
            Some(s) => c.use_login(s).await?,
            None => c.guest().await?,
        }
        if let Some(s) = state {
            let id = s["conversation_id"].as_str().filter(|v| !v.is_empty());
            let Some(id) = id else { bail!("智谱清言 resume state needs conversation_id") };
            c.conversation = Some(id.to_string());
        }
        Ok(c)
    }

    async fn guest(&mut self) -> Result<()> {
        let r: Value = self
            .post("/user-api/guest/access")
            .json(&json!({}))
            .send()
            .await
            .context("POST guest/access")?
            .error_for_status()?
            .json()
            .await?;
        if r["status"] != 0 {
            bail!("智谱清言 guest login failed: {}", r["message"].as_str().unwrap_or("unknown error"));
        }
        self.token = r["result"]["access_token"]
            .as_str()
            .filter(|t| !t.is_empty())
            .ok_or_else(|| anyhow!("智谱清言 guest login returned no token"))?
            .to_string();
        Ok(())
    }

    /// Takes the logged-in tokens, refreshing them when the access token is about to expire.
    async fn use_login(&mut self, mut s: Session) -> Result<()> {
        if let Some(d) = s.storage.get("chatglm-deid").filter(|d| !d.is_empty()) {
            self.device_id = d.clone();
        }
        let access = s.cookie_value("chatglm_token").unwrap_or_default();
        let exp = crate::login::jwt_claims(&access).and_then(|c| c["exp"].as_u64()).unwrap_or(0);
        if exp > now() + 300 {
            self.token = access;
            self.login = Some(s);
            return Ok(());
        }
        let Some(refresh) = s.cookie_value("chatglm_refresh_token") else {
            bail!("the 智谱清言 login has no refresh token; {}", crate::login::hint(Channel::Glm));
        };
        let resp = self
            .post("/user-api/user/refresh")
            .bearer_auth(&refresh)
            .json(&json!({}))
            .send()
            .await
            .context("POST user/refresh")?;
        let http = resp.status();
        let r: Value = resp.json().await.unwrap_or_default();
        let ok = r["status"] == 0 || r["status"] == 200;
        let (Some(a), Some(rt)) = (r["result"]["access_token"].as_str(), r["result"]["refresh_token"].as_str()) else {
            if http.as_u16() == 401 || !ok {
                bail!("the 智谱清言 login expired; {}", crate::login::hint(Channel::Glm));
            }
            bail!("智谱清言 token refresh returned no tokens");
        };
        s.set_cookie("chatglm_token", a);
        s.set_cookie("chatglm_refresh_token", rt);
        config::save_session(Channel::Glm, &s)?;
        self.token = a.to_string();
        self.login = Some(s);
        Ok(())
    }

    /// What [`Chatglm::connect`] needs to continue this conversation in another run;
    /// `null` before the first answer.
    pub fn state(&self) -> Value {
        match &self.conversation {
            Some(id) => json!({"conversation_id": id}),
            None => Value::Null,
        }
    }

    /// Forget the conversation; the next question starts a new one.
    pub fn reset(&mut self) {
        self.conversation = None;
    }

    fn post(&self, path: &str) -> reqwest::RequestBuilder {
        let v = sign_now();
        let mut b = self
            .http
            .post(format!("{API}{path}"))
            .header("app-name", "chatglm")
            .header("x-app-platform", "pc")
            .header("x-app-version", "0.0.1")
            .header("x-device-id", &self.device_id)
            .header("x-request-id", uuid::Uuid::new_v4().simple().to_string())
            .header("x-timestamp", &v.timestamp)
            .header("x-nonce", &v.nonce)
            .header("x-sign", &v.sign)
            .header("origin", "https://chatglm.cn")
            .header("referer", "https://chatglm.cn/");
        if !self.token.is_empty() {
            b = b.bearer_auth(&self.token);
        }
        b
    }

    /// Asks `query` in the current conversation. Text goes to `on_delta` as it arrives;
    /// the whole answer is returned at the end.
    pub async fn ask(&mut self, query: &str, on_delta: &mut dyn FnMut(&str)) -> Result<Answer> {
        let body = json!({
            "assistant_id": ASSISTANT_ID,
            "conversation_id": self.conversation.as_deref().unwrap_or(""),
            "chat_type": "user_chat",
            "meta_data": {
                "cogview": {"rm_label_watermark": false},
                "is_test": false,
                "input_question_type": "xxxx",
                "channel": "",
                "chat_mode": "main_chat",
                "reasoning_effort": "low",
                "selected_model": MODEL,
                "is_networking": true,
                "platform": "pc",
            },
            "messages": [{"role": "user", "content": [{"type": "text", "text": query}]}],
        });
        let resp = self
            .post("/agent-api/chat/stream")
            .header("accept", "text/event-stream")
            .json(&body)
            .send()
            .await
            .context("POST chat/stream")?;
        if resp.status().as_u16() == 401 {
            if self.login.is_some() {
                bail!("the 智谱清言 login expired; {}", crate::login::hint(Channel::Glm));
            }
            bail!("智谱清言 guest token expired; run pask again");
        }
        let resp = resp.error_for_status()?;
        // Refusals come back as one JSON object instead of a stream.
        let is_json = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|t| t.starts_with("application/json"));
        if is_json {
            let r: Value = resp.json().await.unwrap_or_default();
            bail!("{}", refusal(&r, self.login.is_some()));
        }
        let mut stream = resp.bytes_stream();
        let mut turn = Turn::default();
        let mut buf = Vec::new();
        while let Some(chunk) = stream.next().await {
            buf.extend_from_slice(&chunk?);
            while let Some(pos) = buf.iter().position(|&b| b == b'\n') {
                let line: Vec<u8> = buf.drain(..=pos).collect();
                turn.feed(String::from_utf8_lossy(&line).trim(), on_delta)?;
            }
        }
        turn.feed(String::from_utf8_lossy(&buf).trim(), on_delta)?;
        if let Some(id) = &turn.conversation {
            self.conversation = Some(id.clone());
        }
        turn.finish()
    }
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// The error for a `chat/stream` reply that is a JSON object rather than a stream.
fn refusal(r: &Value, logged_in: bool) -> String {
    let msg = r["message"].as_str().filter(|m| !m.is_empty()).unwrap_or("request refused");
    if !logged_in && msg.contains("登录") {
        return format!("智谱清言: {msg} (guest limit reached; {})", crate::login::hint(Channel::Glm));
    }
    format!("智谱清言 error {}: {msg}", r["status"])
}

#[derive(Debug, PartialEq, Eq)]
pub struct Verify {
    pub timestamp: String,
    pub nonce: String,
    pub sign: String,
}

/// Port of the page's `X-Sign`: `md5("{timestamp}-{nonce}-{secret}")`. The timestamp is
/// Unix milliseconds with its second-to-last digit replaced by a check digit: the sum of
/// the other digits, mod 10.
pub fn sign(millis: u64, nonce: &str) -> Verify {
    let t = millis.to_string();
    let d: Vec<u32> = t.bytes().map(|b| u32::from(b - b'0')).collect();
    let n = d.len();
    let check = (d.iter().sum::<u32>() - d[n - 2]) % 10;
    let timestamp = format!("{}{check}{}", &t[..n - 2], &t[n - 1..]);
    let sign = hex::encode(Md5::digest(format!("{timestamp}-{nonce}-{SIGN_SECRET}")));
    Verify { timestamp, nonce: nonce.to_string(), sign }
}

fn sign_now() -> Verify {
    let ms = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
    sign(ms, &uuid::Uuid::new_v4().simple().to_string())
}

/// A device id the way the page makes one: a random UUID as 32 hex digits.
pub fn new_device_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

/// Collects one answer from the SSE events of `chat/stream`.
#[derive(Default)]
struct Turn {
    /// Answer text per part (`logic_id`), in order.
    texts: Vec<(String, String)>,
    sources: Vec<(String, String)>,
    conversation: Option<String>,
    done: bool,
}

impl Turn {
    fn feed(&mut self, line: &str, on_delta: &mut dyn FnMut(&str)) -> Result<()> {
        let Some(data) = line.strip_prefix("data:").map(str::trim) else {
            return Ok(());
        };
        // Keep-alives come as `data: HEARTBEAT`.
        let Ok(v) = serde_json::from_str::<Value>(data) else {
            return Ok(());
        };
        if let Some(id) = v["conversation_id"].as_str().filter(|s| !s.is_empty()) {
            self.conversation = Some(id.to_string());
        }
        if let Some(e) = v["last_error"].as_object().filter(|e| !e.is_empty()) {
            let msg = e.get("message").or_else(|| e.get("msg")).and_then(Value::as_str);
            bail!("智谱清言 error: {}", msg.map_or_else(|| Value::Object(e.clone()).to_string(), str::to_string));
        }
        // Events carry new pieces, except `meta_data.full` ones that repeat whole parts.
        let full = v["meta_data"]["full"] == true;
        for part in v["parts"].as_array().into_iter().flatten() {
            let id = part["logic_id"].as_str().unwrap_or_default();
            for c in part["content"].as_array().into_iter().flatten() {
                match c["type"].as_str() {
                    Some("text") => self.text(id, c["text"].as_str().unwrap_or_default(), full, on_delta),
                    Some("tool_result") => self.sources(c["content"].as_str().unwrap_or_default()),
                    _ => {}
                }
            }
        }
        if v["status"] == "finish" {
            self.done = true;
        }
        Ok(())
    }

    fn text(&mut self, id: &str, t: &str, full: bool, on_delta: &mut dyn FnMut(&str)) {
        let i = match self.texts.iter().position(|(p, _)| p == id) {
            Some(i) => i,
            None => {
                self.texts.push((id.to_string(), String::new()));
                self.texts.len() - 1
            }
        };
        let so_far = &mut self.texts[i].1;
        if !full {
            so_far.push_str(t);
            on_delta(t);
        } else if let Some(rest) = t.strip_prefix(so_far.as_str()) {
            // A whole part: send only what the pieces missed.
            if !rest.is_empty() {
                on_delta(rest);
            }
            *so_far = t.to_string();
        } else {
            *so_far = t.to_string();
        }
    }

    /// Search results come as `[ref_id=turn1search0†Title†https://url]` lines.
    fn sources(&mut self, content: &str) {
        for line in content.lines() {
            let Some(rest) = line.strip_prefix("[ref_id=") else { continue };
            let Some(inner) = rest.strip_suffix(']') else { continue };
            let mut f = inner.split('†');
            let (_, Some(title), Some(url)) = (f.next(), f.next(), f.next()) else { continue };
            if !self.sources.iter().any(|(_, u)| u == url) {
                self.sources.push((title.to_string(), url.to_string()));
            }
        }
    }

    fn finish(self) -> Result<Answer> {
        let text = self.texts.iter().map(|(_, t)| t.as_str()).collect::<Vec<_>>().join("\n\n").trim().to_string();
        if text.is_empty() {
            bail!(if self.done { "empty answer" } else { "智谱清言 stream ended before the answer" });
        }
        let sources = self
            .sources
            .iter()
            .enumerate()
            .map(|(i, (title, url))| format!("[{}] [{title}]({url})", i + 1))
            .collect::<Vec<_>>()
            .join("\n");
        Ok(Answer { text, related: vec![], sources: Some(sources).filter(|s| !s.is_empty()) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Header values captured from a real browser request.
    #[test]
    fn sign_matches_browser() {
        // The browser's timestamp already has its check digit; signing its raw time gives it back.
        let v = sign(1797914207278, "828b628863554cdfa9617e12cfb29538");
        assert_eq!(v.timestamp, "1797914207278");
        assert_eq!(v.sign, "b4a09e07d0881584f6f58ee7815a5ad9");
        assert_eq!(sign(1797914207208, "x").timestamp, "1797914207278");
    }

    /// A first turn captured from the page (ids shortened).
    const FIRST: [&str; 4] = [
        r#"data: {"id":"m1","conversation_id":"c1","parts":[],"created_at":"2026-12-22 12:36:47","status":"init","last_error":{},"meta_data":{}}"#,
        r#"data: {"id":"m1","conversation_id":"c1","parts":[{"id":"m1","logic_id":"dd0afe5a","role":"assistant","content":[{"type":"text","text":"好的","tool_calls":{}}],"status":"init"}],"status":"init","last_error":{},"meta_data":{}}"#,
        r#"data: {"id":"m1","conversation_id":"c1","parts":[{"id":"m1","logic_id":"dd0afe5a","role":"assistant","content":[{"type":"text","text":"好的","tool_calls":{}}],"status":"finish"}],"status":"init","last_error":{},"meta_data":{"full":true}}"#,
        r#"data: {"id":"m1","conversation_id":"c1","parts":[{"id":"m1","logic_id":"dd0afe5a","role":"assistant","content":[{"type":"text","text":"好的","tool_calls":{}}],"status":"finish"}],"status":"finish","last_error":{},"meta_data":{"full":true}}"#,
    ];

    #[test]
    fn parses_a_first_turn() {
        let mut t = Turn::default();
        let mut deltas = vec![];
        for l in FIRST {
            t.feed(l, &mut |d| deltas.push(d.to_string())).unwrap();
        }
        assert_eq!(t.conversation.as_deref(), Some("c1"));
        assert_eq!(deltas, ["好的"], "full events do not repeat text");
        assert_eq!(t.finish().unwrap().text, "好的");
    }

    #[test]
    fn parses_a_searched_answer() {
        let lines = [
            r#"data: {"conversation_id":"c2","parts":[{"logic_id":"tool","role":"tool","content":[{"type":"tool_result","content":"[ref_id=turn1search0†Rust Release Notes†https://doc.rust-lang.org/1.85.0/releases.html]\nRust 1.85.0 …\n[ref_id=turn1search1†Announcing Rust 1.85.0†https://blog.rust-lang.org/2025/02/20/Rust-1.85.0.html]\n…"}],"status":"finish"}],"status":"init","last_error":{},"meta_data":{"full":true}}"#,
            "data: HEARTBEAT",
            r#"data: {"conversation_id":"c2","parts":[{"logic_id":"a","role":"assistant","content":[{"type":"text","text":"Rust 1.85 于 "}],"status":"init"}],"status":"init","last_error":{},"meta_data":{}}"#,
            r#"data: {"conversation_id":"c2","parts":[{"logic_id":"a","role":"assistant","content":[{"type":"text","text":"**2025年2月20日** 发布【turn1search0】"}],"status":"init"}],"status":"init","last_error":{},"meta_data":{}}"#,
            r#"data: {"conversation_id":"c2","parts":[{"logic_id":"a","role":"assistant","content":[{"type":"text","text":"Rust 1.85 于 **2025年2月20日** 发布【turn1search0】。"}],"status":"finish"}],"status":"finish","last_error":{},"meta_data":{"full":true}}"#,
        ];
        let mut t = Turn::default();
        let mut deltas = vec![];
        for l in lines {
            t.feed(l, &mut |d| deltas.push(d.to_string())).unwrap();
        }
        assert_eq!(deltas, ["Rust 1.85 于 ", "**2025年2月20日** 发布【turn1search0】", "。"]);
        let a = t.finish().unwrap();
        assert_eq!(a.text, deltas.concat());
        assert_eq!(
            a.sources.as_deref(),
            Some(
                "[1] [Rust Release Notes](https://doc.rust-lang.org/1.85.0/releases.html)\n\
                 [2] [Announcing Rust 1.85.0](https://blog.rust-lang.org/2025/02/20/Rust-1.85.0.html)"
            )
        );
    }

    #[test]
    fn guest_limit_says_how_to_log_in() {
        // Captured: the reply once a guest device has used up its answers.
        let r: Value = serde_json::from_str(
            r#"{"status":500,"message":"您已多次体验过对话, 请登录后继续使用","result":null,"rid":"0558879972dd4400"}"#,
        )
        .unwrap();
        let e = refusal(&r, false);
        assert!(e.contains("您已多次体验过对话") && e.contains("pask login glm"), "{e}");
        assert!(!refusal(&r, true).contains("pask login glm"));
    }

    #[test]
    fn stream_errors_are_errors() {
        let l = r#"data: {"conversation_id":"c","parts":[],"status":"error","last_error":{"message":"访问过于频繁"},"meta_data":{}}"#;
        assert!(Turn::default().feed(l, &mut |_| {}).unwrap_err().to_string().contains("访问过于频繁"));
        assert!(Turn::default().finish().is_err());
    }
}
