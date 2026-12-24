//! 豆包 (www.doubao.com), logged in via `pask login doubao`.
//!
//! Uses Doubao's web SSE endpoint (`POST /samantha/chat/completion`) with the cookies saved
//! from a logged-in browser session (`sessionid`, `ttwid`, `passport_csrf_token`, ...).
//! No proof-of-work or signature bypass is used; if the session expires or triggers
//! risk-control verification, pask surfaces the error directly.

use anyhow::{Context, Result, anyhow, bail};
use futures_util::StreamExt;
use serde_json::{Value, json};

use crate::config::Session;
use crate::{Answer, Channel, USER_AGENT};

const ORIGIN: &str = "https://www.doubao.com";
const REFERER: &str = "https://www.doubao.com/chat/";
const COMPLETION_URL: &str = "https://www.doubao.com/samantha/chat/completion";

const AUTH_EXPIRED_CODES: &[i64] = &[710012000, 710012001];
const RISK_CONTROL_CODES: &[i64] = &[710022002, 710022004];

pub struct Doubao {
    http: reqwest::Client,
    cookie: String,
    csrf_token: Option<String>,
    ms_token: Option<String>,
    /// Active conversation id returned by the server on the first turn.
    conversation_id: Option<String>,
    /// Client-side conversation id paired with `conversation_id`.
    local_conversation_id: Option<String>,
    /// Bot id returned by the server, if any.
    bot_id: Option<String>,
}

impl Doubao {
    /// Connects using a saved `pask login doubao` session, optionally resuming a conversation.
    pub fn connect(session: Session, saved: Option<&Value>) -> Result<Self> {
        if session.cookie_value("sessionid").is_none() {
            bail!("not logged in to 豆包; {}", crate::login::hint(Channel::Doubao));
        }
        let csrf_token = session
            .cookie_value("passport_csrf_token")
            .or_else(|| session.cookie_value("passport_csrf_token_default"));
        let ms_token = session.cookie_value("msToken");
        let http = reqwest::Client::builder().user_agent(USER_AGENT).build()?;
        let conversation_id = saved.and_then(|s| json_id(&s["conversation_id"]));
        let local_conversation_id = saved.and_then(|s| json_id(&s["local_conversation_id"]));
        let bot_id = saved.and_then(|s| json_id(&s["bot_id"]));
        Ok(Self { http, cookie: session.cookie, csrf_token, ms_token, conversation_id, local_conversation_id, bot_id })
    }

    /// Starts a new conversation.
    pub fn reset(&mut self) {
        self.conversation_id = None;
        self.local_conversation_id = None;
        self.bot_id = None;
    }

    /// Conversation state for `--resume`.
    pub fn state(&self) -> Value {
        match &self.conversation_id {
            Some(cid) => json!({
                "conversation_id": cid,
                "local_conversation_id": self.local_conversation_id,
                "bot_id": self.bot_id,
            }),
            None => Value::Null,
        }
    }

    /// Asks `query` in the current conversation, streaming text deltas to `on_delta`.
    pub async fn ask(&mut self, query: &str, on_delta: &mut dyn FnMut(&str)) -> Result<Answer> {
        let local_conv_id = self
            .local_conversation_id
            .get_or_insert_with(|| format!("local_{}", uuid::Uuid::new_v4().simple()))
            .clone();
        let body = request_body(query, self.conversation_id.as_deref(), &local_conv_id, self.bot_id.as_deref());
        let params = query_params(self.ms_token.as_deref());

        let mut req = self
            .http
            .post(COMPLETION_URL)
            .query(&params)
            .header("cookie", &self.cookie)
            .header("accept", "text/event-stream")
            .header("content-type", "application/json")
            .header("origin", ORIGIN)
            .header("referer", REFERER)
            .header("agw-js-conv", "str")
            .json(&body);
        if let Some(csrf) = &self.csrf_token {
            req = req.header("x-tt-passport-csrf-token", csrf);
        }

        let resp = req.send().await.context("POST samantha/chat/completion")?;
        if let Some(new_ms) = resp.headers().get("x-ms-token").and_then(|v| v.to_str().ok()).filter(|s| !s.is_empty()) {
            self.ms_token = Some(new_ms.to_string());
        }
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            if status.as_u16() == 401 || status.as_u16() == 403 {
                bail!("the 豆包 login expired ({status}); {}", crate::login::hint(Channel::Doubao));
            }
            bail!("豆包 returned HTTP {status}: {}", text.chars().take(200).collect::<String>());
        }

