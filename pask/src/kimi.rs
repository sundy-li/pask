//! Client for Kimi (https://www.kimi.com/), logged in through `pask login kimi`.
//!
//! Captured from a logged-in browser:
//! - The page keeps `access_token` (a JWT valid for 15 minutes) and `refresh_token` (valid
//!   for 90 days) in localStorage. A new pair comes from `AuthService/RefreshToken` on
//!   `auth.kimi.com`.
//! - `POST /apiv2/kimi.gateway.chat.v1.ChatService/Chat` is a Connect server-streaming
//!   call (`application/connect+json`): the request and every reply are frames of one flag
//!   byte, a 4-byte big-endian length and a JSON message. Replies are `op: set | append`
//!   patches to `chat`, `message` and `block` objects; `block.text` is the answer.
//! - A follow-up sends `chat_id` and the previous answer's message id as `parent_id`.

use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use futures_util::StreamExt;
use serde_json::{Value, json};

use crate::config::{self, Session};
use crate::{Answer, Channel, USER_AGENT};

const CHAT_URL: &str = "https://www.kimi.com/apiv2/kimi.gateway.chat.v1.ChatService/Chat";
/// `AuthService/RefreshToken` on the page's `AUTH_API_HOST`, a Connect unary call.
const REFRESH_URL: &str = "https://auth.kimi.com/api/account.gateway.v1.AuthService/RefreshToken";
const MODEL: &str = "k28-instant";

pub struct Kimi {
    http: reqwest::Client,
    session: Session,
    access: String,
    /// Unix seconds when `access` expires.
    expires: u64,
    chat: Option<Chat>,
}

struct Chat {
    id: String,
    /// The last answer's message id; the next question replies to it.
    parent: String,
}

impl Kimi {
    /// Uses the session saved by `pask login kimi`. `state` is a saved [`Kimi::state`].
    pub async fn connect(session: Session, state: Option<&Value>) -> Result<Self> {
        let http = reqwest::Client::builder().user_agent(USER_AGENT).build()?;
        let access = session.storage.get("access_token").cloned().unwrap_or_default();
        let expires = jwt_exp(&access).unwrap_or(0);
        let chat = match state {
            Some(s) => {
                let field = |k: &str| s[k].as_str().filter(|v| !v.is_empty()).map(str::to_string);
                let (Some(id), Some(parent)) = (field("chat_id"), field("parent_id")) else {
                    bail!("Kimi resume state needs chat_id and parent_id");
                };
                Some(Chat { id, parent })
            }
            None => None,
        };
        let mut k = Self { http, session, access, expires, chat };
        k.fresh_token().await?;
        Ok(k)
    }

    /// What [`Kimi::connect`] needs to continue this chat in another run; `null` before
    /// the first answer.
    pub fn state(&self) -> Value {
        match &self.chat {
            Some(c) => json!({"chat_id": c.id, "parent_id": c.parent}),
            None => Value::Null,
        }
    }

    /// Forget the chat; the next question starts a new one.
    pub fn reset(&mut self) {
        self.chat = None;
    }

    /// Refreshes the access token when it expires within a minute, and saves the new
    /// tokens so the next run starts from them.
    async fn fresh_token(&mut self) -> Result<()> {
        if self.expires > now() + 60 {
            return Ok(());
        }
        let refresh = self.session.storage.get("refresh_token").cloned().unwrap_or_default();
        if refresh.is_empty() {
            bail!("not logged in to Kimi; {}", crate::login::hint(Channel::Kimi));
        }
        let resp = self
            .http
            .post(REFRESH_URL)
            .header("connect-protocol-version", "1")
            .header("x-msh-platform", "web")
            .header("origin", "https://www.kimi.com")
            .header("referer", "https://www.kimi.com/")
            .json(&json!({"refresh_token": refresh}))
            .send()
            .await
            .context("refresh the Kimi token")?;
        let status = resp.status();
        let body: Value = resp.json().await.unwrap_or_default();
        // Connect JSON may use proto or camelCase field names.
        let field = |a: &str, b: &str| body[a].as_str().or_else(|| body[b].as_str()).filter(|t| !t.is_empty());
        let (Some(access), Some(refresh)) = (field("access_token", "accessToken"), field("refresh_token", "refreshToken"))
        else {
            if status.as_u16() == 401 || status.as_u16() == 403 || body["code"] == "unauthenticated" {
                bail!("the Kimi login expired; {}", crate::login::hint(Channel::Kimi));
            }
            bail!("Kimi token refresh failed (HTTP {status}): {}", body.to_string().chars().take(200).collect::<String>());
        };
        self.access = access.to_string();
        self.expires = jwt_exp(access).unwrap_or(now() + 600);
        self.session.storage.insert("access_token".into(), access.to_string());
        self.session.storage.insert("refresh_token".into(), refresh.to_string());
        config::save_session(Channel::Kimi, &self.session)?;
        Ok(())
    }