        let mut stream = resp.bytes_stream();
        let mut turn = Turn::new(self.conversation_id.clone(), self.bot_id.clone());
        let mut buf = Vec::new();
        while let Some(chunk) = stream.next().await {
            buf.extend_from_slice(&chunk?);
            while let Some(pos) = buf.iter().position(|&b| b == b'\n') {
                let line: Vec<u8> = buf.drain(..=pos).collect();
                turn.feed(String::from_utf8_lossy(&line).trim_end_matches(['\r', '\n']), on_delta)?;
            }
        }
        if !buf.is_empty() {
            turn.feed(String::from_utf8_lossy(&buf).trim_end_matches(['\r', '\n']), on_delta)?;
        }

        let (answer, conv_id, bot_id) = turn.finish()?;
        if conv_id.is_some() {
            self.conversation_id = conv_id;
        }
        if bot_id.is_some() {
            self.bot_id = bot_id;
        }
        Ok(answer)
    }
}

fn query_params(ms_token: Option<&str>) -> Vec<(&'static str, String)> {
    let mut params = vec![
        ("aid", "497858".to_string()),
        ("device_platform", "web".to_string()),
        ("language", "zh".to_string()),
        ("pkg_type", "release_version".to_string()),
        ("real_aid", "497858".to_string()),
        ("region", "CN".to_string()),
        ("samantha_web", "1".to_string()),
        ("sys_region", "CN".to_string()),
        ("use-olympus-account", "1".to_string()),
        ("version_code", "20800".to_string()),
    ];
    // Only include msToken when we have a real one from the session or response headers.
    if let Some(tok) = ms_token.filter(|s| !s.is_empty()) {
        params.push(("msToken", tok.to_string()));
    }
    params
}

fn request_body(query: &str, conversation_id: Option<&str>, local_conversation_id: &str, bot_id: Option<&str>) -> Value {
    let is_new = conversation_id.is_none();
    let content = json!({ "text": query }).to_string();
    let mut body = json!({
        "messages": [
            {
                "content": content,
                "content_type": 2001,
                "attachments": [],
                "references": [],
            }
        ],
        "completion_option": {
            "is_regen": false,
            "with_suggest": true,
            "need_create_conversation": is_new,
            "launch_stage": 1,
            "is_replace": false,
            "is_delete": false,
            "is_ai_playground": false,
            "memory_type": 2,
            "message_from": 0,
            "action_bar_skill_id": 0,
            "use_deep_think": false,
            "use_auto_cot": false,
            "resend_for_regen": false,
            "enable_commerce_credit": false,
        },
        "evaluate_option": { "web_ab_params": "" },
        "conversation_id": conversation_id.unwrap_or("0"),
        "local_conversation_id": local_conversation_id,
        "local_message_id": uuid::Uuid::new_v4().to_string(),
    });
    if let Some(bid) = bot_id.filter(|s| !s.is_empty()) {
        body["bot_id"] = json!(bid);
    }
    body
}

struct Turn {
    current_event: String,
    text: String,
    related: Vec<String>,
    conversation_id: Option<String>,
    bot_id: Option<String>,
    done: bool,
}

impl Turn {
    fn new(conversation_id: Option<String>, bot_id: Option<String>) -> Self {
        Self { current_event: String::new(), text: String::new(), related: Vec::new(), conversation_id, bot_id, done: false }
    }

    fn feed(&mut self, line: &str, on_delta: &mut dyn FnMut(&str)) -> Result<()> {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            self.current_event.clear();
            return Ok(());
        }
        if let Some(ev) = trimmed.strip_prefix("event:") {
            self.current_event = ev.trim().to_string();
            return Ok(());
        }
        if trimmed.starts_with('{') {
            return check_json_error(trimmed);
        }
        let Some(raw) = trimmed.strip_prefix("data:") else {
            return Ok(());
        };
        let raw = raw.trim();
        if raw.is_empty() || raw == "[DONE]" {
            return Ok(());
        }
        if self.current_event == "gateway-error" {
            return Err(parse_gateway_error(raw));
        }
        if !self.current_event.is_empty() && self.current_event != "message" && self.current_event != "json" {
            return Ok(());
        }
        let v: Value = match serde_json::from_str(raw) {
            Ok(v) => v,
            Err(_) => return Ok(()),
        };
        self.handle_event(&v, on_delta)
    }

    fn handle_event(&mut self, v: &Value, on_delta: &mut dyn FnMut(&str)) -> Result<()> {
        let event_type = v["event_type"].as_i64().unwrap_or(0);
        let event_data = parse_nested_json(&v["event_data"]);

        if let Some(cid) = extract_id(&[&event_data["conversation_id"], &v["conversation_id"], &event_data["conversation_info"]["conversation_id"]]) {
            self.conversation_id = Some(cid);
        }
        if let Some(bid) = extract_id(&[&event_data["bot_id"], &v["bot_id"], &event_data["conversation_info"]["bot_id"]]) {
            self.bot_id = Some(bid);
        }

        match event_type {
            2002 => Ok(()),
            2003 => {
                self.done = true;
                Ok(())
            }
            2005 => {
                let msg = event_data["message"]
                    .as_str()
                    .or_else(|| event_data["msg"].as_str())
                    .or_else(|| v["event_data"].as_str())
                    .unwrap_or("stream error");
                bail!("豆包 error: {msg}");
            }
            2001 => {
                let msg = parse_nested_json(&event_data["message"]);
                if self.conversation_id.is_none()
                    && let Some(cid) = json_id(&msg["conversation_id"])
                {
                    self.conversation_id = Some(cid);
                }
                if self.bot_id.is_none()
                    && let Some(bid) = json_id(&msg["bot_id"])
                {
                    self.bot_id = Some(bid);
                }
                let content_type = msg["content_type"].as_i64().unwrap_or(0);
                let content = parse_nested_json(&msg["content"]);
                match content_type {
                    2001 | 2003 | 10000 | 2008 => {
                        if let Some(t) = content["text"].as_str().filter(|s| !s.is_empty()) {
                            self.text.push_str(t);
                            on_delta(t);
                        }
                    }
                    2002 => {
                        if let Some(arr) = content["suggest"].as_array() {
                            for item in arr {
                                if let Some(s) = item.as_str().filter(|s| !s.is_empty()) {
                                    self.related.push(s.to_string());
                                }
                            }
                        } else if let Some(s) = content["suggest"].as_str().filter(|s| !s.is_empty()) {
                            self.related.push(s.to_string());
                        }
                    }
                    _ => {}
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }

    fn finish(self) -> Result<(Answer, Option<String>, Option<String>)> {
        if self.text.trim().is_empty() && !self.done {
            bail!("豆包 returned an empty stream (session may have expired; {})", crate::login::hint(Channel::Doubao));
        }
        Ok((Answer { text: self.text, related: self.related, sources: None }, self.conversation_id, self.bot_id))
    }
}

fn json_id(v: &Value) -> Option<String> {
    match v {
        Value::String(s) if !s.is_empty() && s != "0" => Some(s.clone()),
        Value::Number(n) => {
            let s = n.to_string();
            (s != "0").then_some(s)
        }
        _ => None,
    }
}

fn extract_id(candidates: &[&Value]) -> Option<String> {
    candidates.iter().find_map(|v| json_id(v))
}

fn parse_nested_json(v: &Value) -> Value {
    match v {
        Value::String(s) => serde_json::from_str(s).unwrap_or(Value::Null),
        Value::Object(_) => v.clone(),
        _ => Value::Null,
    }
}

fn check_json_error(raw: &str) -> Result<()> {
    let Ok(v) = serde_json::from_str::<Value>(raw) else {
        return Ok(());
    };
    let Some(code) = v["code"].as_i64() else {
        return Ok(());
    };
    if code == 0 {
        return Ok(());
    }
    let msg = v["msg"].as_str().or_else(|| v["message"].as_str()).unwrap_or(raw);
    if AUTH_EXPIRED_CODES.contains(&code) {
        bail!("the 豆包 login expired ({code}: {msg}); {}", crate::login::hint(Channel::Doubao));
    }
    if RISK_CONTROL_CODES.contains(&code) {
        bail!("豆包 requested risk-control verification ({code}: {msg}); try again in the browser or later");
    }
    bail!("豆包 error ({code}): {msg}");
}

fn parse_gateway_error(raw: &str) -> anyhow::Error {
    let msg = serde_json::from_str::<Value>(raw)
        .ok()
        .and_then(|v| v["message"].as_str().map(str::to_string))
        .unwrap_or_else(|| raw.to_string());
    if msg.contains("710012000") || msg.contains("710012001") || msg.contains("user invalid") || msg.contains("login invalid") {
        anyhow!("the 豆包 login expired; {}", crate::login::hint(Channel::Doubao))
    } else {
        anyhow!("豆包 gateway error: {msg}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_session(cookie: &str) -> Session {
        Session { cookie: cookie.to_string(), ..Default::default() }
    }

    #[test]
    fn requires_sessionid_cookie() {
        let err = Doubao::connect(test_session("ttwid=abc"), None).err().unwrap();
        let msg = format!("{err:#}");
        assert!(msg.contains("not logged in to 豆包"));
        assert!(msg.contains("pask login doubao"));
    }

    #[test]
    fn query_params_omit_empty_ms_token() {
        let without = query_params(None);
        assert!(!without.iter().any(|(k, _)| *k == "msToken"));
        let with = query_params(Some("real_tok_123"));
        assert!(with.iter().any(|(k, v)| *k == "msToken" && v == "real_tok_123"));
    }

    #[test]
    fn request_body_shapes_first_turn_and_followup() {
        let first = request_body("你好", None, "local_1", None);
        assert_eq!(first["conversation_id"], "0");
        assert_eq!(first["completion_option"]["need_create_conversation"], true);
        assert!(first.get("bot_id").is_none());
        let content: Value = serde_json::from_str(first["messages"][0]["content"].as_str().unwrap()).unwrap();
        assert_eq!(content["text"], "你好");

        let next = request_body("举个例子", Some("conv_42"), "local_1", Some("7338286299411103781"));
        assert_eq!(next["conversation_id"], "conv_42");
        assert_eq!(next["completion_option"]["need_create_conversation"], false);
        assert_eq!(next["bot_id"], "7338286299411103781");
    }

    #[test]
    fn parses_samantha_sse_stream_and_deltas() {
        let ev = |event_type: i64, event_data: Value| {
            format!(
                "data: {}",
                json!({
                    "event_type": event_type,
                    "event_data": event_data.to_string(),
                })
            )
        };
        let msg_ev = |content_type: i64, content: Value| {
            ev(
                2001,
                json!({
                    "message": {
                        "content_type": content_type,
                        "content": content.to_string(),
                    }
                }),
            )
        };
        let lines = vec![
            "event: message".to_string(),
            ev(2002, json!({ "conversation_id": "conv_999", "bot_id": "7338286299411103781" })),
            String::new(),
            "event: message".to_string(),
            msg_ev(2008, json!({ "think": "internal thought" })),
            String::new(),
            "event: message".to_string(),
            msg_ev(2001, json!({ "text": "你好，" })),
            String::new(),
            "event: message".to_string(),
            msg_ev(10000, json!({ "text": "世界！" })),
            String::new(),
            "event: message".to_string(),
            msg_ev(2002, json!({ "suggest": ["再举个例子", "继续说明"] })),
            String::new(),
            "event: message".to_string(),
            ev(2003, json!({})),
        ];

        let mut turn = Turn::new(None, None);
        let mut streamed = String::new();
        for line in &lines {
            turn.feed(line, &mut |d| streamed.push_str(d)).unwrap();
        }
        let (ans, cid, bid) = turn.finish().unwrap();
        assert_eq!(ans.text, "你好，世界！");
        assert_eq!(streamed, ans.text);
        assert_eq!(ans.related, vec!["再举个例子", "继续说明"]);
        assert_eq!(cid.as_deref(), Some("conv_999"));
        assert_eq!(bid.as_deref(), Some("7338286299411103781"));
    }

    #[test]
    fn surfaces_gateway_and_json_auth_errors() {
        let mut turn = Turn::new(None, None);
        turn.feed("event: gateway-error", &mut |_| {}).unwrap();
        let err = turn
            .feed(
                r#"data: {"code":"Internal","message":"ErrorX:code=710012000 message=[user invalid]"}"#,
                &mut |_| {},
            )
            .unwrap_err();
        let msg = format!("{err:#}");
        assert!(msg.contains("login expired"));
        assert!(msg.contains("pask login doubao"));

        let mut turn2 = Turn::new(None, None);
        let err2 = turn2
            .feed(r#"{"code":710012001,"msg":"登录已过期，请重新登录","message":"login invalid"}"#, &mut |_| {})
            .unwrap_err();
        assert!(format!("{err2:#}").contains("pask login doubao"));

        let mut turn3 = Turn::new(None, None);
        let err3 = turn3.feed(r#"{"code":710022004,"msg":"verify required"}"#, &mut |_| {}).unwrap_err();
        assert!(format!("{err3:#}").contains("risk-control verification"));
    }

    #[test]
    fn extracts_numeric_and_top_level_conversation_ids() {
        let mut turn = Turn::new(None, None);
        let mut out = String::new();
        // Top-level numeric conversation_id and nested numeric bot_id
        turn.feed(
            &format!(
                "data: {}",
                json!({
                    "event_type": 2001,
                    "conversation_id": 7412345678901234567_u64,
                    "event_data": json!({
                        "bot_id": 7338286299411103781_u64,
                        "message": {
                            "content_type": 2001,
                            "content": json!({ "text": "ok" }).to_string(),
                        }
                    }).to_string()
                })
            ),
            &mut |d| out.push_str(d),
        )
        .unwrap();
        turn.feed(&format!("data: {}", json!({ "event_type": 2003, "event_data": "{}" })), &mut |_| {}).unwrap();
        let (ans, cid, bid) = turn.finish().unwrap();
        assert_eq!(ans.text, "ok");
        assert_eq!(cid.as_deref(), Some("7412345678901234567"));
        assert_eq!(bid.as_deref(), Some("7338286299411103781"));

        // Zero IDs must be ignored
        let mut zero_turn = Turn::new(None, None);
        zero_turn
            .feed(
                &format!(
                    "data: {}",
                    json!({
                        "event_type": 2001,
                        "conversation_id": 0,
                        "event_data": json!({
                            "conversation_id": 0,
                            "message": {
                                "conversation_id": 987654321_u64,
                                "content_type": 2001,
                                "content": json!({ "text": "hi" }).to_string(),
                            }
                        }).to_string()
                    })
                ),
                &mut |_| {},
            )
            .unwrap();
        let (_, cid2, _) = zero_turn.finish().unwrap();
        assert_eq!(cid2.as_deref(), Some("987654321"));
    }

    #[test]
    fn resumes_and_resets_conversation_state() {
        let saved = json!({
            "conversation_id": "conv_abc",
            "local_conversation_id": "local_xyz",
            "bot_id": "7338286299411103781",
        });
        let mut db = Doubao::connect(test_session("sessionid=s1; passport_csrf_token=c1"), Some(&saved)).unwrap();
        assert_eq!(db.state(), saved);
        db.reset();
        assert_eq!(db.state(), Value::Null);
    }
}