    /// Asks `query` in the current chat. Text goes to `on_delta` as it arrives; the whole
    /// answer is returned at the end.
    pub async fn ask(&mut self, query: &str, on_delta: &mut dyn FnMut(&str)) -> Result<Answer> {
        self.fresh_token().await?;
        let resp = self
            .http
            .post(CHAT_URL)
            .bearer_auth(&self.access)
            .header("content-type", "application/connect+json")
            .header("connect-protocol-version", "1")
            .header("x-msh-platform", "web")
            .header("x-msh-version", "2.3.0")
            .header("x-language", "zh-CN")
            .header("r-timezone", "Asia/Shanghai")
            .header("origin", "https://www.kimi.com")
            .header("referer", "https://www.kimi.com/")
            .body(frame(&request_body(query, self.chat.as_ref())))
            .send()
            .await
            .context("POST ChatService/Chat")?;
        if resp.status().as_u16() == 401 {
            bail!("the Kimi login expired; {}", crate::login::hint(Channel::Kimi));
        }
        let mut stream = resp.error_for_status()?.bytes_stream();
        let mut turn = Turn::default();
        let mut buf = Vec::new();
        while let Some(chunk) = stream.next().await {
            buf.extend_from_slice(&chunk?);
            while let Some((msg, used)) = unframe(&buf)? {
                buf.drain(..used);
                turn.feed(&msg, on_delta)?;
            }
        }
        let (answer, chat) = turn.finish()?;
        if let Some(c) = chat {
            self.chat = Some(c);
        }
        Ok(answer)
    }
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// The `exp` claim of a JWT, without checking its signature.
fn jwt_exp(token: &str) -> Option<u64> {
    use base64::Engine as _;
    let payload = token.split('.').nth(1)?;
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(payload.trim_end_matches('=')).ok()?;
    serde_json::from_slice::<Value>(&bytes).ok()?["exp"].as_u64()
}

fn request_body(query: &str, chat: Option<&Chat>) -> Value {
    let mut message = json!({
        "role": "user",
        "blocks": [{"message_id": "", "text": {"content": query}}],
        "scenario": "SCENARIO_CHAT",
        "is_goal": false,
    });
    let mut body = json!({
        "scenario": "SCENARIO_CHAT",
        "tools": [{"type": "TOOL_TYPE_SEARCH", "search": {}}],
        "message": {},
        "options": {"thinking": true, "enable_plugin": true, "reasoning_effort": "REASONING_EFFORT_LOW", "model": MODEL},
        "project_id": "",
    });
    if let Some(c) = chat {
        message["parent_id"] = json!(c.parent);
        body["chat_id"] = json!(c.id);
    }
    body["message"] = message;
    body
}

/// One Connect frame: flag 0, big-endian length, JSON.
fn frame(v: &Value) -> Vec<u8> {
    let json = v.to_string().into_bytes();
    let mut out = Vec::with_capacity(json.len() + 5);
    out.push(0);
    out.extend_from_slice(&u32::try_from(json.len()).unwrap_or(u32::MAX).to_be_bytes());
    out.extend_from_slice(&json);
    out
}

/// The first whole frame in `buf` and its size in bytes. An end-of-stream frame (flag 2)
/// carrying an error becomes that error.
fn unframe(buf: &[u8]) -> Result<Option<(Value, usize)>> {
    if buf.len() < 5 {
        return Ok(None);
    }
    let len = u32::from_be_bytes([buf[1], buf[2], buf[3], buf[4]]) as usize;
    if buf.len() < 5 + len {
        return Ok(None);
    }
    let v: Value = serde_json::from_slice(&buf[5..5 + len]).context("parse a Kimi stream frame")?;
    if buf[0] & 2 != 0
        && let Some(e) = v.get("error")
    {
        let msg = e["message"].as_str().or_else(|| e["code"].as_str()).unwrap_or("error");
        if e["code"] == "unauthenticated" {
            bail!("the Kimi login expired; {}", crate::login::hint(Channel::Kimi));
        }
        bail!("Kimi error: {msg}");
    }
    Ok(Some((v, 5 + len)))
}

/// Collects one answer from the stream's patches.
#[derive(Default)]
struct Turn {
    /// Answer text per block id, in order.
    texts: Vec<(String, String)>,
    chat_id: Option<String>,
    answer_id: Option<String>,
}

impl Turn {
    fn feed(&mut self, v: &Value, on_delta: &mut dyn FnMut(&str)) -> Result<()> {
        if let Some(id) = v["chat"]["id"].as_str() {
            self.chat_id = Some(id.to_string());
        }
        let m = &v["message"];
        if m["role"] == "assistant"
            && let Some(id) = m["id"].as_str()
        {
            self.answer_id = Some(id.to_string());
        }
        if m["status"] == "MESSAGE_STATUS_FAILED" {
            bail!("Kimi could not answer");
        }
        let b = &v["block"];
        if let Some(t) = b["text"]["content"].as_str() {
            let id = b["id"].as_str().unwrap_or_default();
            let i = match self.texts.iter().position(|(k, _)| k == id) {
                Some(i) => i,
                None => {
                    self.texts.push((id.to_string(), String::new()));
                    self.texts.len() - 1
                }
            };
            // `set` replaces the block's text, `append` adds to it.
            let text = &mut self.texts[i].1;
            if v["op"] == "append" {
                text.push_str(t);
                on_delta(t);
            } else if let Some(rest) = t.strip_prefix(text.as_str()) {
                on_delta(rest);
                *text = t.to_string();
            } else {
                *text = t.to_string();
            }
        }
        Ok(())
    }

    fn finish(self) -> Result<(Answer, Option<Chat>)> {
        let text = self.texts.iter().map(|(_, t)| t.as_str()).collect::<Vec<_>>().join("\n\n").trim().to_string();
        if text.is_empty() {
            bail!("empty answer");
        }
        let chat = match (self.chat_id, self.answer_id) {
            (Some(id), Some(parent)) => Some(Chat { id, parent }),
            _ => None,
        };
        Ok((Answer { text, ..Default::default() }, chat))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Messages captured from a real stream (ids shortened, thinking trimmed).
    const STREAM: [&str; 9] = [
        r#"{"heartbeat": {}}"#,
        r#"{"op": "set", "eventOffset": 1, "chat": {"id": "c1", "name": "未命名会话"}}"#,
        r#"{"op": "set", "mask": "message", "eventOffset": 4, "message": {"id": "u1", "parentId": "c1", "role": "user", "status": "MESSAGE_STATUS_COMPLETED"}}"#,
        r#"{"op": "set", "mask": "message", "eventOffset": 5, "message": {"id": "a1", "parentId": "u1", "role": "assistant", "status": "MESSAGE_STATUS_GENERATING"}}"#,
        r#"{"op": "set", "mask": "block.think", "eventOffset": 9, "block": {"id": "3", "parentId": "2", "think": {"content": "用户"}}}"#,
        r#"{"op": "set", "mask": "block.text", "eventOffset": 33, "block": {"id": "4", "parentId": "", "text": {"content": "Rust 1.85.0 于 "}}}"#,
        r#"{"op": "append", "mask": "block.text.content", "eventOffset": 34, "block": {"id": "4", "text": {"content": "2025 年 2 月 20 日发布。"}}}"#,
        r#"{"op": "set", "mask": "message.status", "eventOffset": 35, "message": {"id": "a1", "status": "MESSAGE_STATUS_COMPLETED"}}"#,
        r#"{"eventOffset": 36, "done": {}}"#,
    ];

    #[test]
    fn parses_a_stream() {
        let mut t = Turn::default();
        let mut deltas = vec![];
        for s in STREAM {
            t.feed(&serde_json::from_str(s).unwrap(), &mut |d| deltas.push(d.to_string())).unwrap();
        }
        assert_eq!(deltas, ["Rust 1.85.0 于 ", "2025 年 2 月 20 日发布。"], "thinking is left out");
        let (a, chat) = t.finish().unwrap();
        assert_eq!(a.text, "Rust 1.85.0 于 2025 年 2 月 20 日发布。");
        let chat = chat.unwrap();
        assert_eq!((chat.id.as_str(), chat.parent.as_str()), ("c1", "a1"));
    }

    #[test]
    fn frames_round_trip_and_end_errors_surface() {
        let f = frame(&json!({"a": 1}));
        assert_eq!(&f[..5], &[0, 0, 0, 0, 7]);
        let (v, used) = unframe(&f).unwrap().unwrap();
        assert_eq!((v, used), (json!({"a": 1}), f.len()));
        assert!(unframe(&f[..6]).unwrap().is_none(), "partial frame waits for more");
        let mut end = frame(&json!({"error": {"code": "unauthenticated", "message": "token expired"}}));
        end[0] = 2;
        assert!(unframe(&end).unwrap_err().to_string().contains("pask login kimi"));
        let mut ok_end = frame(&json!({}));
        ok_end[0] = 2;
        assert!(unframe(&ok_end).unwrap().is_some());
    }

    #[test]
    fn follow_up_body_and_jwt_exp() {
        let b = request_body("q", Some(&Chat { id: "c1".into(), parent: "a1".into() }));
        assert_eq!((b["chat_id"].as_str(), b["message"]["parent_id"].as_str()), (Some("c1"), Some("a1")));
        assert!(request_body("q", None).get("chat_id").is_none());
        // {"exp":1797916800}
        assert_eq!(jwt_exp("e30.eyJleHAiOjE3OTc5MTY4MDB9.sig"), Some(1797916800));
        assert_eq!(jwt_exp("nope"), None);
    }
}
